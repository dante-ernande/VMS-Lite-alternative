//! Estado do aplicativo e lógica central (fluxos, gravação, eventos).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime};
use egui::{Color32, TextureHandle, TextureOptions};

use crate::audio::{self, AudioHandle, AudioSource, AudioStatus};
use crate::config::{ChannelRef, Config, Device, DeviceKind};
use crate::onvif::{self, Found, PtzCmd, PtzJob, PtzMsg};
use crate::theme::Pal;
use crate::video::{self, Handle, Recorder, Source, Spec, Status};
use crate::i18n::tr;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Live,
    Playback,
    Devices,
    Events,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EvKind {
    Motion,
    Connection,
    Record,
    Snapshot,
    Ptz,
    System,
    Noise,
}

impl EvKind {
    pub fn label(self) -> &'static str {
        match self {
            EvKind::Motion => crate::i18n::tr("Movimento"),
            EvKind::Connection => crate::i18n::tr("Conexão"),
            EvKind::Record => crate::i18n::tr("Gravação"),
            EvKind::Snapshot => crate::i18n::tr("Foto"),
            EvKind::Ptz => "PTZ",
            EvKind::Noise => crate::i18n::tr("Barulho"),
            EvKind::System => crate::i18n::tr("Sistema"),
        }
    }
    pub fn color(self, p: &Pal) -> Color32 {
        match self {
            EvKind::Motion => p.warn,
            EvKind::Connection => Color32::from_rgb(90, 170, 255),
            EvKind::Record => p.bad,
            EvKind::Snapshot => p.ok,
            EvKind::Ptz => Color32::from_rgb(170, 130, 255),
            EvKind::System => p.dim,
            EvKind::Noise => Color32::from_rgb(255, 120, 190),
        }
    }
}

pub struct Event {
    pub time: DateTime<Local>,
    pub kind: EvKind,
    pub cam: Option<ChannelRef>,
    pub source: String,
    pub text: String,
}

pub struct LiveStream {
    pub handle: Handle,
    pub cam: ChannelRef,
    pub last_used: Instant,
    pub tex: Option<TextureHandle>,
    pub tex_seq: u64,
    pub last_status: Status,
    pub motion_seen: Option<Instant>,
    pub main: bool,
    /// Uso de CPU / memória do ffmpeg deste fluxo.
    pub cpu: crate::perf::CpuMeter,
    pub mem_mb: f32,
    pub gpu: f32,
}

/// Zoom digital de uma tela: fator e centro (em coordenadas da imagem, 0..1).
#[derive(Clone, Copy)]
pub struct DZoom {
    pub cam: ChannelRef,
    pub z: f32,
    pub c: egui::Pos2,
}

pub const ZOOM_MAX: f32 = 8.0;

pub struct TileView {
    /// Fonte do quadro (desenhada na GPU por `gpu::paint`).
    pub src: Arc<video::Shared>,
    /// Já chegou ao menos um quadro.
    pub has_frame: bool,
    /// Textura RGB — só no modo de compatibilidade (sem shader).
    pub tex: Option<egui::TextureId>,
    pub status: Status,
    pub fps: f32,
    pub motion: bool,
    pub res: [usize; 2],
}

pub struct RecFile {
    pub path: PathBuf,
    pub start: NaiveDateTime,
    pub dur: f64,
    pub estimated: bool,
}

pub struct Player {
    pub cam: Option<ChannelRef>,
    pub date: NaiveDate,
    pub files: Vec<RecFile>,
    pub scanned: Option<Instant>,
    pub cur: Option<usize>,
    pub handle: Option<Handle>,
    pub tex: Option<TextureHandle>,
    pub tex_seq: u64,
    pub base: f64,
    pub t0: Instant,
    pub speed: f32,
    pub paused: bool,
    /// Som da gravação em reprodução (só na velocidade 1×).
    pub audio: Option<AudioHandle>,
    /// Resolução do vídeo em reprodução.
    pub res: [usize; 2],
    /// Último quadro exibido (continua na tela durante a pausa).
    pub last_src: Option<Arc<video::Shared>>,
    /// Janela visível da linha do tempo (segundos do dia).
    pub view_start: f64,
    pub view_span: f64,
    /// Trecho marcado para exportar (segundos do dia).
    pub mark_in: Option<f64>,
    pub mark_out: Option<f64>,
    /// Posição sendo arrastada.
    pub scrub: Option<f64>,
    /// Prévia: (segundo do dia, imagem).
    pub thumb: Option<(f64, TextureHandle)>,
    pub thumb_busy: bool,
    pub exporting: bool,
}

/// Som ao vivo de uma câmera.
pub struct LiveAudio {
    pub cam: ChannelRef,
    pub url: String,
    /// Usando o fluxo principal (o secundário não tinha som).
    pub main: bool,
    pub handle: AudioHandle,
}

impl Player {
    pub fn pos(&self) -> f64 {
        if self.paused || self.handle.is_none() {
            self.base
        } else {
            self.base + self.t0.elapsed().as_secs_f64() * self.speed as f64
        }
    }
}

pub enum Bg {
    Test(Result<String, String>),
    Found(Vec<Found>),
    Snapshot(Result<PathBuf, String>, String),
    Duration(PathBuf, Option<f64>),
    FfmpegCheck(Result<String, String>),
    Storage(crate::storage::Report),
    Thumb(f64, Option<egui::ColorImage>),
    Streams(Result<onvif::Streams, String>),
    Export(Result<PathBuf, String>),
    /// Resultado de um aviso externo; `true` = pedido pelo botão de teste.
    Alert(Result<(), String>, bool),
}

pub struct App {
    pub cfg: Config,
    pub pal: Pal,
    pub tab: Tab,
    pub selected: usize,
    pub maximized: Option<usize>,
    pub immersive: bool,
    pub tile_quality: [u8; 16],
    /// Limite de resolução usado por tela no último quadro (ver `want_cap`).
    pub tile_cap: [u32; 16],
    pub zoom: HashMap<usize, DZoom>,
    pub streams: HashMap<String, LiveStream>,
    pub recorders: HashMap<ChannelRef, Recorder>,
    pub manual_rec: HashSet<ChannelRef>,
    pub auto_rec: HashMap<ChannelRef, Instant>,
    pub rec_retry: HashMap<ChannelRef, Instant>,
    pub rec_check: Instant,
    pub events: VecDeque<Event>,
    pub ev_filter: Option<EvKind>,
    pub unseen_events: usize,
    pub motion_last: HashMap<ChannelRef, Instant>,
    pub ptz_tx: Sender<PtzJob>,
    pub ptz_rx: Receiver<PtzMsg>,
    /// Posições salvas por câmera (lidas ao selecionar).
    pub presets: HashMap<ChannelRef, Vec<(String, String)>>,
    pub ptz_dir: Option<(f32, f32, f32)>,
    pub ptz_speed: f32,
    pub preset: u32,
    pub bg_tx: Sender<Bg>,
    pub bg_rx: Receiver<Bg>,
    pub frame: u64,
    pub shot: Option<PathBuf>,
    pub shot_sent: bool,
    pub toast: Option<(String, Instant)>,
    pub search: String,
    pub collapsed: HashSet<u32>,
    pub tour: bool,
    pub tour_last: Instant,
    pub tour_offset: usize,
    pub form: Option<Device>,
    pub form_is_new: bool,
    pub form_show_pass: bool,
    pub form_test: Option<Result<String, String>>,
    pub testing: bool,
    pub found: Option<Vec<Found>>,
    pub discovering: bool,
    pub confirm_delete: Option<u32>,
    pub player: Player,
    pub durations: HashMap<PathBuf, f64>,
    pub probing: HashSet<PathBuf>,
    pub dirty: bool,
    pub last_save: Instant,
    pub ffmpeg_info: Option<Result<String, String>>,
    pub applied_theme: (bool, usize),
    /// Som ao vivo tocando agora.
    pub live_audio: Option<LiveAudio>,
    /// Câmera cujo som o usuário quer ouvir.
    pub audio_want: Option<ChannelRef>,
    /// O som atual foi ligado sozinho ao ampliar (desliga ao voltar ao mosaico).
    pub audio_is_auto: bool,
    /// Câmera em destaque no último quadro (tela única ou ampliada).
    pub last_focus: Option<ChannelRef>,
    /// Medições de desempenho (atualizadas 1×/s).
    pub perf: Perf,
    /// Janelas auxiliares.
    pub show_perf: bool,
    pub show_help: bool,
    /// Tela ampliada em cada janela separada (índice da visualização → tela).
    pub popout_max: HashMap<usize, Option<usize>>,
    /// Ícone na bandeja (não existe no modo --screenshot).
    pub tray: Option<crate::tray::Tray>,
    /// Iniciado com --minimized (início com o Windows): vai para a bandeja.
    pub start_in_tray: bool,
    pub tray_hint_shown: bool,
    /// Senha digitada nesta sessão: libera o app / Dispositivos e Configurações.
    pub unlocked: bool,
    pub admin_unlocked: bool,
    pub lock_input: String,
    pub lock_new: String,
    pub lock_error: bool,
    /// Buffers de pré-gravação (câmeras aguardando movimento).
    pub prebufs: HashMap<ChannelRef, crate::storage::PreBuffer>,
    /// Próxima passada do limite de disco / medição de uso.
    pub storage_next: Instant,
    pub storage_busy: bool,
    pub disk_usage: std::collections::BTreeMap<String, u64>,
    pub noise_last: HashMap<ChannelRef, Instant>,
    pub notified: HashMap<ChannelRef, Instant>,
    /// Câmera com o editor de zonas aberto.
    pub zone_edit: Option<ChannelRef>,
    /// Saídas de som (listadas ao abrir as Configurações).
    pub audio_outputs: Option<Vec<String>>,
    /// Taxa da saída de som escolhida: (nome, taxa).
    pub out_rate: (String, u32),
}

