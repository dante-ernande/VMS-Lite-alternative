//! ONVIF mínimo: controle PTZ e busca de câmeras na rede (WS-Discovery).

use base64::Engine;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use crate::config::Device;

#[derive(Clone, Debug)]
pub enum PtzCmd {
    Move { pan: f32, tilt: f32, zoom: f32 },
    Stop,
    GotoPreset(u32),
    SetPreset(u32),
}

pub struct PtzJob {
    pub device: Device,
    pub ch: u8,
    pub cmd: PtzCmd,
}

static NONCE_CTR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn nonce() -> Vec<u8> {
    let n = NONCE_CTR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h = Sha1::new();
    h.update(t.to_le_bytes());
    h.update(n.to_le_bytes());
    h.finalize()[..16].to_vec()
}

fn envelope(user: &str, pass: &str, body: &str) -> String {
    let b64 = base64::engine::general_purpose::STANDARD;
    let n = nonce();
    let created = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    let mut h = Sha1::new();
    h.update(&n);
    h.update(created.as_bytes());
    h.update(pass.as_bytes());
    let digest = b64.encode(h.finalize());
    let header = if user.is_empty() {
        String::new()
    } else {
        format!(
            r#"<s:Header><wsse:Security s:mustUnderstand="1" xmlns:wsse="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd" xmlns:wsu="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd"><wsse:UsernameToken><wsse:Username>{user}</wsse:Username><wsse:Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{digest}</wsse:Password><wsse:Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary">{}</wsse:Nonce><wsu:Created>{created}</wsu:Created></wsse:UsernameToken></wsse:Security></s:Header>"#,
            b64.encode(&n)
        )
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:tds="http://www.onvif.org/ver10/device/wsdl" xmlns:trt="http://www.onvif.org/ver10/media/wsdl" xmlns:tptz="http://www.onvif.org/ver20/ptz/wsdl" xmlns:tt="http://www.onvif.org/ver10/schema">{header}<s:Body>{body}</s:Body></s:Envelope>"#
    )
}

fn post(host: &str, port: u16, path: &str, xml: &str) -> Result<String, String> {
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("endereço inválido")?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(4))).ok();
    s.set_write_timeout(Some(Duration::from_secs(3))).ok();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/soap+xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}",
        xml.len()
    );
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    let status_ok = text.starts_with("HTTP/1.1 200") || text.starts_with("HTTP/1.0 200");
    let body = text.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default();
    if status_ok {
        Ok(body)
    } else if text.contains(" 401") || body.contains("NotAuthorized") {
        Err(crate::i18n::tr("acesso negado (usuário/senha)").into())
    } else if text.is_empty() {
        Err("sem resposta".into())
    } else {
        let first = text.lines().next().unwrap_or("").to_string();
        Err(format!("câmera respondeu {first}"))
    }
}

fn between<'a>(hay: &'a str, after: &str, start: &str, end: &str) -> Option<&'a str> {
    let i = hay.find(after)?;
    let rest = &hay[i..];
    let j = rest.find(start)? + start.len();
    let rest = &rest[j..];
    let k = rest.find(end)?;
    Some(rest[..k].trim())
}

fn url_path(url: &str) -> String {
    let no_scheme = url.split_once("://").map(|x| x.1).unwrap_or(url);
    match no_scheme.find('/') {
        Some(i) => no_scheme[i..].to_string(),
        None => "/".into(),
    }
}

struct Session {
    ptz_path: String,
    tokens: Vec<String>,
}

fn connect(d: &Device) -> Result<Session, String> {
    let caps = post(
        &d.host,
        d.onvif_port,
        "/onvif/device_service",
        &envelope(&d.user, &d.password, "<tds:GetCapabilities><tds:Category>All</tds:Category></tds:GetCapabilities>"),
    )?;
    let ptz = between(&caps, "PTZ>", "XAddr>", "<").map(url_path);
    let media = between(&caps, "Media>", "XAddr>", "<")
        .map(url_path)
        .unwrap_or_else(|| "/onvif/media_service".into());
    let ptz_path = ptz.ok_or(crate::i18n::tr("esta câmera não informa suporte a PTZ"))?;
    let prof = post(&d.host, d.onvif_port, &media, &envelope(&d.user, &d.password, "<trt:GetProfiles/>"))?;
    let mut tokens = Vec::new();
    let mut rest = prof.as_str();
    while let Some(i) = rest.find("Profiles") {
        rest = &rest[i + 8..];
        if let Some(t) = rest.strip_prefix(" token=\"").or_else(|| {
            let j = rest.find("token=\"")?;
            if j < 60 { Some(&rest[j + 7..]) } else { None }
        }) {
            if let Some(e) = t.find('"') {
                let tok = t[..e].to_string();
                if !tokens.contains(&tok) {
                    tokens.push(tok);
                }
            }
        }
    }
    if tokens.is_empty() {
        return Err(crate::i18n::tr("nenhum perfil de mídia encontrado").into());
    }
    Ok(Session { ptz_path, tokens })
}

