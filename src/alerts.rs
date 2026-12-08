//! Avisos fora do PC (Telegram e e-mail), com foto. Usa o `curl` do Windows.
//! Token e senha vão pela entrada padrão, nunca pela linha de comando.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};

use crate::i18n::{tr, trf};

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct AlertCfg {
    pub telegram: bool,
    #[serde(with = "crate::security::secret")]
    pub telegram_token: String,
    pub telegram_chat: String,
    pub email: bool,
    pub smtp_host: String,
    /// 465 = TLS direto; outras portas usam STARTTLS (obrigatório).
    pub smtp_port: u16,
    pub smtp_user: String,
    #[serde(with = "crate::security::secret")]
    pub smtp_pass: String,
    pub email_to: String,
}

impl Default for AlertCfg {
    fn default() -> Self {
        Self {
            telegram: false,
            telegram_token: String::new(),
            telegram_chat: String::new(),
            email: false,
            smtp_host: String::new(),
            smtp_port: 587,
            smtp_user: String::new(),
            smtp_pass: String::new(),
            email_to: String::new(),
        }
    }
}

impl AlertCfg {
    pub fn any(&self) -> bool {
        self.telegram || self.email
    }
}

const TELEGRAM: &str = "https://api.telegram.org";

/// Envia pelos canais ligados. Bloqueia: chamar em outra thread.
pub fn send(cfg: &AlertCfg, title: &str, text: &str, photo: Option<&Path>) -> Result<(), String> {
    let mut errors = Vec::new();
    if cfg.telegram {
        if let Err(e) = telegram(cfg, TELEGRAM, title, text, photo) {
            errors.push(format!("Telegram: {e}"));
        }
    }
    if cfg.email {
        if let Err(e) = email(cfg, title, text, photo) {
            errors.push(trf("E-mail: {}", &[&e]));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(" · "))
    }
}

/// Valor entre aspas de um arquivo de configuração do curl.
fn quote(v: &str) -> String {
    let v = v.replace('\\', "\\\\").replace('"', "\\\"").replace(['\r', '\n'], " ");
    format!("\"{v}\"")
}

fn telegram(cfg: &AlertCfg, base: &str, title: &str, text: &str, photo: Option<&Path>) -> Result<(), String> {
    let token = cfg.telegram_token.trim();
    // o token entra no endereço: só os caracteres que o Telegram usa
    if token.is_empty() || !token.chars().all(|c| c.is_ascii_alphanumeric() || ":_-".contains(c)) {
        return Err(tr("token inválido").into());
    }
    let chat = cfg.telegram_chat.trim();
    if chat.is_empty() {
        return Err(tr("falta o ID da conversa").into());
    }
    let msg = format!("{title}\n{text}").replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    let method = if photo.is_some() { "sendPhoto" } else { "sendMessage" };
    let mut c = format!("url = {}\n", quote(&format!("{base}/bot{token}/{method}")));
    c += &format!("form-string = {}\n", quote(&format!("chat_id={chat}")));
    match photo {
        Some(p) => {
            c += &format!("form-string = \"caption={msg}\"\n");
            c += &format!("form = {}\n", quote(&format!("photo=@{}", p.display())));
        }
        None => c += &format!("form-string = \"text={msg}\"\n"),
    }
    curl(&c)
}

/// Cabeçalho com acentos (RFC 2047), sem quebras de linha.
fn header(s: &str) -> String {
    let s = s.replace(['\r', '\n'], " ");
    if s.is_ascii() {
        s
    } else {
        format!("=?UTF-8?B?{}?=", B64.encode(s))
    }
}

fn wrapped(data: &[u8]) -> String {
    let b = B64.encode(data);
    b.as_bytes().chunks(76).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("\r\n")
}

fn message(from: &str, to: &[&str], title: &str, text: &str, photo: Option<&[u8]>) -> String {
    const B: &str = "vms-lite-parte";
    let mut m = format!(
        "From: {}\r\nTo: {}\r\nSubject: {}\r\nDate: {}\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"{B}\"\r\n\r\n",
        header(from),
        header(&to.join(", ")),
        header(&format!("VMS Lite: {title}")),
        chrono::Local::now().to_rfc2822(),
    );
    m += &format!(
        "--{B}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        wrapped(format!("{title}\r\n{text}").as_bytes())
    );
    if let Some(p) = photo {
        m += &format!(
            "--{B}\r\nContent-Type: image/png; name=\"cena.png\"\r\nContent-Disposition: attachment; filename=\"cena.png\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
            wrapped(p)
        );
    }
    m + &format!("--{B}--\r\n")
}