#[derive(Default)]
pub struct Perf {
    pub last: Option<Instant>,
    pub app: crate::perf::CpuMeter,
    pub app_mem: f32,
    pub audio: crate::perf::CpuMeter,
    pub rec: HashMap<ChannelRef, crate::perf::CpuMeter>,
    /// Só existe com o painel aberto (a leitura não é de graça).
    pub gpu: Option<crate::gpustat::GpuMeter>,
    pub app_gpu: f32,
}

/// Identificadores de layout exibidos na barra inferior.
/// 1xx = variações com a mesma quantidade de telas (ex.: 102 = 2 empilhadas).
pub const LAYOUTS: &[usize] = &[1, 2, 102, 103, 105, 4, 6, 8, 9, 16];

/// Quantidade de telas de um layout.
pub fn layout_count(id: usize) -> usize {
    layout_cells(id).len()
}

pub fn layout_name(id: usize) -> &'static str {
    match id {
        1 => crate::i18n::tr("1 tela"),
        2 => crate::i18n::tr("2 telas lado a lado"),
        102 => crate::i18n::tr("2 telas empilhadas (ideal p/ câmera dupla ou panorâmica)"),
        103 => crate::i18n::tr("1 larga + 2 (câmera dupla em destaque)"),
        105 => crate::i18n::tr("1 larga + 4 (câmera dupla em destaque)"),
        4 => crate::i18n::tr("4 telas"),
        6 => crate::i18n::tr("1 grande + 5"),
        8 => crate::i18n::tr("1 grande + 7"),
        9 => crate::i18n::tr("9 telas"),
        _ => crate::i18n::tr("16 telas"),
    }
}

/// Células normalizadas (x, y, w, h) para cada layout.
pub fn layout_cells(id: usize) -> Vec<(f32, f32, f32, f32)> {
    let grid = |k: usize| {
        let s = 1.0 / k as f32;
        (0..k * k).map(move |i| ((i % k) as f32 * s, (i / k) as f32 * s, s, s)).collect::<Vec<_>>()
    };
    match id {
        1 => vec![(0.0, 0.0, 1.0, 1.0)],
        2 => vec![(0.0, 0.0, 0.5, 1.0), (0.5, 0.0, 0.5, 1.0)],
        102 => vec![(0.0, 0.0, 1.0, 0.5), (0.0, 0.5, 1.0, 0.5)],
        103 => vec![(0.0, 0.0, 1.0, 0.55), (0.0, 0.55, 0.5, 0.45), (0.5, 0.55, 0.5, 0.45)],
        105 => {
            let mut v = vec![(0.0, 0.0, 1.0, 0.62)];
            for i in 0..4 {
                v.push((i as f32 * 0.25, 0.62, 0.25, 0.38));
            }
            v
        }
        4 => grid(2),
        6 => {
            let s = 1.0 / 3.0;
            vec![
                (0.0, 0.0, 2.0 * s, 2.0 * s),
                (2.0 * s, 0.0, s, s),
                (2.0 * s, s, s, s),
                (0.0, 2.0 * s, s, s),
                (s, 2.0 * s, s, s),
                (2.0 * s, 2.0 * s, s, s),
            ]
        }
        8 => {
            let s = 0.25;
            let mut v = vec![(0.0, 0.0, 0.75, 0.75)];
            for i in 0..3 {
                v.push((0.75, i as f32 * s, s, s));
            }
            for i in 0..4 {
                v.push((i as f32 * s, 0.75, s, s));
            }
            v
        }
        9 => grid(3),
        _ => grid(4),
    }
}

