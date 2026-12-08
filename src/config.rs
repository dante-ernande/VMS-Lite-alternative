//! Configuração persistente: dispositivos, pastas e preferências.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum DeviceKind {
    Rtsp,
    Demo,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Debug)]
pub struct ChannelRef {
    pub device: u32,
    pub ch: u8,
}

/// Modelos de endereço RTSP conhecidos.
pub const RTSP_PRESETS: &[(&str, &str)] = &[
    (
        "iCSee / XMEye",
        "/user={user}&password={pass}&channel={ch}&stream={stream}.sdp?real_stream",
    ),
    ("Hikvision", "/Streaming/Channels/{ch}0{stream1}"),
    ("Dahua / Intelbras", "/cam/realmonitor?channel={ch}&subtype={stream}"),
    ("Genérico ONVIF", "/onvif{ch}"),
];

/// Ajustes de um canal (câmera) de um dispositivo.
#[derive(Clone, Serialize, Deserialize, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ChanCfg {
    /// Nome próprio do canal (vazio = nome automático).
    pub name: String,
    /// Rotação em quartos de volta no sentido horário (0..=3).
    pub rotate: u8,
    /// Espelhar horizontalmente.
    pub mirror: bool,
    /// 0 = automática, 1 = sempre principal, 2 = sempre leve.
    pub quality: u8,
    /// Gravar este canal nos horários da agenda.
    pub scheduled: bool,
    /// Sensibilidade própria de movimento (0 = usar a geral).
    pub sensitivity: f32,
    /// Zonas ignoradas pela detecção (ver `motion::Mask`).
    pub ignore: crate::motion::Mask,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Device {
    pub id: u32,
    pub name: String,
    pub kind: DeviceKind,
    pub host: String,
    pub rtsp_port: u16,
    pub onvif_port: u16,
    pub user: String,
    /// Cifrada no arquivo com a DPAPI do Windows.
    #[serde(with = "crate::security::secret")]
    pub password: String,
    pub channels: u8,
    pub path_template: String,
    pub group: String,
    /// Endereços informados pela câmera (ONVIF), por canal: [principal,
    /// secundário]. Vazio = usar `path_template`.
    pub paths: Vec<[String; 2]>,
    /// Ajustes por canal (índice 0 = canal 1).
    pub chans: Vec<ChanCfg>,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            id: 0,
            name: crate::i18n::tr("Nova câmera").into(),
            kind: DeviceKind::Rtsp,
            host: "192.168.1.10".into(),
            rtsp_port: 554,
            onvif_port: 8899,
            user: "admin".into(),
            password: String::new(),
            channels: 1,
            path_template: RTSP_PRESETS[0].1.into(),
            group: crate::i18n::tr("Casa").into(),
            paths: Vec::new(),
            chans: Vec::new(),
        }
    }
}

fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

impl Device {
    /// Endereço RTSP do canal. `main` = fluxo principal (alta resolução).
    pub fn rtsp_url(&self, ch: u8, main: bool) -> String {
        let stream = if main { "0" } else { "1" };
        let stream1 = if main { "1" } else { "2" };
        let template = self
            .paths
            .get(ch.saturating_sub(1) as usize)
            .map(|p| p[usize::from(!main)].as_str())
            .unwrap_or(&self.path_template);
        let path = template
            .replace("{user}", &self.user)
            .replace("{pass}", &self.password)
            .replace("{ch}", &ch.to_string())
            .replace("{ch0}", &(ch.saturating_sub(1)).to_string())
            .replace("{stream}", stream)
            .replace("{stream1}", stream1);
        let path = if path.starts_with('/') { path } else { format!("/{path}") };
        if template.contains("{user}") || self.user.is_empty() {
            format!("rtsp://{}:{}{}", self.host, self.rtsp_port, path)
        } else {
            format!(
                "rtsp://{}:{}@{}:{}{}",
                pct(&self.user),
                pct(&self.password),
                self.host,
                self.rtsp_port,
                path
            )
        }
    }

    pub fn chan(&self, ch: u8) -> ChanCfg {
        self.chans.get(ch.saturating_sub(1) as usize).cloned().unwrap_or_default()
    }

    pub fn chan_mut(&mut self, ch: u8) -> &mut ChanCfg {
        let i = ch.saturating_sub(1) as usize;
        if self.chans.len() <= i {
            self.chans.resize(i + 1, ChanCfg::default());
        }
        &mut self.chans[i]
    }

