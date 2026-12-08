//! ONVIF mínimo: PTZ e posições salvas, endereços de vídeo, relógio e busca
//! de câmeras na rede (WS-Discovery).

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
    /// Vai para a posição pelo identificador da câmera.
    GotoPreset(String),
    SetPreset(u32),
    ListPresets,
    /// Acerta o relógio da câmera com o do PC.
    SyncTime,
}

/// Resposta do trabalhador para a interface.
pub enum PtzMsg {
    Text(String),
    /// Posições salvas de um canal: (identificador, nome).
    Presets(u32, u8, Vec<(String, String)>),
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
    envelope_at(user, pass, body, chrono::Utc::now())
}

/// `now` = relógio usado na autenticação (câmeras recusam horários distantes).
fn envelope_at(user: &str, pass: &str, body: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let b64 = base64::engine::general_purpose::STANDARD;
    let n = nonce();
    let created = now.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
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

/// Um perfil de mídia: identificador e a entrada de vídeo que ele usa.
#[derive(Debug, PartialEq)]
struct Profile {
    token: String,
    source: String,
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let i = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[i..].split('"').next()
}

/// Blocos `<...:nome ...> ... </...:nome>` de uma resposta.
fn blocks<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, _) in xml.match_indices('<') {
        let tag = &xml[i + 1..];
        let end = tag.find(['>', ' ', '/']).map(|e| if e == 0 { 1 + tag[1..].find('>').unwrap_or(0) } else { e });
        let Some(end) = end else { continue };
        let (closing, full) = match tag[..end].strip_prefix('/') {
            Some(f) => (true, f),
            None => (false, &tag[..end]),
        };
        if full.rsplit(':').next() != Some(name) {
            continue;
        }
        if closing {
            if let Some(s) = start.take() {
                out.push(&xml[s..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    out
}

/// Texto do primeiro elemento com esse nome (ignorando o prefixo).
fn text_of<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    blocks(xml, name).first()?.split_once('>').map(|x| x.1.trim())
}

fn parse_profiles(xml: &str) -> Vec<Profile> {
    blocks(xml, "Profiles")
        .into_iter()
        .filter_map(|b| {
            let head = b.split('>').next().unwrap_or("");
            let token = attr(head, "token")?.to_string();
            let source = between(b, "SourceToken", ">", "<").unwrap_or("").to_string();
            Some(Profile { token, source })
        })
        .collect()
}

/// Agrupa os perfis por entrada de vídeo: (principal, secundário) por canal.
fn channel_profiles(p: &[Profile]) -> Vec<(String, String)> {
    let mut sources: Vec<&str> = Vec::new();
    for x in p {
        if !sources.contains(&x.source.as_str()) {
            sources.push(&x.source);
        }
    }
    sources
        .iter()
        .filter_map(|s| {
            let mut it = p.iter().filter(|x| x.source == *s);
            let main = it.next()?.token.clone();
            let sub = it.next().map(|x| x.token.clone()).unwrap_or_else(|| main.clone());
            Some((main, sub))
        })
        .collect()
}

fn parse_presets(xml: &str) -> Vec<(String, String)> {
    blocks(xml, "Preset")
        .into_iter()
        .filter_map(|b| {
            let token = attr(b.split('>').next().unwrap_or(""), "token")?.to_string();
            let name = between(b, "Name", ">", "<").filter(|n| !n.is_empty()).unwrap_or(&token).to_string();
            Some((token, name))
        })
        .collect()
}

/// Separa o endereço devolvido pela câmera em (porta, caminho), trocando
/// usuário e senha pelos marcadores para não gravá-los em texto puro.
fn split_stream_uri(uri: &str) -> Option<(u16, String)> {
    let uri = uri.replace("&amp;", "&");
    let rest = uri.strip_prefix("rtsp://")?;
    let slash = rest.find('/').unwrap_or(rest.len());
    let authority = rest[..slash].rsplit('@').next()?;
    let port = authority.rsplit_once(':').and_then(|x| x.1.parse().ok()).unwrap_or(554);
    let mut path = if slash < rest.len() { rest[slash..].to_string() } else { "/".into() };
    for (key, mark) in [("user=", "{user}"), ("password=", "{pass}")] {
        if let Some(i) = path.find(key) {
            let a = i + key.len();
            let b = path[a..].find(['&', '_', '?']).map(|k| a + k).unwrap_or(path.len());
            path.replace_range(a..b, mark);
        }
    }
    Some((port, path))
}

/// Endereços de vídeo informados pela câmera.
pub struct Streams {
    pub rtsp_port: u16,
    /// Por canal: [principal, secundário].
    pub paths: Vec<[String; 2]>,
}

fn media_path(d: &Device) -> Result<(String, Option<String>), String> {
    let caps = post(
        &d.host,
        d.onvif_port,
        "/onvif/device_service",
        &envelope(&d.user, &d.password, "<tds:GetCapabilities><tds:Category>All</tds:Category></tds:GetCapabilities>"),
    )?;
    let media = between(&caps, "Media>", "XAddr>", "<").map(url_path).unwrap_or_else(|| "/onvif/media_service".into());
    Ok((media, between(&caps, "PTZ>", "XAddr>", "<").map(url_path)))
}

/// Pergunta à câmera os endereços RTSP de cada canal (`GetStreamUri`).
pub fn stream_uris(d: &Device) -> Result<Streams, String> {
    let (media, _) = media_path(d)?;
    let call = |body: &str| post(&d.host, d.onvif_port, &media, &envelope(&d.user, &d.password, body));
    let profiles = parse_profiles(&call("<trt:GetProfiles/>")?);
    let mut out = Streams { rtsp_port: 554, paths: Vec::new() };
    for (main, sub) in channel_profiles(&profiles) {
        let get = |tok: &str| -> Result<(u16, String), String> {
            let xml = call(&format!(
                "<trt:GetStreamUri><trt:StreamSetup><tt:Stream>RTP-Unicast</tt:Stream><tt:Transport><tt:Protocol>RTSP</tt:Protocol></tt:Transport></trt:StreamSetup><trt:ProfileToken>{tok}</trt:ProfileToken></trt:GetStreamUri>"
            ))?;
            text_of(&xml, "Uri")
                .and_then(split_stream_uri)
                .ok_or_else(|| crate::i18n::tr("a câmera não informou o endereço de vídeo").to_string())
        };
        let (port, m) = get(&main)?;
        let (_, s) = get(&sub)?;
        out.rtsp_port = port;
        out.paths.push([m, s]);
    }
    if out.paths.is_empty() {
        return Err(crate::i18n::tr("nenhum perfil de mídia encontrado").into());
    }
    Ok(out)
}

/// Relógio atual da câmera em UTC (pedido sem autenticação).
fn parse_camera_time(xml: &str) -> Option<chrono::NaiveDateTime> {
    let utc = *blocks(xml, "UTCDateTime").first()?;
    let n = |tag: &str| text_of(utc, tag)?.parse::<u32>().ok();
    chrono::NaiveDate::from_ymd_opt(n("Year")? as i32, n("Month")?, n("Day")?)?.and_hms_opt(n("Hour")?, n("Minute")?, n("Second")?)
}

fn set_time_body(t: chrono::DateTime<chrono::Utc>) -> String {
    use chrono::{Datelike, Timelike};
    format!(
        "<tds:SetSystemDateAndTime><tds:DateTimeType>Manual</tds:DateTimeType><tds:DaylightSavings>false</tds:DaylightSavings><tds:UTCDateTime><tt:Time><tt:Hour>{}</tt:Hour><tt:Minute>{}</tt:Minute><tt:Second>{}</tt:Second></tt:Time><tt:Date><tt:Year>{}</tt:Year><tt:Month>{}</tt:Month><tt:Day>{}</tt:Day></tt:Date></tds:UTCDateTime></tds:SetSystemDateAndTime>",
        t.hour(), t.minute(), t.second(), t.year(), t.month(), t.day()
    )
}

fn sync_time(d: &Device) -> Result<(), String> {
    let path = "/onvif/device_service";
    let cam = post(&d.host, d.onvif_port, path, &envelope("", "", "<tds:GetSystemDateAndTime/>"))
        .ok()
        .and_then(|x| parse_camera_time(&x));
    // autentica com o relógio da própria câmera, que pode estar errado
    let auth = cam.map(|t| t.and_utc()).unwrap_or_else(chrono::Utc::now);
    let body = set_time_body(chrono::Utc::now());
    post(&d.host, d.onvif_port, path, &envelope_at(&d.user, &d.password, &body, auth)).map(|_| ())
}

fn connect(d: &Device) -> Result<Session, String> {
    let (media, ptz) = media_path(d)?;
    let ptz_path = ptz.ok_or(crate::i18n::tr("esta câmera não informa suporte a PTZ"))?;
    let prof = post(&d.host, d.onvif_port, &media, &envelope(&d.user, &d.password, "<trt:GetProfiles/>"))?;
    // um token por canal (o perfil principal de cada entrada de vídeo)
    let tokens: Vec<String> = channel_profiles(&parse_profiles(&prof)).into_iter().map(|x| x.0).collect();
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
        PtzCmd::ListPresets => format!("<tptz:GetPresets><tptz:ProfileToken>{tok}</tptz:ProfileToken></tptz:GetPresets>"),
        PtzCmd::SyncTime => String::new(),
    }
}

/// Um único trabalhador PTZ mantém a ordem dos comandos (mover → parar).
pub fn spawn_worker(results: Sender<PtzMsg>) -> Sender<PtzJob> {
    let (tx, rx): (Sender<PtzJob>, Receiver<PtzJob>) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("ptz".into())
        .spawn(move || {
            let mut cache: HashMap<String, Session> = HashMap::new();
            while let Ok(job) = rx.recv() {
                let d = &job.device;
                let text = |t: String| {
                    let _ = results.send(PtzMsg::Text(t));
                };
                if matches!(job.cmd, PtzCmd::SyncTime) {
                    match sync_time(d) {
                        Ok(()) => text(crate::i18n::trf("Relógio acertado em {}", &[&d.name])),
                        Err(e) => text(crate::i18n::trf("Não foi possível acertar o relógio de {}: {}", &[&d.name, &e])),
                    }
                    continue;
                }
                let key = format!("{}:{}:{}", d.host, d.onvif_port, d.user);
                if !cache.contains_key(&key) {
                    match connect(d) {
                        Ok(s) => {
                            cache.insert(key.clone(), s);
                        }
                        Err(e) => {
                            text(crate::i18n::trf("PTZ indisponível em {}: {}", &[&d.name, &e]));
                            continue;
                        }
                    }
                }
                let s = &cache[&key];
                let idx = (job.ch.max(1) as usize - 1).min(s.tokens.len() - 1);
                let tok = s.tokens[idx].clone();
                let body = body_for(&job.cmd, &tok);
                match post(&d.host, d.onvif_port, &s.ptz_path, &envelope(&d.user, &d.password, &body)) {
                    Err(e) => {
                        text(format!("PTZ {}: {e}", d.name));
                        cache.remove(&key);
                    }
                    Ok(xml) => match job.cmd {
                        PtzCmd::SetPreset(n) => text(crate::i18n::trf("Posição {} salva em {}", &[&n, &d.name])),
                        PtzCmd::ListPresets => {
                            let _ = results.send(PtzMsg::Presets(d.id, job.ch, parse_presets(&xml)));
                        }
                        _ => {}
                    },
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

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILES: &str = r#"<trt:GetProfilesResponse>
<trt:Profiles token="p0" fixed="true"><tt:Name>main</tt:Name><tt:VideoSourceConfiguration token="v"><tt:SourceToken>cam1</tt:SourceToken></tt:VideoSourceConfiguration></trt:Profiles>
<trt:Profiles fixed="true" token="p1"><tt:VideoSourceConfiguration token="v"><tt:SourceToken>cam1</tt:SourceToken></tt:VideoSourceConfiguration></trt:Profiles>
<trt:Profiles token="p2"><tt:VideoSourceConfiguration token="w"><tt:SourceToken>cam2</tt:SourceToken></tt:VideoSourceConfiguration></trt:Profiles>
</trt:GetProfilesResponse>"#;

    #[test]
    fn perfis_por_canal() {
        let p = parse_profiles(PROFILES);
        assert_eq!(p.len(), 3);
        assert_eq!(channel_profiles(&p), vec![("p0".into(), "p1".into()), ("p2".into(), "p2".into())]);
    }

    #[test]
    fn endereco_sem_senha_em_texto() {
        let (port, path) = split_stream_uri("rtsp://10.0.0.5:8554/user=admin&amp;password=abc&amp;channel=1&amp;stream=0.sdp").unwrap();
        assert_eq!((port, path.as_str()), (8554, "/user={user}&password={pass}&channel=1&stream=0.sdp"));
        let (port, path) = split_stream_uri("rtsp://admin:abc@10.0.0.5/Streaming/Channels/101").unwrap();
        assert_eq!((port, path.as_str()), (554, "/Streaming/Channels/101"));
        let (_, path) = split_stream_uri("rtsp://h/user=admin_password=Xy12_channel=1").unwrap();
        assert_eq!(path, "/user={user}_password={pass}_channel=1");
        assert!(split_stream_uri("http://h/x").is_none());
    }

    #[test]
    fn le_o_endereco_da_resposta() {
        let x = "<trt:GetStreamUriResponse><trt:MediaUri><tt:Uri>rtsp://h:554/onvif1</tt:Uri><tt:InvalidAfterConnect>false</tt:InvalidAfterConnect></trt:MediaUri></trt:GetStreamUriResponse>";
        assert_eq!(text_of(x, "Uri"), Some("rtsp://h:554/onvif1"));
    }

    /// Câmera simulada: responde conforme o pedido.
    fn fake_camera() -> u16 {
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                while !String::from_utf8_lossy(&req).contains("</s:Envelope>") {
                    match s.read(&mut buf) {
                        Ok(n) if n > 0 => req.extend_from_slice(&buf[..n]),
                        _ => break,
                    }
                }
                let req = String::from_utf8_lossy(&req);
                let body = if req.contains("GetCapabilities") {
                    "<tt:Media><tt:XAddr>http://x/onvif/media</tt:XAddr></tt:Media>".to_string()
                } else if req.contains("GetProfiles") {
                    PROFILES.to_string()
                } else {
                    let n = if req.contains(">p0<") { 0 } else if req.contains(">p1<") { 1 } else { 2 };
                    format!("<trt:MediaUri><tt:Uri>rtsp://10.0.0.9:8554/s{n}</tt:Uri></trt:MediaUri>")
                };
                let _ = write!(s, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}");
            }
        });
        port
    }

    #[test]
    fn busca_enderecos_na_camera_simulada() {
        let d = Device { host: "127.0.0.1".into(), onvif_port: fake_camera(), ..Default::default() };
        let s = stream_uris(&d).unwrap();
        assert_eq!(s.rtsp_port, 8554);
        assert_eq!(s.paths, vec![["/s0".to_string(), "/s1".into()], ["/s2".into(), "/s2".into()]]);
    }

    #[test]
    fn posicoes_e_relogio() {
        let x = r#"<tptz:GetPresetsResponse><tptz:Preset token="1"><tt:Name>Portão</tt:Name></tptz:Preset><tptz:Preset token="2"></tptz:Preset></tptz:GetPresetsResponse>"#;
        assert_eq!(parse_presets(x), vec![("1".into(), "Portão".into()), ("2".into(), "2".into())]);
        let x = "<tds:SystemDateAndTime><tt:UTCDateTime><tt:Time><tt:Hour>13</tt:Hour><tt:Minute>5</tt:Minute><tt:Second>9</tt:Second></tt:Time><tt:Date><tt:Year>2026</tt:Year><tt:Month>12</tt:Month><tt:Day>8</tt:Day></tt:Date></tt:UTCDateTime></tds:SystemDateAndTime>";
        let t = parse_camera_time(x).unwrap();
        assert_eq!(t.to_string(), "2026-12-08 13:05:09");
        assert!(set_time_body(t.and_utc()).contains("<tt:Hour>13</tt:Hour>"));
    }
}