fn email(cfg: &AlertCfg, title: &str, text: &str, photo: Option<&Path>) -> Result<(), String> {
    let host = cfg.smtp_host.trim();
    let from = cfg.smtp_user.trim();
    let to: Vec<&str> = cfg.email_to.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()).collect();
    if host.is_empty() || from.is_empty() || to.is_empty() {
        return Err(tr("preencha servidor, usuário e destinatário").into());
    }
    let png = photo.and_then(|p| std::fs::read(p).ok());
    let file = temp_file("eml");
    std::fs::write(&file, message(from, &to, title, text, png.as_deref())).map_err(|e| e.to_string())?;
    let scheme = if cfg.smtp_port == 465 { "smtps" } else { "smtp" };
    let mut c = format!("url = {}\n", quote(&format!("{scheme}://{host}:{}", cfg.smtp_port)));
    // nunca enviar a senha sem criptografia
    c += "ssl-reqd\n";
    c += &format!("user = {}\n", quote(&format!("{from}:{}", cfg.smtp_pass)));
    c += &format!("mail-from = {}\n", quote(from));
    for r in &to {
        c += &format!("mail-rcpt = {}\n", quote(r));
    }
    c += &format!("upload-file = {}\n", quote(&file.display().to_string()));
    let r = curl(&c);
    let _ = std::fs::remove_file(&file);
    r
}

pub fn temp_file(ext: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir().join(format!("vms-lite-{}-{}.{ext}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

fn curl(config: &str) -> Result<(), String> {
    let exe = std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join("System32").join("curl.exe"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| "curl".into());
    let mut cmd = Command::new(exe);
    // -q: ignora um .curlrc do usuário
    cmd.args(["-q", "--silent", "--show-error", "--fail", "--max-time", "30", "--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    crate::video::hidden(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| trf("curl não encontrado ({})", &[&e]))?;
    if let Some(mut i) = child.stdin.take() {
        i.write_all(config.as_bytes()).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().last().unwrap_or("curl").trim().chars().take(160).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn monta_email_com_foto() {
        let m = message("a@x.com", &["b@y.com"], "Portão\r\nBcc: z@z.com", "Movimento", Some(&[1, 2, 3]));
        assert!(m.contains("Subject: =?UTF-8?B?"), "{m}");
        assert!(!m.contains("\r\nBcc:"));
        assert!(m.contains("filename=\"cena.png\"") && m.ends_with("--vms-lite-parte--\r\n"));
    }

    #[test]
    fn recusa_token_estranho() {
        let c = AlertCfg { telegram_token: "1:a/../x".into(), telegram_chat: "1".into(), ..Default::default() };
        assert!(telegram(&c, "http://127.0.0.1:1", "t", "x", None).is_err());
    }

    /// Usa o curl real contra um servidor local no lugar do Telegram.
    #[test]
    #[ignore]
    fn envia_foto_ao_telegram_simulado() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(std::time::Duration::from_millis(1500))).unwrap();
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            loop {
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                }
                let t = String::from_utf8_lossy(&got).into_owned();
                if t.contains("100-continue") && !t.contains("chat_id") {
                    s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
                }
                if t.contains("FOTO-DE-TESTE") && t.trim_end().ends_with("--") {
                    break;
                }
            }
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap();
            String::from_utf8_lossy(&got).into_owned()
        });
        let photo = temp_file("png");
        std::fs::write(&photo, b"FOTO-DE-TESTE").unwrap();
        let c = AlertCfg { telegram_token: "123:abc".into(), telegram_chat: "-100".into(), ..Default::default() };
        telegram(&c, &base, "Portão \"A\"", "Movimento", Some(&photo)).unwrap();
        let req = server.join().unwrap();
        let _ = std::fs::remove_file(&photo);
        assert!(req.starts_with("POST /bot123:abc/sendPhoto"), "{req}");
        assert!(req.contains("-100") && req.contains("Portão \"A\"\nMovimento") && req.contains("FOTO-DE-TESTE"), "{req}");
    }
}
