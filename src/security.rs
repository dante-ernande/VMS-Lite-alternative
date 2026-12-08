//! Segurança: senhas das câmeras cifradas com a DPAPI do Windows, senha
//! opcional do app e aviso de senha fraca.

use base64::{engine::general_purpose::STANDARD as B64, Engine};

use crate::config::{Device, DeviceKind};

/// Marca de uma senha cifrada no `config.json`.
const PREFIX: &str = "dpapi:";

/// Cifra para o usuário atual do Windows. Fora do Windows (ou se a DPAPI
/// falhar) devolve o texto como veio, para a senha nunca se perder.
pub fn protect(plain: &str) -> String {
    if plain.is_empty() || plain.starts_with(PREFIX) {
        return plain.to_string();
    }
    match dpapi(plain.as_bytes(), true) {
        Some(b) => format!("{PREFIX}{}", B64.encode(b)),
        None => plain.to_string(),
    }
}

/// Inverso de `protect`. Texto puro (configurações antigas) passa direto. Se
/// não der para decifrar (arquivo copiado de outro PC ou usuário), mantém o
/// valor cifrado para não apagá-lo ao salvar de novo.
pub fn unprotect(stored: &str) -> String {
    stored
        .strip_prefix(PREFIX)
        .and_then(|b| B64.decode(b).ok())
        .and_then(|b| dpapi(&b, false))
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_else(|| stored.to_string())
}

/// Para `#[serde(with = "...")]` nos campos de senha.
pub mod secret {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &str, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::protect(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        Ok(super::unprotect(&String::deserialize(d)?))
    }
}

#[cfg(windows)]
fn dpapi(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: `input` aponta para `data`, que vive durante a chamada (a API só
    // lê); `out` é alocado pela API e liberado abaixo com LocalFree.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(v)
    }
}

#[cfg(not(windows))]
fn dpapi(_data: &[u8], _encrypt: bool) -> Option<Vec<u8>> {
    None
}

// ------------------------------------------------------------ senha do app

const ROUNDS: u32 = 200_000;

fn derive(pass: &str, salt: &[u8], rounds: u32) -> [u8; 32] {
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(pass.as_bytes(), salt, rounds, &mut out);
    out
}

/// Hash da senha do app: `rodadas$sal$hash` (PBKDF2-SHA256).
pub fn hash_password(pass: &str) -> Option<String> {
    let mut salt = [0u8; 16];
    getrandom::getrandom(&mut salt).ok()?;
    Some(format!("{ROUNDS}${}${}", B64.encode(salt), B64.encode(derive(pass, &salt, ROUNDS))))
}

pub fn verify_password(pass: &str, stored: &str) -> bool {
    let mut it = stored.split('$');
    let (Some(r), Some(s), Some(h)) = (it.next(), it.next(), it.next()) else { return false };
    let (Ok(r), Ok(s), Ok(h)) = (r.parse::<u32>(), B64.decode(s), B64.decode(h)) else { return false };
    derive(pass, &s, r).as_slice() == h.as_slice()
}

// ------------------------------------------------------------ senha fraca

/// Por que a senha da câmera é fraca (texto em português, traduzível).
pub fn weak_password(d: &Device) -> Option<&'static str> {
    if d.kind != DeviceKind::Rtsp {
        return None;
    }
    const COMMON: &[&str] = &[
        "admin", "admin123", "12345", "123456", "1234", "12345678", "111111", "666666", "888888", "password", "senha",
    ];
    let p = d.password.to_lowercase();
    if p.is_empty() {
        Some("Câmera sem senha: qualquer pessoa na rede pode ver a imagem")
    } else if COMMON.contains(&p.as_str()) || p == d.user.to_lowercase() {
        Some("Senha padrão ou muito fácil: troque a senha no app da câmera")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn senha_cifrada_ida_e_volta() {
        let s = protect("s3nh@ çã");
        if cfg!(windows) {
            assert!(s.starts_with(PREFIX) && !s.contains("s3nh"), "{s}");
        }
        assert_eq!(unprotect(&s), "s3nh@ çã");
        assert_eq!(unprotect("antiga-em-texto"), "antiga-em-texto");
        // valor indecifrável é preservado, não apagado
        assert_eq!(unprotect("dpapi:AAAA"), "dpapi:AAAA");
        assert_eq!(protect("dpapi:AAAA"), "dpapi:AAAA");
    }

    #[test]
    fn config_nao_grava_senha_em_texto() {
        let d = Device { password: "segredo-xyz".into(), ..Default::default() };
        let json = serde_json::to_string(&d).unwrap();
        if cfg!(windows) {
            assert!(!json.contains("segredo-xyz"), "{json}");
        }
        let back: Device = serde_json::from_str(&json).unwrap();
        assert_eq!(back.password, "segredo-xyz");
    }

    #[test]
    fn senha_do_app() {
        let h = hash_password("abc123").unwrap();
        assert!(verify_password("abc123", &h));
        assert!(!verify_password("abc124", &h));
        assert!(!verify_password("abc123", "lixo"));
    }

    #[test]
    fn detecta_senha_fraca() {
        let mut d = Device::default();
        assert!(weak_password(&d).is_some());
        d.password = "123456".into();
        assert!(weak_password(&d).is_some());
        d.password = "Tr0ca-feita!".into();
        assert!(weak_password(&d).is_none());
    }
}