fn body_for(cmd: &PtzCmd, tok: &str) -> String {
    match cmd {
        PtzCmd::Move { pan, tilt, zoom } => format!(
            r#"<tptz:ContinuousMove><tptz:ProfileToken>{tok}</tptz:ProfileToken><tptz:Velocity><tt:PanTilt x="{pan:.2}" y="{tilt:.2}"/><tt:Zoom x="{zoom:.2}"/></tptz:Velocity></tptz:ContinuousMove>"#
        ),
        PtzCmd::Stop => format!(
            "<tptz:Stop><tptz:ProfileToken>{tok}</tptz:ProfileToken><tptz:PanTilt>true</tptz:PanTilt><tptz:Zoom>true</tptz:Zoom></tptz:Stop>"
        ),
        PtzCmd::GotoPreset(n) => format!(
            "<tptz:GotoPreset><tptz:ProfileToken>{tok}</tptz:ProfileToken><tptz:PresetToken>{n}</tptz:PresetToken></tptz:GotoPreset>"
        ),
        PtzCmd::SetPreset(n) => format!(
            "<tptz:SetPreset><tptz:ProfileToken>{tok}</tptz:ProfileToken><tptz:PresetName>Preset {n}</tptz:PresetName><tptz:PresetToken>{n}</tptz:PresetToken></tptz:SetPreset>"
        ),
    }
}

/// Um único trabalhador PTZ mantém a ordem dos comandos (mover → parar).
pub fn spawn_worker(results: Sender<String>) -> Sender<PtzJob> {
    let (tx, rx): (Sender<PtzJob>, Receiver<PtzJob>) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("ptz".into())
        .spawn(move || {
            let mut cache: HashMap<String, Session> = HashMap::new();
            while let Ok(job) = rx.recv() {
                let d = &job.device;
                let key = format!("{}:{}:{}", d.host, d.onvif_port, d.user);
                if !cache.contains_key(&key) {
                    match connect(d) {
                        Ok(s) => {
                            cache.insert(key.clone(), s);
                        }
                        Err(e) => {
                            let _ = results.send(crate::i18n::trf("PTZ indisponível em {}: {}", &[&d.name, &e]));
                            continue;
                        }
                    }
                }
                let s = &cache[&key];
                let idx = (job.ch.max(1) as usize - 1).min(s.tokens.len() - 1);
                let tok = s.tokens[idx].clone();
                let body = body_for(&job.cmd, &tok);
                if let Err(e) = post(&d.host, d.onvif_port, &s.ptz_path, &envelope(&d.user, &d.password, &body)) {
                    let _ = results.send(format!("PTZ {}: {e}", d.name));
                    cache.remove(&key);
                } else if let PtzCmd::SetPreset(n) = job.cmd {
                    let _ = results.send(crate::i18n::trf("Posição {} salva em {}", &[&n, &d.name]));
                }
            }
        })
        .ok();
    tx
}

#[derive(Clone, Debug)]
pub struct Found {
    pub ip: String,
    pub port: u16,
    pub name: String,
}

/// Procura câmeras ONVIF na rede local (~3 s).
pub fn discover() -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return out };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));
    let _ = sock.set_multicast_ttl_v4(2);
    let id = hex(&nonce());
    let probe = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl"><e:Header><w:MessageID>uuid:{}-{}-{}-{}-{}</w:MessageID><w:To e:mustUnderstand="true">urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To><w:Action e:mustUnderstand="true">http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></e:Body></e:Envelope>"#,
        &id[0..8], &id[8..12], &id[12..16], &id[16..20], &id[20..32]
    );
    for _ in 0..2 {
        let _ = sock.send_to(probe.as_bytes(), "239.255.255.250:3702");
        std::thread::sleep(Duration::from_millis(60));
    }
    let end = Instant::now() + Duration::from_secs(3);
    let mut buf = vec![0u8; 65535];
    while Instant::now() < end {
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            let text = String::from_utf8_lossy(&buf[..n]).into_owned();
            let ip = from.ip().to_string();
            let mut port = 80u16;
            if let Some(x) = between(&text, "XAddrs", ">", "<") {
                for u in x.split_whitespace() {
                    let host = u.split_once("://").map(|v| v.1).unwrap_or(u);
                    let host = host.split('/').next().unwrap_or("");
                    if host.starts_with(&ip) {
                        port = host.rsplit_once(':').and_then(|v| v.1.parse().ok()).unwrap_or(80);
                    }
                }
            }
            let name = text
                .split_whitespace()
                .find_map(|s| s.strip_prefix("onvif://www.onvif.org/name/"))
                .map(|s| s.split('<').next().unwrap_or(s).replace("%20", " "))
                .unwrap_or_else(|| "Câmera ONVIF".into());
            if !out.iter().any(|f| f.ip == ip) {
                out.push(Found { ip, port, name });
            }
        }
    }
    out.sort_by(|a, b| a.ip.cmp(&b.ip));
    out
}

fn hex(b: &[u8]) -> String {
    let mut s: String = b.iter().map(|x| format!("{x:02x}")).collect();
    while s.len() < 32 {
        s.push('0');
    }
    s
}