fn i420_len_ok(buf: &[u8], w: usize, h: usize) -> bool {
    w > 0 && h > 0 && buf.len() >= video::i420_len(w, h)
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<PathBuf>, minimized: bool) -> Self {
        crate::theme::install_fonts(&cc.egui_ctx);
        // no modo --screenshot o idioma vem de VMS_LITE_LANG (e vale para os
        // nomes de exemplo da configuração padrão)
        let shot_lang = shot.as_ref().and_then(|_| std::env::var("VMS_LITE_LANG").ok());
        if let Some(l) = &shot_lang {
            crate::i18n::set(l);
        }
        let mut cfg = if shot.is_some() { Config::default() } else { Config::load() };
        if let Some(l) = shot_lang {
            cfg.lang = l;
        }
        crate::i18n::set(&cfg.lang);
        let pal = Pal::new(cfg.dark, cfg.accent);
        pal.apply(&cc.egui_ctx);
        let (ptz_res_tx, ptz_rx) = std::sync::mpsc::channel();
        let ptz_tx = onvif::spawn_worker(ptz_res_tx);
        let (bg_tx, bg_rx) = std::sync::mpsc::channel();
        let now = Instant::now();
        let mut app = Self {
            pal,
            tab: Tab::Live,
            selected: 0,
            maximized: None,
            immersive: false,
            tile_quality: [0; 16],
            tile_cap: [0; 16],
            zoom: HashMap::new(),
            streams: HashMap::new(),
            recorders: HashMap::new(),
            manual_rec: HashSet::new(),
            auto_rec: HashMap::new(),
            rec_retry: HashMap::new(),
            rec_check: now,
            events: VecDeque::new(),
            ev_filter: None,
            unseen_events: 0,
            motion_last: HashMap::new(),
            ptz_tx,
            ptz_rx,
            presets: HashMap::new(),
            ptz_dir: None,
            ptz_speed: 0.5,
            preset: 1,
            bg_tx,
            bg_rx,
            frame: 0,
            shot,
            shot_sent: false,
            toast: None,
            search: String::new(),
            collapsed: HashSet::new(),
            tour: false,
            tour_last: now,
            tour_offset: 0,
            form: None,
            form_is_new: false,
            form_show_pass: false,
            form_test: None,
            testing: false,
            found: None,
            discovering: false,
            confirm_delete: None,
            player: Player {
                cam: None,
                date: Local::now().date_naive(),
                files: Vec::new(),
                scanned: None,
                cur: None,
                handle: None,
                tex: None,
                tex_seq: 0,
                base: 0.0,
                t0: now,
                speed: 1.0,
                paused: false,
                audio: None,
                res: [1280, 720],
                last_src: None,
                view_start: 0.0,
                view_span: 86400.0,
                mark_in: None,
                mark_out: None,
                scrub: None,
                thumb: None,
                thumb_busy: false,
                exporting: false,
            },
            durations: HashMap::new(),
            probing: HashSet::new(),
            dirty: false,
            last_save: now,
            ffmpeg_info: None,
            applied_theme: (cfg.dark, cfg.accent),
            live_audio: None,
            audio_want: None,
            audio_is_auto: false,
            last_focus: None,
            perf: Perf::default(),
            show_perf: false,
            show_help: false,
            popout_max: HashMap::new(),
            tray: None,
            start_in_tray: false,
            tray_hint_shown: false,
            unlocked: false,
            admin_unlocked: false,
            lock_input: String::new(),
            lock_new: String::new(),
            lock_error: false,
            prebufs: HashMap::new(),
            storage_next: now + Duration::from_secs(30),
            storage_busy: false,
            disk_usage: Default::default(),
            noise_last: HashMap::new(),
            notified: HashMap::new(),
            zone_edit: None,
            audio_outputs: None,
            out_rate: (cfg.audio_device.clone(), audio::output_rate(&cfg.audio_device)),
            cfg,
        };
        app.cfg.normalize();
        if !LAYOUTS.contains(&app.cfg.layout) {
            app.cfg.layout = 4;
        }
        for v in &mut app.cfg.views {
            if !LAYOUTS.contains(&v.layout) {
                v.layout = 4;
            }
        }
        app.player.cam = app.cfg.all_channels().first().copied();
        if let Ok(d) = std::env::var("VMS_LITE_RECDIR") {
            app.cfg.record_dir = d.into();
        }
        if let Ok(t) = std::env::var("VMS_LITE_TAB") {
            app.tab = match t.as_str() {
                "playback" => Tab::Playback,
                "devices" => Tab::Devices,
                "events" => Tab::Events,
                "settings" => Tab::Settings,
                _ => Tab::Live,
            };
        }
        match std::env::var("VMS_LITE_PANEL").as_deref() {
            Ok("perf") => app.show_perf = true,
            Ok("help") => app.show_help = true,
            _ => {}
        }
        if app.shot.is_none() {
            crate::i18n::set(&app.cfg.lang);
            app.tray = Some(crate::tray::Tray::new(&cc.egui_ctx, (tr("Abrir o VMS Lite"), tr("Sair"))));
            app.start_in_tray = minimized;
            // a configuração segue o que está de fato no registro do Windows
            app.cfg.autostart = crate::tray::autostart_enabled();
            // regrava logo: cifra as senhas salvas por versões anteriores
            app.dirty = true;
        }
        app.log(EvKind::System, None, tr("VMS Lite iniciado"));
        let weak: Vec<(String, &str)> = app
            .cfg
            .devices
            .iter()
            .filter_map(|d| crate::security::weak_password(d).map(|w| (d.name.clone(), w)))
            .collect();
        for (name, why) in weak {
            app.log(EvKind::System, None, format!("{name}: {}", tr(why)));
        }
        app.unseen_events = 0;
        app
    }

    pub fn saving_allowed(&self) -> bool {
        self.shot.is_none()
    }

    pub fn log(&mut self, kind: EvKind, cam: Option<ChannelRef>, text: impl Into<String>) {
        let source = cam.map(|c| self.cfg.channel_name(c)).unwrap_or_else(|| "Sistema".into());
        let ev = Event { time: Local::now(), kind, cam, source, text: text.into() };
        if self.saving_allowed() {
            let line = format!("{}\t{}\t{}\t{}\n", ev.time.format("%Y-%m-%d %H:%M:%S"), kind.label(), ev.source, ev.text);
            let dir = self.cfg.record_dir.clone();
            let _ = std::fs::create_dir_all(&dir);
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("eventos.log")) {
                let _ = f.write_all(line.as_bytes());
            }
        }
        crate::diag::log(&format!("{} · {} · {}", kind.label(), ev.source, ev.text));
        self.events.push_front(ev);
        self.events.truncate(1000);
        if self.tab != Tab::Events {
            self.unseen_events += 1;
        }
    }

    pub fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    // ------------------------------------------------------------ mosaico

    pub fn tile_count(&self) -> usize {
        layout_count(self.cfg.layout)
    }

    pub fn set_layout(&mut self, id: usize) {
        self.cfg.layout = id;
        self.maximized = None;
        self.selected = self.selected.min(self.tile_count() - 1);
        self.zoom.clear();
        self.mark_dirty();
    }

    /// Salva o mosaico atual na visualização ativa e carrega outra.
    pub fn switch_view(&mut self, k: usize) {
        if k >= self.cfg.views.len() {
            return;
        }
        let a = self.cfg.active_view.min(self.cfg.views.len() - 1);
        self.cfg.views[a].layout = self.cfg.layout;
        self.cfg.views[a].tiles = self.cfg.tiles.clone();
        self.cfg.active_view = k;
        self.cfg.layout = self.cfg.views[k].layout;
        self.cfg.tiles = self.cfg.views[k].tiles.clone();
        self.cfg.tiles.resize(16, None);
        self.tour = false;
        self.maximized = None;
        self.selected = 0;
        self.zoom.clear();
        self.tile_quality = [0; 16];
        self.mark_dirty();
    }

    pub fn add_view(&mut self) {
        let n = self.cfg.views.len() + 1;
        self.cfg.views.push(crate::config::View { name: crate::i18n::trf("Visualização {}", &[&n]), layout: 4, tiles: vec![None; 16] });
        self.switch_view(self.cfg.views.len() - 1);
    }

    pub fn remove_view(&mut self, k: usize) {
        if self.cfg.views.len() <= 1 || k >= self.cfg.views.len() {
            return;
        }
        let active = self.cfg.active_view;
        if k == active {
            let other = if k == 0 { 1 } else { k - 1 };
            self.switch_view(other);
        }
        self.cfg.views.remove(k);
        if self.cfg.active_view > k {
            self.cfg.active_view -= 1;
        }
        // janelas separadas apontam por índice
        self.cfg.popouts.retain(|x| *x != k);
        for x in self.cfg.popouts.iter_mut() {
            if *x > k {
                *x -= 1;
            }
        }
        self.popout_max.clear();
        self.mark_dirty();
    }

    /// Zoom digital atual da tela (1.0 = sem zoom).
    pub fn tile_zoom(&self, i: usize, cam: Option<ChannelRef>) -> Option<DZoom> {
        let z = self.zoom.get(&i)?;
        (Some(z.cam) == cam && z.z > 1.001).then_some(*z)
    }

    /// Câmera exibida em cada posição (considera a ronda automática).
    pub fn tile_cam(&self, i: usize) -> Option<ChannelRef> {
        if self.tour {
            let all = self.cfg.all_channels();
            if all.is_empty() {
                return None;
            }
            let n = self.tile_count();
            if all.len() <= n {
                return all.get(i).copied();
            }
            Some(all[(self.tour_offset + i) % all.len()])
        } else {
            self.cfg.tiles.get(i).copied().flatten().filter(|c| {
                self.cfg.device(c.device).map(|d| c.ch <= d.channels.max(1)).unwrap_or(false)
            })
        }
    }

    pub fn tile_main(&self, i: usize) -> bool {
        // ajuste da tela (menu) > ajuste da câmera > padrão
        let per_cam = self.tile_cam(i).map(|c| self.cfg.chan(c).quality).unwrap_or(0);
        let q = if self.tile_quality[i.min(15)] != 0 { self.tile_quality[i.min(15)] } else { per_cam };
        match q {
            1 => true,
            2 => false,
            _ => {
                self.cfg.best_quality
                    || !self.cfg.auto_substream
                    || self.maximized.is_some()
                    || self.tile_count() <= 2
                    || self.tile_zoom(i, self.tile_cam(i)).is_some()
            }
        }
    }

    /// Layout e câmeras de uma visualização (a ativa vive em `cfg.tiles`).
    pub fn view_tiles(&self, k: usize) -> (usize, Vec<Option<ChannelRef>>) {
        if k == self.cfg.active_view {
            (self.cfg.layout, self.cfg.tiles.clone())
        } else {
            self.cfg.views.get(k).map(|v| (v.layout, v.tiles.clone())).unwrap_or((4, vec![None; 16]))
        }
    }

    /// Fluxo principal? Para telas fora do mosaico principal (janelas separadas).
    pub fn cam_main(&self, c: ChannelRef, tiles_shown: usize) -> bool {
        match self.cfg.chan(c).quality {
            1 => true,
            2 => false,
            _ => self.cfg.best_quality || !self.cfg.auto_substream || tiles_shown <= 2,
        }
    }

    pub fn visible_tiles(&self) -> Vec<usize> {
        match self.maximized {
            Some(m) => vec![m],
            None => (0..self.tile_count()).collect(),
        }
    }

    /// Limite de altura para o fluxo principal de uma tela. Nos layouts com
    /// muitas telas (6+) e com "resolução adaptativa" ligada, decodifica só o
    /// necessário para o tamanho da tela; ampliada, com zoom ou em layouts de
    /// até 4 telas usa a resolução nativa (ou o limite das Configurações).
    pub fn want_cap(&self, i: usize, tile_px_h: f32) -> u32 {
        let small_tiles = self.maximized.is_none() && self.tile_count() >= 6;
        self.cap_for(small_tiles && self.tile_zoom(i, self.tile_cam(i)).is_none(), tile_px_h)
    }

    /// Ver `want_cap`: `small` = tela pequena num layout de 6+ telas, sem zoom.
    pub fn cap_for(&self, small: bool, tile_px_h: f32) -> u32 {
        let base = self.cfg.max_height;
        if !self.cfg.adaptive_res || !small {
            return base;
        }
        let need = tile_px_h * 1.25;
        let step = [720u32, 1080, 1440, 2160].into_iter().find(|s| *s as f32 >= need).unwrap_or(0);
        match (base, step) {
            (0, s) => s,
            (b, 0) => b,
            (b, s) => b.min(s),
        }
    }

    /// Sensibilidade de movimento da câmera (0 = detecção desligada).
    fn sens_for(&self, c: ChannelRef) -> f32 {
        if !self.cfg.motion_enabled {
            return 0.0;
        }
        let own = self.cfg.chan(c).sensitivity;
        if own > 0.0 { own } else { self.cfg.motion_sensitivity.max(0.01) }
    }

    fn stream_spec(&self, c: ChannelRef, main: bool, cap: u32) -> Option<(String, Spec)> {
        let d = self.cfg.device(c.device)?;
        let sens = self.sens_for(c);
        Some(match d.kind {
            DeviceKind::Demo => {
                let (w, h) = if main { (1280, 720) } else { (480, 270) };
                (
                    format!("demo|{}|{}|{}", c.device, c.ch, main),
                    Spec {
                        source: Source::Demo { ch: c.ch },
                        w,
                        h,
                        max_h: 0,
                        fps_limit: if main { 25 } else { self.cfg.grid_fps },
                        ffmpeg: String::new(),
                        sens,
                        audio_rate: 0,
                    },
                )
            }
            DeviceKind::Rtsp => {
                let url = d.rtsp_url(c.ch, main);
                // fluxo principal: resolução nativa (ou o limite escolhido);
                // fluxo secundário: já é pequeno, decodifica como vem
                let (max_h, fps) = if main { (cap, 0) } else { (0, self.cfg.grid_fps) };
                let audio_rate = if self.cfg.shared_audio { self.out_rate.1 } else { 0 };
                (
                    format!("{url}|{max_h}|{fps}|{}|{}|{audio_rate}", self.cfg.hwaccel, self.cfg.ffmpeg),
                    Spec {
                        source: Source::Rtsp { url, hwaccel: self.cfg.hwaccel },
                        w: 0,
                        h: 0,
                        max_h,
                        fps_limit: fps,
                        ffmpeg: self.cfg.ffmpeg.clone(),
                        sens,
                        audio_rate,
                    },
                )
            }
        })
    }

    /// Garante que o fluxo exista e devolve sua chave.
    pub fn touch_stream(&mut self, ctx: &egui::Context, c: ChannelRef, main: bool, cap: u32) -> Option<String> {
        let (key, spec) = self.stream_spec(c, main, cap)?;
        let now = Instant::now();
        if let Some(s) = self.streams.get_mut(&key) {
            s.last_used = now;
        } else {
            let handle = video::start(spec, ctx.clone());
            self.streams.insert(
                key.clone(),
                LiveStream {
                    handle,
                    cam: c,
                    last_used: now,
                    tex: None,
                    tex_seq: 0,
                    last_status: Status::Connecting,
                    motion_seen: None,
                    main,
                    cpu: Default::default(),
                    mem_mb: 0.0,
                    gpu: 0.0,
                },
            );
        }
        Some(key)
    }

    /// Atualiza a textura do fluxo (somente quando há quadro novo).
    pub fn view(&mut self, ctx: &egui::Context, key: &str) -> Option<TileView> {
        let s = self.streams.get_mut(key)?;
        let inner = s.handle.shared.inner.lock().ok()?;
        let status = inner.status.clone();
        // modo de compatibilidade: converte na CPU quando não há shader
        if !crate::gpu::available() && inner.seq != s.tex_seq && inner.buf.len() >= video::i420_len(inner.w, inner.h) && inner.seq > 0 {
            let rgb = video::i420_to_rgb(&inner.buf, inner.w, inner.h, inner.full_range, inner.bt709);
            let img = egui::ColorImage::from_rgb([inner.w, inner.h], &rgb);
            match &mut s.tex {
                Some(t) => t.set(img, TextureOptions::LINEAR),
                None => s.tex = Some(ctx.load_texture(key, img, TextureOptions::LINEAR)),
            }
            s.tex_seq = inner.seq;
        }
        let motion = inner.motion_at.map(|t| t.elapsed() < Duration::from_secs(3)).unwrap_or(false);
        let v = TileView {
            src: s.handle.shared.clone(),
            has_frame: inner.seq > 0,
            tex: if inner.seq > 0 { s.tex.as_ref().map(|t| t.id()) } else { None },
            status,
            fps: inner.fps,
            motion,
            res: [inner.w, inner.h],
        };
        Some(v)
    }

    /// Outro fluxo já com imagem da mesma câmera — exibido enquanto o novo
    /// (outra resolução/qualidade) conecta, para não piscar a tela preta.
    pub fn fallback_view(&mut self, ctx: &egui::Context, c: ChannelRef, except: &str) -> Option<TileView> {
        let key = self
            .streams
            .iter()
            .filter(|(k, s)| s.cam == c && k.as_str() != except)
            .filter(|(_, s)| s.handle.shared.inner.lock().map(|i| i.seq > 0 && i.status == Status::Live).unwrap_or(false))
            .map(|(k, _)| k.clone())
            .next()?;
        if let Some(s) = self.streams.get_mut(&key) {
            s.last_used = Instant::now();
        }
        self.view(ctx, &key)
    }

    pub fn cam_stream_key(&self, c: ChannelRef) -> Option<&String> {
        let mut best: Option<&String> = None;
        for (k, s) in &self.streams {
            if s.cam == c
                && (best.is_none() || s.main) {
                    best = Some(k);
                }
        }
        best
    }

    pub fn cam_status(&self, c: ChannelRef) -> Option<Status> {
        let k = self.cam_stream_key(c)?;
        let s = self.streams.get(k)?;
        let st = s.handle.shared.inner.lock().ok()?.status.clone();
        Some(st)
    }

    /// Mantém vivos os fluxos do mosaico mesmo em outras abas (detecção de
    /// movimento continua e a volta para "Ao vivo" é instantânea).
    fn keep_grid_alive(&mut self, ctx: &egui::Context) {
        for i in self.visible_tiles() {
            if let Some(c) = self.tile_cam(i) {
                let main = self.tile_main(i);
                let cap = self.tile_cap[i.min(15)];
                self.touch_stream(ctx, c, main, cap);
            }
        }
    }

    fn gc_streams(&mut self) {
        let before = self.streams.len();
        self.streams.retain(|_, s| s.last_used.elapsed() < Duration::from_millis(1500));
        let _ = before;
    }

    fn watch_streams(&mut self) {
        let settings: Vec<(String, f32, crate::motion::Mask)> =
            self.streams.iter().map(|(k, s)| (k.clone(), self.sens_for(s.cam), self.cfg.chan(s.cam).ignore)).collect();
        for (key, sens, ignore) in settings {
            if let Some(s) = self.streams.get(&key) {
                s.handle.shared.sens.store(sens.to_bits(), Ordering::Relaxed);
                if let Ok(mut m) = s.handle.shared.ignore.lock() {
                    *m = ignore;
                }
            }
        }
        let mut evs: Vec<(EvKind, ChannelRef, String)> = Vec::new();
        let mut motions: Vec<ChannelRef> = Vec::new();
        for s in self.streams.values_mut() {
            let Ok(inner) = s.handle.shared.inner.lock() else { continue };
            let st = inner.status.clone();
            if st != s.last_status {
                match (&s.last_status, &st) {
                    (Status::Connecting, Status::Live) => evs.push((EvKind::Connection, s.cam, tr("Conectada").into())),
                    (Status::Error(_), Status::Live) => evs.push((EvKind::Connection, s.cam, tr("Reconectada").into())),
                    (Status::Live, Status::Error(e)) => evs.push((EvKind::Connection, s.cam, crate::i18n::trf("Conexão perdida: {}", &[&e]))),
                    (Status::Connecting, Status::Error(e)) => {
                        evs.push((EvKind::Connection, s.cam, crate::i18n::trf("Falha ao conectar: {}", &[&e])))
                    }
                    _ => {}
                }
                let keep_error = matches!(s.last_status, Status::Error(_)) && st == Status::Connecting;
                if !keep_error {
                    s.last_status = st;
                }
            }
            if let Some(t) = inner.motion_at {
                if s.motion_seen != Some(t) {
                    s.motion_seen = Some(t);
                    motions.push(s.cam);
                }
            }
        }
        // evita repetir "Falha ao conectar" a cada nova tentativa
        for (k, c, t) in evs {
            if k == EvKind::Connection && t.starts_with("Falha") {
                let same = self.events.iter().take(30).any(|e| e.cam == Some(c) && e.text == t);
                if same {
                    continue;
                }
            }
            self.log(k, Some(c), t);
        }
        for c in motions {
            let fresh = self.motion_last.get(&c).map(|t| t.elapsed() > Duration::from_secs(20)).unwrap_or(true);
            if fresh {
                self.motion_last.insert(c, Instant::now());
                self.log(EvKind::Motion, Some(c), crate::i18n::tr("Movimento detectado"));
                self.send_notification(c, "Movimento detectado");
            }
            self.trigger_record(c);
        }
        self.watch_noise();
    }

    /// No máximo uma notificação por câmera por minuto.
    fn send_notification(&mut self, c: ChannelRef, what: &str) {
        let recent = self.notified.get(&c).map(|t| t.elapsed() < Duration::from_secs(60)).unwrap_or(false);
        if (self.cfg.notify || self.cfg.alerts.any()) && self.saving_allowed() && !recent {
            self.notified.insert(c, Instant::now());
            crate::motion::notify(self, c, tr(what));
        }
    }

    /// Movimento ou barulho: grava por alguns segundos, se configurado.
    fn trigger_record(&mut self, c: ChannelRef) {
        if !self.cfg.motion_record || (self.cfg.motion_in_schedule && !self.cfg.schedule.active(Local::now().naive_local())) {
            return;
        }
        if self.cfg.device(c.device).map(|d| d.kind == DeviceKind::Rtsp).unwrap_or(false) {
            let until = Instant::now() + Duration::from_secs(self.cfg.motion_record_secs.max(5) as u64);
            self.auto_rec.insert(c, until);
        }
    }

    /// Som alto nas câmeras abertas (precisa do som na mesma conexão).
    fn watch_noise(&mut self) {
        // lê sempre, para não sobrar um pico antigo ao ligar o aviso
        let peaks: Vec<(ChannelRef, f32)> = self.streams.values().map(|s| (s.cam, s.handle.shared.tap.take_peak())).collect();
        if !self.cfg.noise_alert {
            return;
        }
        let loud: HashSet<ChannelRef> = peaks.into_iter().filter(|(_, v)| *v >= self.cfg.noise_threshold).map(|(c, _)| c).collect();
        for c in loud {
            if self.noise_last.get(&c).map(|t| t.elapsed() > Duration::from_secs(20)).unwrap_or(true) {
                self.noise_last.insert(c, Instant::now());
                self.log(EvKind::Noise, Some(c), tr("Barulho alto detectado"));
                let name = self.cfg.channel_name(c);
                self.toast(format!("{name}: {}", tr("Barulho alto detectado")));
                self.send_notification(c, "Barulho alto detectado");
            }
            self.trigger_record(c);
        }
    }

    // ------------------------------------------------------------ gravação

    pub fn is_recording(&self, c: ChannelRef) -> bool {
        self.recorders.contains_key(&c) || self.prebufs.get(&c).map(|b| b.saving()).unwrap_or(false)
    }

    pub fn recording_count(&self) -> usize {
        self.recorders.len() + self.prebufs.values().filter(|b| b.saving()).count()
    }

    /// A agenda manda gravar este canal agora.
    fn scheduled_now(&self, c: ChannelRef) -> bool {
        self.cfg.chan(c).scheduled && self.cfg.schedule.active(Local::now().naive_local())
    }

    /// Mantém os buffers de pré-gravação e devolve as câmeras atendidas por eles.
    fn manage_prebufs(&mut self) -> HashSet<ChannelRef> {
        let now = Instant::now();
        let pre = self.cfg.prerecord_secs;
        let enabled = pre > 0
            && self.cfg.motion_record
            && (!self.cfg.motion_in_schedule || self.cfg.schedule.active(Local::now().naive_local()));
        // só câmeras abertas detectam movimento
        let armed: HashSet<ChannelRef> = if enabled {
            self.streams
                .values()
                .map(|s| s.cam)
                .filter(|c| !self.manual_rec.contains(c) && !self.scheduled_now(*c))
                .filter(|c| self.cfg.device(c.device).map(|d| d.kind == DeviceKind::Rtsp).unwrap_or(false))
                .collect()
        } else {
            HashSet::new()
        };
        let off: Vec<ChannelRef> = self.prebufs.keys().filter(|c| !armed.contains(c)).copied().collect();
        for c in off {
            if let Some(b) = self.prebufs.remove(&c) {
                std::thread::spawn(move || b.finish());
            }
        }
        for &c in &armed {
            if self.prebufs.get_mut(&c).map(|b| !b.rec.alive()).unwrap_or(false) {
                if let Some(b) = self.prebufs.remove(&c) {
                    std::thread::spawn(move || b.finish());
                }
                self.rec_retry.insert(c, now + Duration::from_secs(10));
            }
            if !self.prebufs.contains_key(&c) {
                if self.rec_retry.get(&c).map(|t| *t > now).unwrap_or(false) {
                    continue;
                }
                let Some(url) = self.cfg.device(c.device).map(|d| d.rtsp_url(c.ch, true)) else { continue };
                match crate::storage::PreBuffer::start(&self.cfg.ffmpeg, video::RTSP_RECORD_INPUT, &url, &self.cfg.cam_dir(c)) {
                    Ok(b) => {
                        self.prebufs.insert(c, b);
                    }
                    Err(e) => {
                        self.rec_retry.insert(c, now + Duration::from_secs(15));
                        self.log(EvKind::Record, Some(c), crate::i18n::trf("Não foi possível gravar: {}", &[&e]));
                        continue;
                    }
                }
            }
            let motion = self.auto_rec.contains_key(&c);
            let max = self.cfg.segment_minutes.max(1) * 60;
            let Some(b) = self.prebufs.get_mut(&c) else { continue };
            let was = b.saving();
            if let Some(files) = b.tick(Local::now().naive_local(), motion, pre, max) {
                b.join_in_background(files);
            }
            let is = b.saving();
            if !was && is {
                self.log(EvKind::Record, Some(c), tr("Gravação por movimento iniciada"));
            } else if was && !is {
                self.log(EvKind::Record, Some(c), tr("Gravação por movimento salva"));
            }
        }
        armed
    }

    /// Limite de disco e medição do espaço, em segundo plano.
    fn manage_storage(&mut self) {
        if self.storage_busy || !self.saving_allowed() || Instant::now() < self.storage_next {
            return;
        }
        self.storage_busy = true;
        self.storage_next = Instant::now() + Duration::from_secs(300);
        let (dir, days, gb) = (self.cfg.record_dir.clone(), self.cfg.max_days, self.cfg.max_gb);
        let tx = self.bg_tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Bg::Storage(crate::storage::maintain(&dir, days, gb)));
        });
    }

    pub fn toggle_record(&mut self, c: ChannelRef) {
        let Some(d) = self.cfg.device(c.device) else { return };
        if d.kind == DeviceKind::Demo {
            self.toast(tr("Gravação disponível só em câmeras reais"));
            return;
        }
        if self.scheduled_now(c) {
            self.toast(tr("Gravando pela agenda — desative no cadastro da câmera"));
            return;
        }
        if self.manual_rec.remove(&c) {
            self.auto_rec.remove(&c);
        } else {
            self.manual_rec.insert(c);
            self.rec_retry.remove(&c);
        }
        self.rec_check = Instant::now() - Duration::from_secs(5);
    }

    fn manage_recorders(&mut self) {
        if self.rec_check.elapsed() < Duration::from_millis(700) {
            return;
        }
        self.rec_check = Instant::now();
        let now = Instant::now();
        self.auto_rec.retain(|_, t| *t > now);
        let buffered = self.manage_prebufs();
        let mut wanted: HashSet<ChannelRef> = self.manual_rec.iter().copied().collect();
        wanted.extend(self.cfg.all_channels().into_iter().filter(|c| {
            self.scheduled_now(*c) && self.cfg.device(c.device).map(|d| d.kind == DeviceKind::Rtsp).unwrap_or(false)
        }));
        // com pré-gravação, o movimento é atendido pelo buffer
        wanted.extend(self.auto_rec.keys().filter(|c| !buffered.contains(c)).copied());
        let stop: Vec<ChannelRef> = self.recorders.keys().filter(|c| !wanted.contains(c)).copied().collect();
        for c in stop {
            if let Some(r) = self.recorders.remove(&c) {
                let secs = r.started.elapsed().as_secs();
                drop(r);
                self.log(EvKind::Record, Some(c), crate::i18n::trf("Gravação encerrada ({} min {} s)", &[&(secs / 60), &(secs % 60)]));
            }
        }
        for c in wanted {
            let alive = self.recorders.get_mut(&c).map(|r| r.alive()).unwrap_or(false);
            if alive {
                continue;
            }
            if self.recorders.remove(&c).is_some() {
                self.log(EvKind::Record, Some(c), crate::i18n::tr("Gravação interrompida — tentando de novo"));
                self.rec_retry.insert(c, now + Duration::from_secs(5));
            }
            if self.rec_retry.get(&c).map(|t| *t > now).unwrap_or(false) {
                continue;
            }
            let Some(d) = self.cfg.device(c.device).cloned() else { continue };
            let url = d.rtsp_url(c.ch, true);
            let dir = self.cfg.cam_dir(c);
            match Recorder::start(&self.cfg.ffmpeg, &url, &dir, self.cfg.segment_minutes) {
                Ok(r) => {
                    self.recorders.insert(c, r);
                    let why = if self.manual_rec.contains(&c) {
                        tr("Gravação iniciada")
                    } else if self.scheduled_now(c) {
                        tr("Gravação agendada iniciada")
                    } else {
                        tr("Gravação por movimento iniciada")
                    };
                    self.log(EvKind::Record, Some(c), why);
                }
                Err(e) => {
                    self.rec_retry.insert(c, now + Duration::from_secs(15));
                    self.log(EvKind::Record, Some(c), crate::i18n::trf("Não foi possível gravar: {}", &[&e]));
                }
            }
        }
    }

    // ------------------------------------------------------------ fotos

    pub fn snapshot(&mut self, c: ChannelRef) {
        let Some(key) = self.cam_stream_key(c).cloned() else {
            self.toast(tr("Abra a câmera no mosaico para tirar uma foto"));
            return;
        };
        let Some(s) = self.streams.get(&key) else { return };
        let shared = s.handle.shared.clone();
        let name = self.cfg.channel_name(c);
        let ch = self.cfg.chan(c);
        self.save_frame(&shared, name, ch.rotate, ch.mirror);
    }

    /// Salva o quadro atual de `src` como PNG (convertido e girado em segundo plano).
    pub fn save_frame(&mut self, src: &video::Shared, name: String, rotate: u8, mirror: bool) {
        let (buf, w, h, full, bt709) = {
            let i = src.inner.lock().unwrap();
            (i.buf.clone(), i.w, i.h, i.full_range, i.bt709)
        };
        if i420_len_ok(&buf, w, h) {
            self.save_png(buf, w, h, (full, bt709, rotate, mirror), name);
        } else {
            self.toast(tr("Ainda sem imagem para salvar"));
        }
    }

    fn save_png(&mut self, i420: Vec<u8>, w: usize, h: usize, (full, bt709, rotate, mirror): (bool, bool, u8, bool), name: String) {
        let dir = self.cfg.snapshot_dir.clone();
        let tx = self.bg_tx.clone();
        let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
        let file = dir.join(format!("{}_{}.png", safe, Local::now().format("%Y%m%d_%H%M%S")));
        std::thread::spawn(move || {
            let r = (|| -> Result<PathBuf, String> {
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let rgb = video::i420_to_rgb(&i420, w, h, full, bt709);
                let mut img = image::RgbImage::from_raw(w as u32, h as u32, rgb).ok_or("imagem inválida")?;
                if mirror {
                    image::imageops::flip_horizontal_in_place(&mut img);
                }
                img = match rotate % 4 {
                    1 => image::imageops::rotate90(&img),
                    2 => image::imageops::rotate180(&img),
                    3 => image::imageops::rotate270(&img),
                    _ => img,
                };
                img.save(&file).map_err(|e| e.to_string())?;
                Ok(file)
            })();
            let _ = tx.send(Bg::Snapshot(r, name));
        });
    }

    // ------------------------------------------------------------ PTZ

    pub fn ptz(&mut self, c: ChannelRef, cmd: PtzCmd) {
        let Some(d) = self.cfg.device(c.device).cloned() else { return };
        if d.kind == DeviceKind::Demo {
            let v = match cmd {
                PtzCmd::Move { pan, tilt, zoom } => [pan, tilt, zoom],
                _ => [0.0; 3],
            };
            for s in self.streams.values() {
                if s.cam == c {
                    *s.handle.shared.ptz.lock().unwrap() = v;
                }
            }
            return;
        }
        let _ = self.ptz_tx.send(PtzJob { device: d, ch: c.ch, cmd });
    }

    // ------------------------------------------------------------ bandeja

    fn tray_tick(&mut self, ctx: &egui::Context) {
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let hidden = self.tray.as_ref().map(|t| t.is_hidden()).unwrap_or(false);
        // sem nada visível, os quadros não pedem redesenho (economiza GPU/CPU);
        // a lógica (movimento, gravação, eventos) segue em ritmo de 0,5 s
        let visible = !(minimized || hidden) || !self.cfg.popouts.is_empty();
        crate::video::REPAINT.store(visible, std::sync::atomic::Ordering::Relaxed);
        if !visible {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        let Some(tray) = &self.tray else { return };
        if self.start_in_tray && self.frame > 5 {
            self.start_in_tray = false;
            tray.hide();
        }
        let quitting = tray.quit.load(std::sync::atomic::Ordering::Relaxed);
        if ctx.input(|i| i.viewport().close_requested()) && self.cfg.tray && !quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            tray.hide();
            self.unlocked = false;
            self.admin_unlocked = false;
            self.lock_input.clear();
            if !self.tray_hint_shown {
                self.tray_hint_shown = true;
                self.log(EvKind::System, None, crate::i18n::tr("Janela fechada: o VMS Lite continua na bandeja (clique no ícone para abrir; Sair no menu dele)"));
            }
        }
    }

    // ------------------------------------------------------------ desempenho

    fn sample_perf(&mut self) {
        if self.perf.last.map(|t| t.elapsed() < Duration::from_secs(1)).unwrap_or(false) {
            return;
        }
        self.perf.last = Some(Instant::now());
        self.perf.app.sample(crate::perf::self_ticks());
        self.perf.app_mem = crate::perf::self_mem_mb().unwrap_or(0.0);
        let gpu = if self.show_perf {
            if self.perf.gpu.is_none() {
                self.perf.gpu = crate::gpustat::GpuMeter::new();
            }
            self.perf.gpu.as_mut().map(|m| m.sample()).unwrap_or_default()
        } else {
            self.perf.gpu = None;
            HashMap::new()
        };
        self.perf.app_gpu = gpu.get(&std::process::id()).copied().unwrap_or(0.0);
        for s in self.streams.values_mut() {
            let (t, m) = s.handle.shared.proc_usage();
            s.cpu.sample(t);
            s.mem_mb = m.unwrap_or(0.0);
            s.gpu = s.handle.shared.pid().and_then(|p| gpu.get(&p).copied()).unwrap_or(0.0);
        }
        let at = self.live_audio.as_ref().and_then(|a| a.handle.shared.cpu_ticks());
        self.perf.audio.sample(at);
        self.perf.rec.retain(|c, _| self.recorders.contains_key(c));
        for (c, r) in &self.recorders {
            self.perf.rec.entry(*c).or_default().sample(r.cpu_ticks());
        }
    }

    /// CPU total: app + todos os processos ffmpeg.
    pub fn total_cpu(&self) -> f32 {
        self.perf.app.pct
            + self.streams.values().map(|s| s.cpu.pct).sum::<f32>()
            + self.perf.audio.pct
            + self.perf.rec.values().map(|m| m.pct).sum::<f32>()
    }

    // ------------------------------------------------------------ som

    /// Câmera em destaque: a única do mosaico ou a ampliada.
    pub fn focus_cam(&self) -> Option<ChannelRef> {
        match self.maximized {
            Some(m) => self.tile_cam(m),
            None if self.tile_count() == 1 => self.tile_cam(0),
            None => None,
        }
    }

    /// Liga/desliga o som de uma câmera (só uma toca por vez).
    pub fn toggle_audio(&mut self, c: ChannelRef) {
        if self.audio_want == Some(c) {
            self.audio_want = None;
        } else {
            if self.cfg.device(c.device).map(|d| d.kind == DeviceKind::Demo).unwrap_or(false) {
                self.toast(tr("A câmera de demonstração não tem som"));
                return;
            }
            self.audio_want = Some(c);
        }
        self.audio_is_auto = false;
    }

    /// Estado do som ao vivo da câmera (None = som desligado nela).
    pub fn audio_status(&self, c: ChannelRef) -> Option<AudioStatus> {
        if self.audio_want != Some(c) {
            return None;
        }
        Some(match &self.live_audio {
            Some(a) if a.cam == c => a.handle.shared.status(),
            _ => AudioStatus::Connecting,
        })
    }

    pub fn audio_level(&self) -> f32 {
        self.live_audio.as_ref().map(|a| a.handle.shared.level()).unwrap_or(0.0)
    }

    fn manage_audio(&mut self, ctx: &egui::Context) {
        // liga sozinho ao ampliar uma câmera; desliga ao voltar ao mosaico
        let focus = if self.tab == Tab::Live { self.focus_cam() } else { self.last_focus };
        if focus != self.last_focus {
            self.last_focus = focus;
            if self.cfg.audio_auto {
                let is_real = |c: ChannelRef| self.cfg.device(c.device).map(|d| d.kind == DeviceKind::Rtsp).unwrap_or(false);
                match focus {
                    Some(c) if is_real(c) && (self.audio_want.is_none() || self.audio_is_auto) => {
                        self.audio_want = Some(c);
                        self.audio_is_auto = true;
                    }
                    _ if self.audio_is_auto => {
                        self.audio_want = None;
                        self.audio_is_auto = false;
                    }
                    _ => {}
                }
            }
        }
        // a câmera saiu da configuração
        if let Some(c) = self.audio_want {
            if self.cfg.device(c.device).map(|d| d.kind != DeviceKind::Rtsp || c.ch > d.channels.max(1)).unwrap_or(true) {
                self.audio_want = None;
            }
        }
        // na Reprodução o som ao vivo fica em pausa
        let want = if self.tab == Tab::Playback { None } else { self.audio_want };
        // 1º: o áudio que já vem na conexão do vídeo; senão uma conexão só
        // de áudio (fluxo secundário e, se não tiver som, o principal)
        let (mut tap, mut waiting) = (None, false);
        if let Some(c) = want {
            for s in self.streams.values().filter(|s| s.cam == c) {
                let t = &s.handle.shared.tap;
                if t.rate == 0 || t.failed.load(Ordering::Relaxed) {
                    continue;
                }
                if t.got.load(Ordering::Relaxed) {
                    // prefere o que já está tocando
                    let key = format!("tap:{:p}", Arc::as_ptr(t));
                    let current = self.live_audio.as_ref().map(|a| a.url == key).unwrap_or(false);
                    if current || tap.is_none() {
                        tap = Some((key, t.clone()));
                    }
                } else if s.last_status == Status::Connecting {
                    waiting = true;
                }
            }
        }
        let output = self.cfg.audio_device.clone();
        let volume = self.cfg.audio_volume;
        let ffmpeg = self.cfg.ffmpeg.clone();
        let start = |src: AudioSource, url: String, main: bool, cam: ChannelRef| {
            let handle = audio::start(ffmpeg.clone(), src, output.clone(), volume, ctx.clone());
            LiveAudio { cam, url, main, handle }
        };
        let rtsp = |url: String, main: bool, cam: ChannelRef| start(AudioSource::Rtsp { url: url.clone() }, url, main, cam);
        let urls = want.and_then(|c| self.cfg.device(c.device).map(|d| (c, d.rtsp_url(c.ch, false), d.rtsp_url(c.ch, true))));
        if let (Some((key, t)), Some(cam)) = (tap, want) {
            if !self.live_audio.as_ref().map(|a| a.cam == cam && a.url == key).unwrap_or(false) {
                self.live_audio = None;
                self.live_audio = Some(start(AudioSource::Tap(t), key, true, cam));
            }
        } else if let Some((cam, sub, main)) = urls.filter(|_| !waiting) {
            match &self.live_audio {
                Some(a) if a.cam == cam && (a.url == sub || a.url == main) => {
                    if !a.main && a.handle.shared.status() == AudioStatus::NoAudio {
                        self.live_audio = Some(rtsp(main, true, cam));
                    }
                }
                _ => self.live_audio = Some(rtsp(sub, false, cam)),
            }
        } else {
            self.live_audio = None;
        }
        let vol = self.cfg.audio_volume;
        if let Some(a) = &self.live_audio {
            a.handle.shared.set_volume(vol);
            if a.handle.shared.status() == AudioStatus::Playing {
                ctx.request_repaint_after(Duration::from_millis(120)); // medidor de nível
            }
        }
        if self.player.handle.is_none() {
            self.player.audio = None;
        }
        if let Some(a) = &self.player.audio {
            a.shared.set_volume(vol);
        }
    }

    // ------------------------------------------------------------ reprodução

    pub fn scan_recordings(&mut self) {
        self.player.scanned = Some(Instant::now());
        self.player.files.clear();
        let Some(c) = self.player.cam else { return };
        let dir = self.cfg.cam_dir(c);
        let date = self.player.date;
        let mut files: Vec<(PathBuf, NaiveDateTime)> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else { continue };
                if let Ok(t) = NaiveDateTime::parse_from_str(stem, "%Y%m%d_%H%M%S") {
                    if t.date() == date {
                        files.push((p, t));
                    }
                }
            }
        }
        files.sort_by_key(|f| f.1);
        let now = Local::now().naive_local();
        let seg = self.cfg.segment_minutes.max(1) as f64 * 60.0;
        for i in 0..files.len() {
            let (p, t) = files[i].clone();
            let next = files.get(i + 1).map(|f| f.1);
            let (dur, est) = match self.durations.get(&p) {
                Some(d) => (*d, false),
                None => {
                    if !self.probing.contains(&p) {
                        self.probing.insert(p.clone());
                        let tx = self.bg_tx.clone();
                        let ff = self.cfg.ffmpeg.clone();
                        let pp = p.clone();
                        std::thread::spawn(move || {
                            let d = video::probe_duration(&ff, &pp);
                            let _ = tx.send(Bg::Duration(pp, d));
                        });
                    }
                    let limit = next.unwrap_or(now);
                    (((limit - t).num_milliseconds() as f64 / 1000.0).clamp(1.0, seg), true)
                }
            };
            self.player.files.push(RecFile { path: p, start: t, dur, estimated: est });
        }
    }

    pub fn play_file(&mut self, ctx: &egui::Context, idx: usize, offset: f64) {
        let Some(f) = self.player.files.get(idx) else { return };
        let path = f.path.clone();
        let spec = Spec {
            source: Source::File { path: path.clone(), offset, speed: self.player.speed },
            w: 0,
            h: 0,
            max_h: self.cfg.max_height,
            fps_limit: 0,
            ffmpeg: self.cfg.ffmpeg.clone(),
            sens: 0.0,
            audio_rate: 0,
        };
        self.player.audio = None;
        let h = video::start(spec, ctx.clone());
        self.player.last_src = Some(h.shared.clone());
        self.player.handle = Some(h);
        if self.cfg.audio_playback && self.player.speed <= 2.0 {
            let src = AudioSource::File { path, offset, speed: self.player.speed };
            self.player.audio = Some(audio::start(self.cfg.ffmpeg.clone(), src, self.cfg.audio_device.clone(), self.cfg.audio_volume, ctx.clone()));
        }
        self.player.cur = Some(idx);
        self.player.base = offset;
        self.player.t0 = Instant::now();
        self.player.paused = false;
        self.player.tex_seq = 0;
    }

    /// Procura o arquivo que cobre o horário (segundos desde 00:00).
    pub fn seek_day(&mut self, ctx: &egui::Context, secs: f64) {
        let day0 = self.player.date.and_hms_opt(0, 0, 0).unwrap();
        let mut target: Option<(usize, f64)> = None;
        for (i, f) in self.player.files.iter().enumerate() {
            let s = (f.start - day0).num_seconds() as f64;
            if secs >= s && secs < s + f.dur {
                target = Some((i, secs - s));
                break;
            }
            if s > secs {
                target = Some((i, 0.0));
                break;
            }
        }
        match target {
            Some((i, off)) => self.play_file(ctx, i, off),
            None => self.toast(tr("Nenhuma gravação neste horário")),
        }
    }

    pub fn stop_player(&mut self) {
        self.player.handle = None;
        self.player.last_src = None;
        self.player.audio = None;
        self.player.cur = None;
        self.player.base = 0.0;
        self.player.paused = false;
        self.player.scrub = None;
        self.player.thumb = None;
    }

    /// Posição atual em segundos do dia.
    pub fn day_pos(&self) -> Option<f64> {
        let f = self.player.files.get(self.player.cur?)?;
        let day0 = self.player.date.and_hms_opt(0, 0, 0)?;
        Some((f.start - day0).num_milliseconds() as f64 / 1000.0 + self.player.pos())
    }

    fn day_files(&self) -> Vec<(PathBuf, f64, f64)> {
        let Some(day0) = self.player.date.and_hms_opt(0, 0, 0) else { return Vec::new() };
        self.player.files.iter().map(|f| (f.path.clone(), (f.start - day0).num_seconds() as f64, f.dur)).collect()
    }

    /// Pede a prévia do instante (uma de cada vez).
    pub fn want_thumb(&mut self, secs: f64) {
        let near = self.player.thumb.as_ref().map(|(t, _)| (t - secs).abs() < 1.0).unwrap_or(false);
        if self.player.thumb_busy || near {
            return;
        }
        let Some((path, start, _)) = self.day_files().into_iter().find(|(_, s, d)| secs >= *s && secs < s + d) else { return };
        self.player.thumb_busy = true;
        let (tx, ff) = (self.bg_tx.clone(), self.cfg.ffmpeg.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Bg::Thumb(secs, crate::export::thumbnail(&ff, &path, secs - start)));
        });
    }

    /// Salva o trecho marcado como `.mp4` na pasta `exportados`.
    pub fn export_marked(&mut self) {
        let (Some(a), Some(b), Some(c)) = (self.player.mark_in, self.player.mark_out, self.player.cam) else { return };
        let parts = crate::export::plan(&self.day_files(), a, b);
        let name: String =
            self.cfg.channel_name(c).chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
        let t = a as u32;
        let out = self.cfg.record_dir.join("exportados").join(format!(
            "{name}_{}_{:02}{:02}{:02}.mp4",
            self.player.date.format("%Y%m%d"),
            t / 3600,
            t / 60 % 60,
            t % 60
        ));
        self.player.exporting = true;
        let (tx, ff) = (self.bg_tx.clone(), self.cfg.ffmpeg.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Bg::Export(crate::export::run(&ff, &parts, &out)));
        });
    }

    fn tick_player(&mut self, ctx: &egui::Context) {
        let mut ended = false;
        if let Some(h) = &self.player.handle {
            let inner = h.shared.inner.lock().unwrap();
            if inner.seq != self.player.tex_seq && inner.seq > 0 && i420_len_ok(&inner.buf, inner.w, inner.h) {
                if !crate::gpu::available() {
                    let rgb = video::i420_to_rgb(&inner.buf, inner.w, inner.h, inner.full_range, inner.bt709);
                    let img = egui::ColorImage::from_rgb([inner.w, inner.h], &rgb);
                    match &mut self.player.tex {
                        Some(t) => t.set(img, TextureOptions::LINEAR),
                        None => self.player.tex = Some(ctx.load_texture("player", img, TextureOptions::LINEAR)),
                    }
                }
                self.player.tex_seq = inner.seq;
                self.player.res = [inner.w, inner.h];
            }
            if inner.status == Status::Ended {
                ended = true;
            }
            if let Status::Error(e) = &inner.status {
                let e = e.clone();
                drop(inner);
                self.toast(e);
                self.player.handle = None;
                return;
            }
        }
        if ended {
            let next = self.player.cur.map(|i| i + 1).filter(|i| *i < self.player.files.len());
            match next {
                Some(i) => self.play_file(ctx, i, 0.0),
                None => {
                    self.player.handle = None;
                    self.player.paused = true;
                }
            }
        }
        if self.player.handle.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    // ------------------------------------------------------------ tarefas de fundo

    fn drain_bg(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                Bg::Test(r) => {
                    self.testing = false;
                    self.form_test = Some(r);
                }
                Bg::Found(v) => {
                    self.discovering = false;
                    let n = v.len();
                    self.found = Some(v);
                    self.log(EvKind::System, None, crate::i18n::trf("Busca na rede: {} câmera(s) ONVIF encontrada(s)", &[&n]));
                }
                Bg::Snapshot(r, name) => match r {
                    Ok(p) => {
                        let f = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                        self.toast(crate::i18n::trf("Foto salva: {}", &[&f]));
                        let ev = Event { time: Local::now(), kind: EvKind::Snapshot, cam: None, source: name, text: crate::i18n::trf("Foto salva ({})", &[&f]) };
                        self.events.push_front(ev);
                        if self.tab != Tab::Events {
                            self.unseen_events += 1;
                        }
                    }
                    Err(e) => self.toast(crate::i18n::trf("Erro ao salvar foto: {}", &[&e])),
                },
                Bg::Duration(p, d) => {
                    self.probing.remove(&p);
                    if let Some(d) = d {
                        self.durations.insert(p.clone(), d);
                        for f in &mut self.player.files {
                            if f.path == p {
                                f.dur = d;
                                f.estimated = false;
                            }
                        }
                    }
                }
                Bg::FfmpegCheck(r) => self.ffmpeg_info = Some(r),
                Bg::Alert(r, test) => match r {
                    Ok(()) if test => self.toast(tr("Aviso de teste enviado")),
                    Ok(()) => {}
                    Err(e) => {
                        let msg = crate::i18n::trf("Falha ao enviar aviso: {}", &[&e]);
                        self.log(EvKind::System, None, msg.clone());
                        if test {
                            self.toast(msg);
                        }
                    }
                },
                Bg::Streams(r) => {
                    self.testing = false;
                    self.form_test = Some(match r {
                        Ok(s) => {
                            let n = s.paths.len();
                            if let Some(f) = self.form.as_mut() {
                                f.rtsp_port = s.rtsp_port;
                                f.channels = f.channels.max(n.min(64) as u8);
                                f.paths = s.paths;
                            }
                            Ok(crate::i18n::trf("endereço de {} canal(is) preenchido", &[&n]))
                        }
                        Err(e) => Err(e),
                    });
                }
                Bg::Thumb(secs, img) => {
                    self.player.thumb_busy = false;
                    if let Some(img) = img {
                        self.player.thumb = Some((secs, ctx.load_texture("thumb", img, TextureOptions::LINEAR)));
                    }
                }
                Bg::Export(r) => {
                    self.player.exporting = false;
                    match r {
                        Ok(path) => {
                            let msg = crate::i18n::trf("Trecho exportado: {}", &[&path.display()]);
                            self.log(EvKind::Record, None, msg.clone());
                            self.toast(msg);
                        }
                        Err(e) => self.toast(crate::i18n::trf("Erro ao exportar: {}", &[&e])),
                    }
                }
                Bg::Storage(r) => {
                    self.storage_busy = false;
                    self.disk_usage = r.usage;
                    if r.removed > 0 {
                        let msg = crate::i18n::trf(
                            "Limite de disco: {} gravação(ões) antiga(s) apagada(s), {} liberados",
                            &[&r.removed, &crate::storage::human_size(r.freed)],
                        );
                        self.log(EvKind::Record, None, msg);
                    }
                }
            }
        }
        while let Ok(m) = self.ptz_rx.try_recv() {
            match m {
                PtzMsg::Text(m) => {
                    self.log(EvKind::Ptz, None, m.clone());
                    self.toast(m);
                }
                PtzMsg::Presets(device, ch, list) => {
                    self.presets.insert(ChannelRef { device, ch }, list);
                }
            }
        }
    }

    pub fn start_test(&mut self, d: &Device) {
        self.testing = true;
        self.form_test = None;
        let tx = self.bg_tx.clone();
        let ff = self.cfg.ffmpeg.clone();
        let url = d.rtsp_url(1, false);
        std::thread::spawn(move || {
            let _ = tx.send(Bg::Test(video::test_rtsp(&ff, &url)));
        });
    }

    /// Preenche os endereços de vídeo perguntando à câmera.
    pub fn start_onvif_fill(&mut self, d: &Device) {
        self.testing = true;
        self.form_test = None;
        let (tx, d) = (self.bg_tx.clone(), d.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Bg::Streams(onvif::stream_uris(&d)));
        });
    }

    pub fn start_discovery(&mut self) {
        self.discovering = true;
        let tx = self.bg_tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Bg::Found(onvif::discover()));
        });
    }

    pub fn check_ffmpeg(&mut self) {
        let tx = self.bg_tx.clone();
        let ff = self.cfg.ffmpeg.clone();
        std::thread::spawn(move || {
            let mut cmd = std::process::Command::new(&ff);
            cmd.arg("-version").stdin(std::process::Stdio::null());
            video::hidden(&mut cmd);
            let r = match cmd.output() {
                Ok(o) => Ok(String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("ffmpeg").chars().take(60).collect()),
                Err(e) => Err(format!("não encontrado ({e})")),
            };
            let _ = tx.send(Bg::FfmpegCheck(r));
        });
    }

    pub fn open_folder(&self, p: &std::path::Path) {
        let _ = std::fs::create_dir_all(p);
        let _ = std::process::Command::new("explorer").arg(p).spawn();
    }

    pub fn remove_device(&mut self, id: u32) {
        let name = self.cfg.device(id).map(|d| d.name.clone()).unwrap_or_default();
        self.cfg.devices.retain(|d| d.id != id);
        for t in self.cfg.tiles.iter_mut() {
            if t.map(|c| c.device == id).unwrap_or(false) {
                *t = None;
            }
        }
        self.manual_rec.retain(|c| c.device != id);
        self.auto_rec.retain(|c, _| c.device != id);
        if self.player.cam.map(|c| c.device == id).unwrap_or(false) {
            self.player.cam = self.cfg.all_channels().first().copied();
            self.stop_player();
            self.player.scanned = None;
        }
        self.log(EvKind::System, None, crate::i18n::trf("Dispositivo removido: {}", &[&name]));
        self.mark_dirty();
    }

    pub fn open_device_in_grid(&mut self, id: u32) {
        let Some(d) = self.cfg.device(id) else { return };
        let n = d.channels.max(1) as usize;
        let layout = [1usize, 2, 4, 6, 8, 9, 16].into_iter().find(|l| layout_count(*l) >= n).unwrap_or(16);
        self.tour = false;
        self.zoom.clear();
        if n == 1 {
            let i = self.selected.min(self.tile_count() - 1);
            self.cfg.tiles[i] = Some(ChannelRef { device: id, ch: 1 });
        } else {
            for i in 0..16 {
                self.cfg.tiles[i] = if i < n { Some(ChannelRef { device: id, ch: i as u8 + 1 }) } else { None };
            }
            self.cfg.layout = layout;
        }
        self.maximized = None;
        self.tab = Tab::Live;
        self.mark_dirty();
    }

    /// Coloca a câmera na posição selecionada e avança para a próxima.
    pub fn place_cam(&mut self, c: ChannelRef) {
        self.tour = false;
        let n = self.tile_count();
        let i = self.selected.min(n - 1);
        self.cfg.tiles[i] = Some(c);
        self.selected = (i + 1) % n;
        self.mark_dirty();
    }
}