    pub fn channel_name(&self, ch: u8) -> String {
        let custom = self.chan(ch).name.trim().to_string();
        if !custom.is_empty() {
            return custom;
        }
        if self.channels <= 1 {
            self.name.clone()
        } else {
            crate::i18n::trf("{} · Canal {}", &[&self.name, &ch])
        }
    }
}

/// Limites de resolução oferecidos em Configurações (0 = nativa).
pub const MAX_HEIGHTS: &[(u32, &str)] = &[
    (0, "Nativa da câmera (melhor)"),
    (2160, "Até 4K (2160p)"),
    (1440, "Até 2K (1440p)"),
    (1080, "Até Full HD (1080p)"),
    (720, "Até HD (720p)"),
];

/// Uma visualização salva (layout + câmeras em cada posição).
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct View {
    pub name: String,
    pub layout: usize,
    pub tiles: Vec<Option<ChannelRef>>,
}

impl Default for View {
    fn default() -> Self {
        Self { name: "Visualização".into(), layout: 4, tiles: vec![None; 16] }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    pub devices: Vec<Device>,
    pub next_id: u32,
    pub record_dir: PathBuf,
    pub snapshot_dir: PathBuf,
    pub ffmpeg: String,
    pub hwaccel: bool,
    pub auto_substream: bool,
    pub grid_fps: u32,
    /// Sempre usar o fluxo principal (melhor resolução) em todas as telas.
    pub best_quality: bool,
    /// Altura máxima decodificada do fluxo principal (0 = nativa).
    pub max_height: u32,
    /// Volume do som ao vivo/reprodução (0..=1.5).
    pub audio_volume: f32,
    /// Liga o som sozinho ao ampliar uma câmera (tela única).
    pub audio_auto: bool,
    /// Toca o som das gravações (na velocidade 1×).
    pub audio_playback: bool,
    /// Nos layouts com 6+ telas, decodifica no tamanho da tela.
    pub adaptive_res: bool,
    /// Idioma da interface: "pt", "en" ou "es".
    pub lang: String,
    /// Fechar a janela esconde o app na bandeja (continua gravando).
    pub tray: bool,
    /// Iniciar com o Windows (minimizado na bandeja).
    pub autostart: bool,
    /// Visualizações abertas em janelas separadas (reabertas ao iniciar).
    pub popouts: Vec<usize>,
    pub tour_seconds: u32,
    pub motion_enabled: bool,
    pub motion_sensitivity: f32,
    pub motion_record: bool,
    pub motion_record_secs: u32,
    pub segment_minutes: u32,
    pub dark: bool,
    pub accent: usize,
    pub layout: usize,
    pub tiles: Vec<Option<ChannelRef>>,
    pub show_ptz_panel: bool,
    pub fill_tiles: bool,
    pub show_tree: bool,
    pub views: Vec<View>,
    pub active_view: usize,
    /// Senha do app (hash; vazio = sem senha). Protege Dispositivos e Configurações.
    pub lock_hash: String,
    /// Pedir a senha também para abrir o app.
    pub lock_open: bool,
    /// Trazer vídeo e som pela mesma conexão.
    pub shared_audio: bool,
    /// Nome da saída de som (vazio = padrão do Windows).
    pub audio_device: String,
    /// Avisar quando o som de uma câmera aberta passar do limite.
    pub noise_alert: bool,
    /// Limite do aviso de barulho (pico 0..=1).
    pub noise_threshold: f32,
    pub schedule: crate::storage::Schedule,
    /// Gravar por movimento só nos horários da agenda.
    pub motion_in_schedule: bool,
    /// Segundos guardados antes do movimento (0 = desligado).
    pub prerecord_secs: u32,
    /// Apagar gravações com mais de N dias (0 = nunca).
    pub max_days: u32,
    /// Tamanho máximo das gravações em GB (0 = sem limite).
    pub max_gb: u32,
    /// Notificação do Windows em movimento e barulho.
    pub notify: bool,
    /// Avisos por Telegram e e-mail.
    pub alerts: crate::alerts::AlertCfg,
    /// Gravar o log de diagnóstico.
    pub diag_log: bool,
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

impl Default for Config {
    fn default() -> Self {
        let demo = Device {
            id: 1,
            name: crate::i18n::tr("Demonstração").into(),
            kind: DeviceKind::Demo,
            host: "demo".into(),
            channels: 4,
            group: crate::i18n::tr("Exemplo").into(),
            ..Default::default()
        };
        let mut tiles = vec![None; 16];
        for (i, t) in tiles.iter_mut().enumerate().take(4) {
            *t = Some(ChannelRef { device: 1, ch: i as u8 + 1 });
        }
        Self {
            devices: vec![demo],
            next_id: 2,
            record_dir: home().join("Videos").join("VMS Lite"),
            snapshot_dir: home().join("Pictures").join("VMS Lite"),
            ffmpeg: "ffmpeg".into(),
            hwaccel: true,
            auto_substream: true,
            grid_fps: 15,
            best_quality: true,
            max_height: 0,
            audio_volume: 0.8,
            audio_auto: true,
            audio_playback: true,
            adaptive_res: true,
            lang: "pt".into(),
            tray: true,
            autostart: false,
            popouts: Vec::new(),
            tour_seconds: 10,
            motion_enabled: true,
            motion_sensitivity: 0.6,
            motion_record: false,
            motion_record_secs: 30,
            segment_minutes: 10,
            dark: true,
            accent: 0,
            layout: 4,
            tiles,
            show_ptz_panel: true,
            fill_tiles: true,
            show_tree: true,
            views: Vec::new(),
            active_view: 0,
            lock_hash: String::new(),
            lock_open: false,
            shared_audio: true,
            audio_device: String::new(),
            noise_alert: false,
            noise_threshold: 0.5,
            schedule: Default::default(),
            motion_in_schedule: false,
            prerecord_secs: 0,
            max_days: 0,
            max_gb: 0,
            notify: false,
            alerts: Default::default(),
            diag_log: false,
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(home);
        base.join("VMS Lite").join("config.json")
    }

    pub fn load() -> Self {
        let mut c: Config = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        c.normalize();
        if c.next_id <= c.devices.iter().map(|d| d.id).max().unwrap_or(0) {
            c.next_id = c.devices.iter().map(|d| d.id).max().unwrap_or(0) + 1;
        }
        c
    }

    /// Garante tamanhos e ao menos duas visualizações.
    pub fn normalize(&mut self) {
        self.tiles.resize(16, None);
        if self.views.is_empty() {
            self.views.push(View { name: crate::i18n::trf("Visualização {}", &[&1]), layout: self.layout, tiles: self.tiles.clone() });
            self.views.push(View { name: crate::i18n::trf("Visualização {}", &[&2]), layout: 2, tiles: vec![None; 16] });
            self.active_view = 0;
        }
        for v in &mut self.views {
            v.tiles.resize(16, None);
        }
        self.active_view = self.active_view.min(self.views.len() - 1);
        self.audio_volume = self.audio_volume.clamp(0.0, 1.5);
        if !MAX_HEIGHTS.iter().any(|(h, _)| *h == self.max_height) {
            self.max_height = 0;
        }
    }

    pub fn save(&self) {
        let p = Self::path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }

    pub fn device(&self, id: u32) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }

    pub fn channel_name(&self, c: ChannelRef) -> String {
        self.device(c.device)
            .map(|d| d.channel_name(c.ch))
            .unwrap_or_else(|| crate::i18n::tr("Câmera removida").into())
    }

    pub fn all_channels(&self) -> Vec<ChannelRef> {
        let mut v = Vec::new();
        for d in &self.devices {
            for ch in 1..=d.channels.max(1) {
                v.push(ChannelRef { device: d.id, ch });
            }
        }
        v
    }

    pub fn chan(&self, c: ChannelRef) -> ChanCfg {
        self.device(c.device).map(|d| d.chan(c.ch)).unwrap_or_default()
    }

    pub fn chan_mut(&mut self, c: ChannelRef) -> Option<&mut ChanCfg> {
        self.devices.iter_mut().find(|d| d.id == c.device).map(|d| d.chan_mut(c.ch))
    }

    pub fn cam_dir(&self, c: ChannelRef) -> PathBuf {
        self.record_dir.join(format!("cam{}_{}", c.device, c.ch))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monta_enderecos_rtsp() {
        let mut d = Device { host: "h".into(), password: "p@ss".into(), ..Default::default() };
        assert_eq!(d.rtsp_url(2, false), "rtsp://h:554/user=admin&password=p@ss&channel=2&stream=1.sdp?real_stream");
        d.path_template = RTSP_PRESETS[1].1.into();
        assert_eq!(d.rtsp_url(1, true), "rtsp://admin:p%40ss@h:554/Streaming/Channels/101");
        // o endereço vindo da câmera vale para o canal que ele cobre
        d.paths = vec![["/a".into(), "/b".into()]];
        assert_eq!(d.rtsp_url(1, false), "rtsp://admin:p%40ss@h:554/b");
        assert!(d.rtsp_url(2, true).ends_with("/Streaming/Channels/201"));
    }
}