impl App {
    /// Atalhos, barra, página atual e janelas.
    fn interface(&mut self, ctx: &egui::Context) {
        // atalhos
        let (f11, esc, f1) = ctx.input(|i| (i.key_pressed(egui::Key::F11), i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::F1)));
        if f1 {
            self.show_help = !self.show_help;
        }
        if f11 {
            self.immersive = !self.immersive;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.immersive));
        }
        if esc {
            if self.immersive {
                self.immersive = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            } else if self.maximized.is_some() {
                self.maximized = None;
            }
        }

        crate::live::top_bar(self, ctx);
        match self.tab {
            Tab::Live => crate::live::page(self, ctx),
            Tab::Playback => crate::pages::playback(self, ctx),
            Tab::Devices | Tab::Settings if !self.cfg.lock_hash.is_empty() && !self.admin_unlocked => {
                crate::lock::screen(self, ctx, true)
            }
            Tab::Devices => crate::pages::devices(self, ctx),
            Tab::Events => crate::pages::events(self, ctx),
            Tab::Settings => crate::pages::settings(self, ctx),
        }
        crate::panels::popout_windows(self, ctx);
        crate::panels::perf_window(self, ctx);
        crate::panels::help_window(self, ctx);
        crate::motion::zone_editor(self, ctx);
        crate::live::toast_overlay(self, ctx);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame += 1;
        if self.applied_theme != (self.cfg.dark, self.cfg.accent) {
            self.applied_theme = (self.cfg.dark, self.cfg.accent);
            self.pal = Pal::new(self.cfg.dark, self.cfg.accent);
            self.pal.apply(ctx);
        }
        self.drain_bg(ctx);

        // ronda automática
        if self.tour && self.tab == Tab::Live {
            let secs = self.cfg.tour_seconds.max(3) as u64;
            if self.tour_last.elapsed() >= Duration::from_secs(secs) {
                self.tour_last = Instant::now();
                let all = self.cfg.all_channels().len().max(1);
                self.tour_offset = (self.tour_offset + self.tile_count()) % all;
            }
            ctx.request_repaint_after(Duration::from_secs(secs) - self.tour_last.elapsed().min(Duration::from_secs(secs)));
        }

        crate::i18n::set(&self.cfg.lang);
        crate::diag::set(self.cfg.diag_log && self.saving_allowed());
        self.tray_tick(ctx);
        if self.out_rate.0 != self.cfg.audio_device {
            self.out_rate = (self.cfg.audio_device.clone(), audio::output_rate(&self.cfg.audio_device));
            self.live_audio = None;
        }
        if !matches!(self.tab, Tab::Devices | Tab::Settings) {
            self.admin_unlocked = false;
        }
        if !self.cfg.lock_hash.is_empty() && self.cfg.lock_open && !self.unlocked {
            // gravação, movimento e eventos seguem rodando atrás da senha
            self.audio_want = None;
            crate::lock::screen(self, ctx, false);
        } else {
            self.interface(ctx);
        }

        self.keep_grid_alive(ctx);
        if self.tab == Tab::Playback {
            self.tick_player(ctx);
        } else if self.player.handle.is_some() {
            self.player.base = self.player.pos();
            self.player.handle = None;
            self.player.paused = true;
        }
        self.gc_streams();
        self.watch_streams();
        self.manage_recorders();
        self.manage_storage();
        self.manage_audio(ctx);
        self.sample_perf();

        if !self.recorders.is_empty() || !self.auto_rec.is_empty() || !self.prebufs.is_empty() || self.cfg.noise_alert {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        ctx.request_repaint_after(Duration::from_secs(1)); // relógio

        if self.dirty && self.last_save.elapsed() > Duration::from_millis(800) {
            self.dirty = false;
            self.last_save = Instant::now();
            if self.saving_allowed() {
                self.cfg.save();
            }
        }

        // --screenshot: ~120 quadros, salva a janela e fecha
        if let Some(path) = self.shot.clone() {
            ctx.request_repaint();
            let wait = std::env::var("VMS_SHOT_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(120u64);
            if self.frame >= wait && !self.shot_sent {
                self.shot_sent = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            let img = ctx.input(|i| {
                i.raw.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(img) = img {
                let [w, h] = img.size;
                let mut bytes = Vec::with_capacity(w * h * 4);
                for p in &img.pixels {
                    bytes.extend_from_slice(&[p.r(), p.g(), p.b(), 255]);
                }
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Some(im) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                    let _ = im.save(&path);
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if self.frame > 600.max(std::env::var("VMS_SHOT_FRAMES").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) + 300) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if self.saving_allowed() {
            self.cfg.save();
        }
        for r in self.recorders.values_mut() {
            r.quit_signal();
        }
        for r in self.recorders.values_mut() {
            r.wait_or_kill(3000);
        }
        self.recorders.clear();
        for (_, b) in self.prebufs.drain() {
            b.finish();
        }
        self.streams.clear();
        self.live_audio = None;
        self.player.audio = None;
        self.player.handle = None;
        // dá tempo ao ffmpeg de fechar os arquivos de gravação
        std::thread::sleep(Duration::from_millis(300));
    }
}
