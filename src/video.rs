//! Fluxos de vídeo: decodificação via ffmpeg (RTSP e arquivos), câmeras de
//! demonstração, detecção de movimento e gravação.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    Connecting,
    Live,
    Error(String),
    Ended,
}

/// Um quadro em YUV 4:2:0 planar (I420): plano Y (w×h), depois U e V
/// (⌈w/2⌉×⌈h/2⌉ cada). A conversão para RGB é feita na GPU (`gpu.rs`).
pub struct Inner {
    pub buf: Vec<u8>,
    pub w: usize,
    pub h: usize,
    /// Faixa de cor completa (0–255, "pc"/JPEG) em vez da limitada (16–235).
    pub full_range: bool,
    /// Matriz de cor BT.709 (HD) em vez de BT.601 (SD).
    pub bt709: bool,
    pub seq: u64,
    pub status: Status,
    pub fps: f32,
    pub motion_at: Option<Instant>,
    pub motion_level: f32,
}

pub struct Shared {
    pub inner: Mutex<Inner>,
    pub stop: AtomicBool,
    pub child: Mutex<Option<Child>>,
    /// Sensibilidade de movimento (f32 em bits), 0 = desligado.
    pub sens: AtomicU32,
    /// Zonas que não contam como movimento.
    pub ignore: Mutex<crate::motion::Mask>,
    /// Velocidade PTZ simulada (somente demonstração): pan, tilt, zoom.
    pub ptz: Mutex<[f32; 3]>,
    /// Som que vem pela mesma conexão do vídeo.
    pub tap: Arc<AudioTap>,
}

/// Áudio PCM (`f32` estéreo) entregue pelo mesmo ffmpeg do vídeo, por um
/// socket local. É sempre lido (mede o nível); só vai para a placa de som
/// quando alguém está ouvindo.
#[derive(Default, Debug)]
pub struct AudioTap {
    /// Taxa de amostragem pedida (0 = desligado).
    pub rate: u32,
    /// A câmera não tem trilha de áudio (ou não deu para usá-la aqui).
    pub failed: AtomicBool,
    /// Já chegou áudio.
    pub got: AtomicBool,
    /// Maior pico 0..=1 desde a última leitura (f32 em bits).
    level: AtomicU32,
    pub sink: Mutex<Option<mpsc::SyncSender<Vec<u8>>>>,
}

impl AudioTap {
    /// Lê e zera o pico, para um estalo curto não passar entre duas leituras.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.level.swap(0, Ordering::Relaxed))
    }

    fn feed(&self, data: &[u8]) {
        let peak = data.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]).abs()).fold(0.0f32, f32::max);
        self.level.fetch_max(peak.min(1.0).to_bits(), Ordering::Relaxed);
        self.got.store(true, Ordering::Relaxed);
        if let Ok(s) = self.sink.lock() {
            if let Some(tx) = s.as_ref() {
                // nunca bloqueia: o vídeo vem pelo mesmo processo
                let _ = tx.try_send(data.to_vec());
            }
        }
    }
}

/// Aceita a conexão do ffmpeg e lê o áudio até ele fechar.
fn read_tap(listener: std::net::TcpListener, tap: Arc<AudioTap>, done: Arc<AtomicBool>) {
    if listener.set_nonblocking(true).is_err() {
        return;
    }
    let mut sock = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(_) if done.load(Ordering::Relaxed) => return,
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    if sock.set_nonblocking(false).is_err() {
        return;
    }
    let mut buf = [0u8; 8192];
    let mut carry: Vec<u8> = Vec::new();
    while let Ok(n) = sock.read(&mut buf) {
        if n == 0 {
            break;
        }
        carry.extend_from_slice(&buf[..n]);
        let whole = carry.len() / 8 * 8;
        if whole > 0 {
            tap.feed(&carry[..whole]);
            carry.drain(..whole);
        }
    }
}

/// Segunda saída do ffmpeg: o áudio (se existir) para o socket local.
fn tap_output_args(cmd: &mut Command, rate: u32, port: u16) {
    cmd.args(["-map", "0:a:0?", "-vn", "-sn", "-dn", "-af", "asetpts=N/SR/TB", "-ac", "2", "-ar"])
        .arg(rate.to_string())
        .args(["-flush_packets", "1", "-f", "f32le"])
        .arg(format!("tcp://127.0.0.1:{port}"));
}

#[derive(Clone, Debug)]
pub enum Source {
    Rtsp { url: String, hwaccel: bool },
    File { path: PathBuf, offset: f64, speed: f32 },
    Demo { ch: u8 },
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub source: Source,
    /// Tamanho do quadro na demonstração. Nas fontes ffmpeg o tamanho real
    /// vem do próprio fluxo (resolução nativa, limitada por `max_h`).
    pub w: usize,
    pub h: usize,
    /// Altura máxima decodificada (0 = resolução nativa da câmera).
    pub max_h: u32,
    pub fps_limit: u32,
    pub ffmpeg: String,
    pub sens: f32,
    /// Taxa do áudio trazido junto com o vídeo (0 = só vídeo).
    pub audio_rate: u32,
}

impl Shared {
    pub fn pid(&self) -> Option<u32> {
        self.child.lock().ok().as_ref().and_then(|c| c.as_ref()).map(|c| c.id())
    }

    /// Tempo de CPU e memória do processo ffmpeg deste fluxo.
    pub fn proc_usage(&self) -> (Option<u64>, Option<f32>) {
        match self.child.lock().ok().as_ref().and_then(|c| c.as_ref()) {
            Some(c) => (crate::perf::child_ticks(c), crate::perf::child_mem_mb(c)),
            None => (None, None),
        }
    }
}

pub struct Handle {
    pub shared: Arc<Shared>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Ok(mut c) = self.shared.child.lock() {
            if let Some(ch) = c.as_mut() {
                let _ = ch.kill();
            }
        }
    }
}

/// Falso quando nenhuma janela mostra vídeo (app minimizado/na bandeja):
/// os quadros continuam sendo lidos (movimento!), mas sem redesenhar a tela.
pub static REPAINT: AtomicBool = AtomicBool::new(true);

fn repaint(ctx: &egui::Context) {
    if REPAINT.load(Ordering::Relaxed) {
        ctx.request_repaint();
    }
}

pub fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

pub fn start(spec: Spec, ctx: egui::Context) -> Handle {
    let shared = Arc::new(Shared {
        inner: Mutex::new(Inner {
            buf: Vec::new(),
            w: spec.w,
            h: spec.h,
            full_range: false,
            bt709: spec.h >= 720,
            seq: 0,
            status: Status::Connecting,
            fps: 0.0,
            motion_at: None,
            motion_level: 0.0,
        }),
        stop: AtomicBool::new(false),
        child: Mutex::new(None),
        sens: AtomicU32::new(spec.sens.to_bits()),
        ignore: Mutex::new(Default::default()),
        ptz: Mutex::new([0.0; 3]),
        tap: Arc::new(AudioTap { rate: spec.audio_rate, ..Default::default() }),
    });
    let sh = shared.clone();
    std::thread::Builder::new()
        .name("video".into())
        .spawn(move || match &spec.source {
            Source::Demo { ch } => demo_loop(&sh, &spec, *ch, &ctx),
            _ => ffmpeg_loop(&sh, &spec, &ctx),
        })
        .ok();
    Handle { shared }
}

fn vf(spec: &Spec) -> Option<String> {
    let mut f: Vec<String> = Vec::new();
    if spec.fps_limit > 0 {
        f.push(format!("fps={}", spec.fps_limit));
    }
    if spec.max_h > 0 {
        // reduz só se a câmera for maior que o limite; mantém a proporção
        f.push(format!("scale=-2:'min(ih,{})':flags=bilinear", spec.max_h));
    }
    (!f.is_empty()).then(|| f.join(","))
}

/// Remove usuário/senha de mensagens (URLs RTSP e parâmetros `password=`).
pub fn redact(s: &str) -> String {
    let mut out = s.to_string();
    // rtsp://user:pass@host → rtsp://***@host
    while let Some(i) = out.find("://") {
        let rest = &out[i + 3..];
        let end = rest.find(|c: char| c == '/' || c.is_whitespace()).unwrap_or(rest.len());
        match rest[..end].rfind('@') {
            Some(at) if &rest[..at] != "***" => {
                out = format!("{}://***{}", &out[..i], &rest[at..]);
            }
            _ => break,
        }
    }
    for key in ["password=", "pass=", "pwd="] {
        let mut from = 0;
        // to_ascii_lowercase preserva os índices em bytes
        while let Some(j) = out.to_ascii_lowercase()[from..].find(key) {
            let a = from + j + key.len();
            let b = out[a..].find(|c: char| c == '&' || c.is_whitespace()).map(|k| a + k).unwrap_or(out.len());
            out.replace_range(a..b, "***");
            from = a + 3;
        }
    }
    out
}

/// Formato de saída anunciado pelo ffmpeg.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutFmt {
    pub w: usize,
    pub h: usize,
    pub full_range: bool,
    pub bt709: bool,
}

/// Lê "yuv420p(pc, bt709, progressive), 2560x1440" de uma linha de fluxo do ffmpeg.
fn parse_fmt(line: &str) -> Option<OutFmt> {
    let (w, h) = parse_dims(line)?;
    let v = &line[line.find("Video:")? + 6..];
    // junta o conteúdo de todos os parênteses: "(I420 / …)", "(pc, bt709, …)"
    let mut props = String::new();
    let mut rest = v;
    while let Some(a) = rest.find('(') {
        let Some(b) = rest[a..].find(')') else { break };
        props.push_str(&rest[a + 1..a + b]);
        props.push(',');
        rest = &rest[a + b + 1..];
    }
    let full_range = props.split(',').any(|p| p.trim() == "pc") || v.contains("yuvj");
    let bt709 = if props.contains("bt709") {
        true
    } else if props.contains("bt470bg") || props.contains("smpte170m") || props.contains("bt601") {
        false
    } else {
        // sem marcação: mesma convenção do ffmpeg/swscale (BT.601), assim as
        // cores ficam iguais às da conversão feita pelo próprio ffmpeg
        false
    };
    Some(OutFmt { w, h, full_range, bt709 })
}

/// Extrai "LxA" de uma linha de fluxo do ffmpeg ("Stream #0:0: Video: ..., 2560x1440 ...").
fn parse_dims(line: &str) -> Option<(usize, usize)> {
    let v = &line[line.find("Video:")? + 6..];
    for part in v.split(',') {
        let tok = part.split_whitespace().next().unwrap_or("");
        if let Some((a, b)) = tok.split_once('x') {
            if let (Ok(w), Ok(h)) = (a.parse::<usize>(), b.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<usize>()) {
                if w >= 16 && h >= 16 && w <= 16384 && h <= 16384 {
                    return Some((w, h));
                }
            }
        }
    }
    None
}

/// Tamanho em bytes de um quadro I420.
pub fn i420_len(w: usize, h: usize) -> usize {
    w * h + 2 * w.div_ceil(2) * h.div_ceil(2)
}

/// RGB → I420 (BT.709, faixa limitada). Usado só nas câmeras de demonstração.
fn rgb_to_i420(rgb: &[u8], w: usize, h: usize, out: &mut [u8]) {
    let (cw, chh) = (w.div_ceil(2), h.div_ceil(2));
    let (yp, rest) = out.split_at_mut(w * h);
    let (up, vp) = rest.split_at_mut(cw * chh);
    for (i, px) in rgb.chunks_exact(3).enumerate().take(w * h) {
        let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
        yp[i] = (16.0 + 0.1826 * r + 0.6142 * g + 0.0620 * b) as u8;
    }
    for cy in 0..chh {
        for cx in 0..cw {
            let (x, y) = ((cx * 2).min(w - 1), (cy * 2).min(h - 1));
            let p = (y * w + x) * 3;
            let (r, g, b) = (rgb[p] as f32, rgb[p + 1] as f32, rgb[p + 2] as f32);
            up[cy * cw + cx] = (128.0 - 0.1006 * r - 0.3386 * g + 0.4392 * b).clamp(0.0, 255.0) as u8;
            vp[cy * cw + cx] = (128.0 + 0.4392 * r - 0.3989 * g - 0.0403 * b).clamp(0.0, 255.0) as u8;
        }
    }
}

/// I420 → RGB24 na CPU (fotos). O vídeo na tela é convertido na GPU.
pub fn i420_to_rgb(buf: &[u8], w: usize, h: usize, full_range: bool, bt709: bool) -> Vec<u8> {
    let (cw, chh) = (w.div_ceil(2), h.div_ceil(2));
    if buf.len() < i420_len(w, h) {
        return Vec::new();
    }
    let (yp, rest) = buf.split_at(w * h);
    let (up, vp) = rest.split_at(cw * chh);
    let (kr, kb) = if bt709 { (0.2126f32, 0.0722f32) } else { (0.299, 0.114) };
    let kg = 1.0 - kr - kb;
    let mut out = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let c = (y / 2) * cw + x / 2;
            let (mut yy, mut u, mut v) = (yp[y * w + x] as f32, up[c] as f32 - 128.0, vp[c] as f32 - 128.0);
            if full_range {
                yy /= 255.0;
                u /= 255.0;
                v /= 255.0;
            } else {
                yy = (yy - 16.0) / 219.0;
                u /= 224.0;
                v /= 224.0;
            }
            let r = yy + 2.0 * (1.0 - kr) * v;
            let b = yy + 2.0 * (1.0 - kb) * u;
            let g = (yy - kr * r - kb * b) / kg;
            let p = (y * w + x) * 3;
            out[p] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
            out[p + 1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
            out[p + 2] = (b * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn sleep_unless_stopped(sh: &Shared, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end {
        if sh.stop.load(Ordering::SeqCst) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn ffmpeg_loop(sh: &Arc<Shared>, spec: &Spec, ctx: &egui::Context) {
    let mut backoff = 2u64;
    let mut tap_fails = 0;
    loop {
        if sh.stop.load(Ordering::SeqCst) {
            return;
        }
        set_status(sh, Status::Connecting, ctx);
        let mut cmd = Command::new(&spec.ffmpeg);
        // "level+info": cada linha vem marcada com o nível, assim separamos
        // erros de verdade das informações (de onde sai a resolução real)
        cmd.args(["-hide_banner", "-nostats", "-loglevel", "level+info", "-nostdin"]);
        let is_file = matches!(spec.source, Source::File { .. });
        match &spec.source {
            Source::Rtsp { url, hwaccel } => {
                cmd.args([
                    "-rtsp_transport", "tcp", "-timeout", "6000000", "-fflags", "nobuffer",
                    "-flags", "low_delay", "-analyzeduration", "1500000", "-probesize", "1000000",
                ]);
                if *hwaccel {
                    cmd.args(["-hwaccel", "auto"]);
                }
                cmd.arg("-i").arg(url);
            }
            Source::File { path, offset, speed } => {
                cmd.args(["-ss", &format!("{:.2}", offset.max(0.0))]);
                cmd.args(["-readrate", &format!("{:.2}", speed.max(0.1))]);
                cmd.arg("-i").arg(path);
            }
            Source::Demo { .. } => return,
        }
        cmd.args(["-an", "-sn", "-dn"]);
        if let Some(f) = vf(spec) {
            cmd.args(["-vf", &f]);
        }
        cmd.args(["-pix_fmt", "yuv420p", "-f", "rawvideo", "pipe:1"]);
        let done = Arc::new(AtomicBool::new(false));
        let mut tapped = false;
        if matches!(spec.source, Source::Rtsp { .. }) && spec.audio_rate > 0 && !sh.tap.failed.load(Ordering::Relaxed) {
            let bound = std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| Ok((l.local_addr()?.port(), l)));
            if let Ok((port, listener)) = bound {
                tap_output_args(&mut cmd, spec.audio_rate, port);
                let (tap, done) = (sh.tap.clone(), done.clone());
                std::thread::spawn(move || read_tap(listener, tap, done));
                tapped = true;
            }
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        hidden(&mut cmd);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let msg = if e.kind() == std::io::ErrorKind::NotFound {
                    crate::i18n::tr("ffmpeg não encontrado — ajuste em Configurações").to_string()
                } else {
                    crate::i18n::trf("Falha ao iniciar ffmpeg: {}", &[&e])
                };
                set_status(sh, Status::Error(msg), ctx);
                if is_file {
                    return;
                }
                sleep_unless_stopped(sh, Duration::from_secs(10));
                continue;
            }
        };
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        *sh.child.lock().unwrap() = Some(child);
        if sh.stop.load(Ordering::SeqCst) {
            if let Some(c) = sh.child.lock().unwrap().as_mut() {
                let _ = c.kill();
            }
            return;
        }
        let last_err = Arc::new(Mutex::new(String::new()));
        let (dims_tx, dims_rx) = mpsc::channel::<OutFmt>();
        // a mensagem não é a última do ffmpeg, por isso é anotada à parte
        let empty_output = Arc::new(AtomicBool::new(false));
        if let Some(se) = stderr {
            let le = last_err.clone();
            let empty = empty_output.clone();
            std::thread::spawn(move || {
                let mut in_output = false;
                let mut sent = false;
                for line in BufReader::new(se).lines().map_while(Result::ok) {
                    let l = line.trim();
                    if l.is_empty() {
                        continue;
                    }
                    if l.contains("does not contain any stream") {
                        empty.store(true, Ordering::Relaxed);
                    }
                    if l.contains("[error]") || l.contains("[fatal]") {
                        crate::diag::log(&format!("ffmpeg: {l}"));
                        let msg = l.rsplit("] ").next().unwrap_or(l).trim().to_string();
                        *le.lock().unwrap() = msg;
                        continue;
                    }
                    if l.contains("Output #0") {
                        in_output = true;
                    } else if in_output && !sent && l.contains("Video:") {
                        if let Some(d) = parse_fmt(l) {
                            let _ = dims_tx.send(d);
                            sent = true;
                        }
                    }
                }
            });
        }
        let mut got = 0u64;
        if let Some(out) = stdout {
            // espera o ffmpeg informar a resolução de saída
            let deadline = Instant::now() + Duration::from_secs(20);
            let dims = loop {
                if sh.stop.load(Ordering::Relaxed) {
                    break None;
                }
                match dims_rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(d) => break Some(d),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break None,
                    Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() > deadline => break None,
                    Err(_) => {}
                }
            };
            if let Some(f) = dims {
                if let Ok(mut i) = sh.inner.lock() {
                    i.full_range = f.full_range;
                    i.bt709 = f.bt709;
                }
                got = read_frames(sh, f.w, f.h, out, ctx);
            }
        }
        if let Some(mut c) = sh.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        done.store(true, Ordering::Relaxed);
        if sh.stop.load(Ordering::SeqCst) {
            return;
        }
        if tapped && got == 0 {
            // sem imagem com a saída de som: se o problema foi a falta de
            // áudio, repete já; senão, depois de duas falhas, desiste do som
            std::thread::sleep(Duration::from_millis(50));
            let no_audio = empty_output.load(Ordering::Relaxed);
            tap_fails += 1;
            if no_audio || tap_fails >= 2 {
                sh.tap.failed.store(true, Ordering::Relaxed);
            }
            if no_audio {
                continue;
            }
        } else if got > 0 {
            tap_fails = 0;
        }
        if is_file {
            set_status(sh, Status::Ended, ctx);
            return;
        }
        let e = last_err.lock().unwrap().clone();
        let msg = humanize(&e);
        set_status(sh, Status::Error(msg), ctx);
        if got > 50 {
            backoff = 2;
        }
        sleep_unless_stopped(sh, Duration::from_secs(backoff));
        backoff = (backoff * 2).min(30);
    }
}

pub fn humanize(e: &str) -> String {
    let e = &redact(e);
    let l = e.to_lowercase();
    if l.contains("401") || l.contains("unauthorized") {
        crate::i18n::tr("Usuário ou senha incorretos").into()
    } else if l.contains("timed out") || l.contains("timeout") {
        crate::i18n::tr("Sem resposta da câmera (tempo esgotado)").into()
    } else if l.contains("refused") {
        crate::i18n::tr("Conexão recusada — verifique IP e porta").into()
    } else if l.contains("404") || l.contains("not found") {
        crate::i18n::tr("Endereço de vídeo não encontrado").into()
    } else if e.is_empty() {
        crate::i18n::tr("Conexão perdida").into()
    } else {
        e.chars().take(90).collect()
    }
}

fn set_status(sh: &Shared, s: Status, ctx: &egui::Context) {
    let mut i = sh.inner.lock().unwrap();
    if i.status != s {
        i.status = s;
        drop(i);
        ctx.request_repaint();
    }
}

struct Motion {
    prev: Vec<u8>,
    cur: Vec<u8>,
}

const MW: usize = 32;
const MH: usize = 18;

impl Motion {
    fn new() -> Self {
        Self { prev: Vec::new(), cur: vec![0; MW * MH] }
    }
    /// Retorna a fração da imagem que mudou (0..1).
    /// `y` = plano de luminância (w×h).
    fn feed(&mut self, y: &[u8], w: usize, h: usize, sens: f32, ignore: &crate::motion::Mask) -> f32 {
        for my in 0..MH {
            for mx in 0..MW {
                let mut acc = 0u32;
                for (oy, ox) in [(1usize, 1usize), (1, 3), (3, 1), (3, 3)] {
                    let x = (mx * 4 + ox) * w / (MW * 4);
                    let yy = (my * 4 + oy) * h / (MH * 4);
                    if let Some(v) = y.get(yy * w + x) {
                        acc += *v as u32;
                    }
                }
                self.cur[my * MW + mx] = (acc / 4) as u8;
            }
        }
        let mut level = 0.0;
        if self.prev.len() == self.cur.len() {
            let thr = (10.0 + (1.0 - sens.clamp(0.0, 1.0)) * 40.0) as i32;
            // cada zona cobre 2×2 pontos da grade de medição
            let used = |i: usize| ignore[i / MW / 2] & (1 << (i % MW / 2)) == 0;
            let total = (0..MW * MH).filter(|i| used(*i)).count();
            let changed = self
                .cur
                .iter()
                .zip(&self.prev)
                .enumerate()
                .filter(|(i, (a, b))| used(*i) && (**a as i32 - **b as i32).abs() > thr)
                .count();
            level = changed as f32 / total.max(1) as f32;
        }
        std::mem::swap(&mut self.prev, &mut self.cur);
        if self.cur.len() != MW * MH {
            self.cur = vec![0; MW * MH];
        }
        level
    }
}

fn publish(sh: &Shared, buf: &mut Vec<u8>, motion: &mut Motion, fpsc: &mut (Instant, u32), seq: u64, w: usize, h: usize) {
    let sens = f32::from_bits(sh.sens.load(Ordering::Relaxed));
    let level = if sens > 0.0 && seq.is_multiple_of(2) {
        let ignore = sh.ignore.lock().map(|m| *m).unwrap_or_default();
        motion.feed(buf, w, h, sens, &ignore)
    } else {
        -1.0
    };
    let mut i = sh.inner.lock().unwrap();
    std::mem::swap(&mut i.buf, buf);
    i.w = w;
    i.h = h;
    i.seq = seq;
    i.status = Status::Live;
    if level >= 0.0 {
        i.motion_level = level;
        if level > 0.012 && seq > 6 {
            i.motion_at = Some(Instant::now());
        }
    }
    fpsc.1 += 1;
    let el = fpsc.0.elapsed().as_secs_f32();
    if el >= 1.0 {
        i.fps = fpsc.1 as f32 / el;
        *fpsc = (Instant::now(), 0);
    }
}

fn read_frames(sh: &Shared, w: usize, h: usize, out: impl Read, ctx: &egui::Context) -> u64 {
    let size = i420_len(w, h);
    let mut r = BufReader::with_capacity(size.min(1 << 20), out);
    let mut buf = vec![0u8; size];
    let mut motion = Motion::new();
    let mut fpsc = (Instant::now(), 0u32);
    let mut seq = 0u64;
    loop {
        if sh.stop.load(Ordering::Relaxed) {
            return seq;
        }
        if buf.len() != size {
            buf.resize(size, 0);
        }
        if r.read_exact(&mut buf).is_err() {
            return seq;
        }
        seq += 1;
        publish(sh, &mut buf, &mut motion, &mut fpsc, seq, w, h);
        repaint(ctx);
    }
}

// ---------------------------------------------------------------- demonstração

fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

struct Canvas<'a> {
    b: &'a mut [u8],
    w: i32,
    h: i32,
}

impl Canvas<'_> {
    fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 3]) {
        let (x0, x1) = (x0.max(0), x1.min(self.w));
        let (y0, y1) = (y0.max(0), y1.min(self.h));
        for y in y0..y1 {
            let row = (y * self.w) as usize * 3;
            for x in x0..x1 {
                let p = row + x as usize * 3;
                self.b[p..p + 3].copy_from_slice(&c);
            }
        }
    }
    fn circle(&mut self, cx: i32, cy: i32, r: i32, c: [u8; 3]) {
        for y in (cy - r).max(0)..(cy + r).min(self.h) {
            for x in (cx - r).max(0)..(cx + r).min(self.w) {
                if (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r {
                    let p = ((y * self.w + x) * 3) as usize;
                    self.b[p..p + 3].copy_from_slice(&c);
                }
            }
        }
    }
}

fn lerp3(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * t) as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * t) as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * t) as u8,
    ]
}

/// Desenha uma cena sintética de rua, diferente por canal.
#[allow(clippy::too_many_arguments)]
fn demo_frame(buf: &mut [u8], w: usize, h: usize, ch: u8, t: f32, pan: f32, tilt: f32, zoom: f32) {
    let (wi, hi) = (w as i32, h as i32);
    let night = ch.is_multiple_of(4);
    let (sky_top, sky_bot) = match ch % 4 {
        1 => ([70, 130, 200], [175, 205, 230]),
        2 => ([60, 70, 120], [240, 160, 110]),
        3 => ([110, 150, 185], [210, 220, 225]),
        _ => ([20, 22, 26], [70, 72, 76]),
    };
    let z = 1.0 + zoom.clamp(0.0, 2.0) * 0.5;
    let horizon = (hi as f32 * (0.46 + tilt * 0.15)) as i32;
    let ox = (pan * 120.0) as i32;
    let sx = |x: f32| ((x - 0.5) * wi as f32 * z + wi as f32 * 0.5) as i32 - ox;
    {
        let mut cv = Canvas { b: buf, w: wi, h: hi };
        for y in 0..hi {
            let c = if y < horizon {
                lerp3(sky_top, sky_bot, y as f32 / horizon.max(1) as f32)
            } else {
                let g = if night { [55, 57, 60] } else { [96, 110, 84] };
                lerp3(g, lerp3(g, [30, 30, 30], 0.5), (y - horizon) as f32 / (hi - horizon).max(1) as f32)
            };
            cv.rect(0, y, wi, y + 1, c);
        }
        // prédios no horizonte
        let mut x = -0.4f32;
        let mut k = ch as u32 * 31;
        while x < 1.4 {
            k = hash(k.wrapping_add(1));
            let bw = 0.06 + (k % 100) as f32 / 1000.0;
            let bh = (0.12 + ((k >> 8) % 100) as f32 / 400.0) * hi as f32 * z;
            let shade = 70 + (k >> 16) as u8 % 50;
            let col = if night { [shade / 3, shade / 3, shade / 3 + 6] } else { [shade, shade + 6, shade + 14] };
            let (x0, x1) = (sx(x), sx(x + bw));
            cv.rect(x0, horizon - bh as i32, x1, horizon, col);
            // janelas
            let mut wy = horizon - bh as i32 + 4;
            while wy < horizon - 6 {
                let mut wx = x0 + 3;
                while wx < x1 - 4 {
                    let lit = hash(k ^ (wx as u32).wrapping_mul(7) ^ (wy as u32).wrapping_mul(13)).is_multiple_of(3);
                    let wc = if night && lit { [235, 205, 120] } else if lit { [200, 220, 235] } else { lerp3(col, [0, 0, 0], 0.3) };
                    cv.rect(wx, wy, wx + 3, wy + 4, wc);
                    wx += 7;
                }
                wy += 8;
            }
            x += bw + 0.01;
        }
        // rua
        let road_top = horizon + (hi - horizon) / 3;
        let road_bot = horizon + (hi - horizon) * 3 / 4;
        cv.rect(0, road_top - 3, wi, road_top, [150, 150, 145]);
        cv.rect(0, road_top, wi, road_bot, if night { [38, 38, 40] } else { [72, 74, 78] });
        cv.rect(0, road_bot, wi, road_bot + 3, [150, 150, 145]);
        let mid = (road_top + road_bot) / 2;
        let dash_off = ((t * 0.0) as i32) % 40;
        let mut dx = -40 - ox % 40 + dash_off;
        while dx < wi {
            cv.rect(dx, mid - 1, dx + 20, mid + 1, [220, 210, 150]);
            dx += 40;
        }
        // árvores
        for i in 0..3 {
            let tx = sx(0.15 + i as f32 * 0.35 + (ch as f32 * 0.07));
            let sway = ((t * 1.3 + i as f32).sin() * 2.0) as i32;
            cv.rect(tx - 2, road_top - 26, tx + 2, road_top - 2, [90, 60, 40]);
            let leaf = if night { [30, 50, 35] } else { [50, 120, 60] };
            cv.circle(tx + sway, road_top - 32, (11.0 * z) as i32, leaf);
        }
        // carro
        let period = 7.0 + ch as f32;
        let p = ((t + ch as f32 * 2.3) % period) / period;
        let dir = ch.is_multiple_of(2);
        let cxp = if dir { 1.2 - p * 1.6 } else { -0.2 + p * 1.6 };
        let cx = sx(cxp);
        let cy = if dir { mid - 4 } else { road_bot - 6 };
        let car_w = (46.0 * z) as i32;
        let car_h = (14.0 * z) as i32;
        let colors = [[200, 40, 50], [40, 90, 200], [230, 230, 235], [30, 30, 32]];
        let cc = colors[(ch as usize) % 4];
        cv.rect(cx - car_w / 2, cy - car_h, cx + car_w / 2, cy, cc);
        cv.rect(cx - car_w / 4, cy - car_h - car_h * 2 / 3, cx + car_w / 4, cy - car_h, lerp3(cc, [0, 0, 0], 0.2));
        cv.rect(cx - car_w / 4 + 3, cy - car_h - car_h / 2, cx + car_w / 4 - 3, cy - car_h - 1, [140, 180, 210]);
        cv.circle(cx - car_w / 3, cy, (4.0 * z) as i32, [15, 15, 15]);
        cv.circle(cx + car_w / 3, cy, (4.0 * z) as i32, [15, 15, 15]);
        if night {
            let hx = if dir { cx - car_w / 2 - 2 } else { cx + car_w / 2 + 2 };
            cv.circle(hx, cy - car_h / 2, 3, [255, 240, 190]);
        }
        // pedestre
        let pp = (t * 0.08 + ch as f32 * 0.21) % 1.0;
        let px = sx(0.05 + pp * 0.9);
        let py = road_bot + (hi - road_bot) / 2;
        let step = ((t * 6.0).sin() * 3.0) as i32;
        cv.rect(px - 3, py - 16, px + 3, py - 4, [60, 80, 140]);
        cv.circle(px, py - 20, 4, [225, 190, 160]);
        cv.rect(px - 3 + step / 2, py - 4, px - 1 + step / 2, py + 4, [40, 40, 50]);
        cv.rect(px + 1 - step / 2, py - 4, px + 3 - step / 2, py + 4, [40, 40, 50]);
    }
    // ruído de sensor + modo noturno (IR)
    let n = (t * 60.0) as u32;
    for (i, px) in buf.chunks_exact_mut(3).enumerate() {
        let r = (hash(i as u32 ^ n.wrapping_mul(2654435761)) & 7) as i16 - 3;
        if night {
            let g = ((px[0] as u16 * 3 + px[1] as u16 * 6 + px[2] as u16) / 10) as i16 + r * 2;
            let g = (g as f32 * 1.6).clamp(0.0, 255.0) as u8;
            px[0] = g;
            px[1] = g;
            px[2] = g;
        } else {
            for c in px.iter_mut() {
                *c = (*c as i16 + r).clamp(0, 255) as u8;
            }
        }
    }
}

fn demo_loop(sh: &Arc<Shared>, spec: &Spec, ch: u8, ctx: &egui::Context) {
    let (w, h) = (spec.w, spec.h);
    let mut rgb = vec![0u8; w * h * 3];
    let mut buf = vec![0u8; i420_len(w, h)];
    let mut motion = Motion::new();
    let mut fpsc = (Instant::now(), 0u32);
    let t0 = Instant::now();
    let mut seq = 0u64;
    let (mut pan, mut tilt, mut zoom) = (0.0f32, 0.0f32, 0.0f32);
    // um pequeno atraso imita a conexão
    sleep_unless_stopped(sh, Duration::from_millis(250 + ch as u64 * 120));
    let fps = if spec.fps_limit > 0 { spec.fps_limit.min(25) } else { 25 };
    let dt = Duration::from_secs_f32(1.0 / fps as f32);
    let mut next = Instant::now();
    while !sh.stop.load(Ordering::Relaxed) {
        let v = *sh.ptz.lock().unwrap();
        let step = 1.0 / fps as f32;
        pan = (pan + v[0] * step * 0.8).clamp(-1.5, 1.5);
        tilt = (tilt - v[1] * step * 0.3).clamp(-0.3, 0.3);
        zoom = (zoom + v[2] * step * 0.8).clamp(0.0, 2.0);
        if buf.len() != i420_len(w, h) {
            buf.resize(i420_len(w, h), 0);
        }
        demo_frame(&mut rgb, w, h, ch, t0.elapsed().as_secs_f32(), pan, tilt, zoom);
        rgb_to_i420(&rgb, w, h, &mut buf);
        seq += 1;
        publish(sh, &mut buf, &mut motion, &mut fpsc, seq, w, h);
        repaint(ctx);
        next += dt;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
}

// ---------------------------------------------------------------- gravação

pub const RTSP_RECORD_INPUT: &[&str] = &["-rtsp_transport", "tcp", "-timeout", "6000000", "-i"];

pub struct Recorder {
    child: Option<Child>,
    pub started: Instant,
}

impl Recorder {
    pub fn start(ffmpeg: &str, url: &str, dir: &Path, seg_min: u32) -> std::io::Result<Self> {
        Self::start_with(ffmpeg, RTSP_RECORD_INPUT, url, dir, seg_min.max(1) * 60)
    }

    /// `input` = argumentos antes do endereço (terminando em `-i`).
    pub fn start_with(ffmpeg: &str, input: &[&str], url: &str, dir: &Path, seg_secs: u32) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let pattern = dir.join("%Y%m%d_%H%M%S.mkv");
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error"])
        .args(input)
        .arg(url)
        .args([
            "-map", "0:v", "-c:v", "copy", "-map", "0:a?", "-c:a", "aac", "-b:a", "64k", "-f", "segment",
            "-segment_time",
        ])
        .arg(seg_secs.max(1).to_string())
        .args(["-segment_format", "matroska", "-reset_timestamps", "1", "-strftime", "1"])
        .arg(pattern)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
        hidden(&mut cmd);
        let mut child = cmd.spawn()?;
        if let Some(se) = child.stderr.take() {
            let cam = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            // lê sempre: um pipe cheio travaria o ffmpeg
            std::thread::spawn(move || {
                for line in BufReader::new(se).split(b'\n').map_while(Result::ok) {
                    crate::diag::log(&format!("gravação {cam}: {}", String::from_utf8_lossy(&line).trim()));
                }
            });
        }
        Ok(Self { child: Some(child), started: Instant::now() })
    }

    pub fn quit_signal(&mut self) {
        if let Some(c) = self.child.as_mut() {
            if let Some(si) = c.stdin.as_mut() {
                let _ = si.write_all(b"q\n");
                let _ = si.flush();
            }
        }
    }

    /// Espera o ffmpeg fechar o arquivo; força o fim depois de `ms`.
    pub fn wait_or_kill(&mut self, ms: u64) {
        if let Some(mut c) = self.child.take() {
            let end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < end {
                if let Ok(Some(_)) = c.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    pub fn cpu_ticks(&self) -> Option<u64> {
        self.child.as_ref().and_then(crate::perf::child_ticks)
    }

    pub fn alive(&mut self) -> bool {
        match self.child.as_mut() {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => false,
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            std::thread::spawn(move || {
                if let Some(mut si) = c.stdin.take() {
                    let _ = si.write_all(b"q\n");
                    let _ = si.flush();
                }
                for _ in 0..40 {
                    if let Ok(Some(_)) = c.try_wait() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                let _ = c.kill();
                let _ = c.wait();
            });
        }
    }
}

/// Duração (segundos) de um arquivo via ffprobe.
pub fn probe_duration(ffmpeg: &str, path: &Path) -> Option<f64> {
    let probe = ffprobe_path(ffmpeg);
    let mut cmd = Command::new(probe);
    cmd.args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    hidden(&mut cmd);
    let out = cmd.output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().ok()
}

pub fn ffprobe_path(ffmpeg: &str) -> String {
    if ffmpeg.eq_ignore_ascii_case("ffmpeg") {
        "ffprobe".into()
    } else {
        let p = Path::new(ffmpeg);
        let name = if p.extension().is_some() { "ffprobe.exe" } else { "ffprobe" };
        p.with_file_name(name).to_string_lossy().into_owned()
    }
}

/// Testa um endereço RTSP. Retorna descrição do vídeo (codec, resolução).
pub fn test_rtsp(ffmpeg: &str, url: &str) -> Result<String, String> {
    let mut cmd = Command::new(ffprobe_path(ffmpeg));
    cmd.args([
        "-v", "error", "-rtsp_transport", "tcp", "-timeout", "5000000", "-select_streams", "v:0",
        "-show_entries", "stream=codec_name,width,height", "-of", "csv=p=0",
    ])
    .arg(url)
    .stdin(Stdio::null());
    hidden(&mut cmd);
    match cmd.output() {
        Ok(o) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let parts: Vec<&str> = s.split(',').collect();
            if parts.len() >= 3 {
                Ok(format!("{} {}×{}", parts[0].to_uppercase(), parts[1], parts[2]))
            } else {
                Ok(s)
            }
        }
        Ok(o) => Err(humanize(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or(""))),
        Err(e) => Err(format!("ffprobe indisponível: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redige_credenciais() {
        let s = "Error opening input rtsp://admin:segredo@192.168.1.10:554/onvif1: 401";
        let r = redact(s);
        assert!(!r.contains("segredo") && !r.contains("admin"), "{r}");
        assert!(r.contains("192.168.1.10"), "{r}");
        let s = "rtsp://192.168.1.10:554/user=admin&password=abc123&channel=1&stream=0.sdp";
        let r = redact(s);
        assert!(!r.contains("abc123"), "{r}");
        assert!(r.contains("&channel=1"), "{r}");
        assert_eq!(redact("Connection refused"), "Connection refused");
    }

    #[test]
    fn le_resolucao_da_saida() {
        let l = "[info]   Stream #0:0: Video: rawvideo (RGB[24] / 0x18424752), rgb24(pc, gbr/unknown/unknown, progressive), 2560x1440 [SAR 1:1 DAR 16:9], q=2-31, 25 fps";
        assert_eq!(parse_dims(l), Some((2560, 1440)));
        let l = "[info]   Stream #0:0: Video: rawvideo (I420 / 0x30323449), yuv420p(pc, bt709, progressive), 1920x1080, q=2-31";
        assert_eq!(parse_fmt(l), Some(OutFmt { w: 1920, h: 1080, full_range: true, bt709: true }));
        let l = "[info]   Stream #0:0: Video: rawvideo (I420 / 0x30323449), yuv420p(tv, progressive), 704x576, q=2-31";
        assert_eq!(parse_fmt(l), Some(OutFmt { w: 704, h: 576, full_range: false, bt709: false }));
        assert_eq!(parse_dims("[info] Output #0, rawvideo, to 'pipe:1':"), None);
    }

    #[test]
    fn conversao_de_cor_ida_e_volta() {
        // dois blocos 2×2: vermelho à esquerda, cinza à direita
        let (w, h) = (4, 2);
        let (red, gray) = ([200u8, 30, 40], [128u8, 128, 128]);
        let rgb: Vec<u8> = [red, red, gray, gray, red, red, gray, gray].concat();
        let mut buf = vec![0u8; i420_len(w, h)];
        rgb_to_i420(&rgb, w, h, &mut buf);
        let back = i420_to_rgb(&buf, w, h, false, true);
        for (x, y, want) in [(3usize, 1usize, gray), (0, 0, red)] {
            let p = (y * w + x) * 3;
            for k in 0..3 {
                assert!((back[p + k] as i32 - want[k] as i32).abs() <= 3, "{:?} ≠ {want:?}", &back[p..p + 3]);
            }
        }
        assert_eq!(i420_len(5, 3), 15 + 2 * 3 * 2);
    }

    /// Vídeo e som por um só processo (usa o ffmpeg: `cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn video_e_som_no_mesmo_processo() {
        for with_audio in [true, false] {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let mut cmd = Command::new("ffmpeg");
            cmd.args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=64x48:rate=10:duration=1"]);
            if with_audio {
                cmd.args(["-f", "lavfi", "-i", "sine=duration=1"]);
            }
            cmd.args(["-map", "0:v", "-pix_fmt", "yuv420p", "-f", "rawvideo", "pipe:1"]);
            // no teste o áudio é a segunda entrada
            let mut tail = Command::new("x");
            tap_output_args(&mut tail, 48000, port);
            cmd.args(tail.get_args().map(|a| if a == "0:a:0?" { "1:a:0?".into() } else { a.to_os_string() }).filter(|_| true));
            let tap = Arc::new(AudioTap { rate: 48000, ..Default::default() });
            let done = Arc::new(AtomicBool::new(false));
            let t = {
                let (tap, done) = (tap.clone(), done.clone());
                std::thread::spawn(move || read_tap(listener, tap, done))
            };
            if !with_audio {
                // sem a segunda entrada, mapeia a trilha de áudio inexistente
                let args: Vec<_> = cmd.get_args().map(|a| if a == "1:a:0?" { "0:a:0?".into() } else { a.to_os_string() }).collect();
                cmd = Command::new("ffmpeg");
                cmd.args(args);
            }
            let out = cmd.output().unwrap();
            done.store(true, Ordering::Relaxed);
            t.join().unwrap();
            let err = String::from_utf8_lossy(&out.stderr).into_owned();
            if with_audio {
                assert_eq!(out.stdout.len(), 10 * i420_len(64, 48), "{err}");
                assert!(tap.got.load(Ordering::Relaxed) && tap.take_peak() > 0.05, "{err}");
            } else {
                // é esta mensagem que faz o app repetir sem o áudio
                assert!(err.contains("does not contain any stream"), "{err}");
            }
        }
    }

    #[test]
    fn movimento_ignora_zonas() {
        let (w, h) = (320, 180);
        let still = vec![0u8; w * h];
        let mut moved = still.clone();
        // muda só o quarto esquerdo da imagem
        for row in moved.chunks_mut(w) {
            row[..w / 4].fill(255);
        }
        let level = |mask: crate::motion::Mask| {
            let mut m = Motion::new();
            m.feed(&still, w, h, 0.5, &mask);
            m.feed(&moved, w, h, 0.5, &mask)
        };
        assert!((level([0; 9]) - 0.25).abs() < 0.01);
        assert_eq!(level([0x000F; 9]), 0.0);
        assert_eq!(level([u16::MAX; 9]), 0.0);
    }

    #[test]
    fn filtro_de_video() {
        let mut s = Spec { source: Source::Demo { ch: 1 }, w: 0, h: 0, max_h: 0, fps_limit: 0, ffmpeg: String::new(), sens: 0.0, audio_rate: 0 };
        assert_eq!(vf(&s), None);
        s.max_h = 1080;
        s.fps_limit = 15;
        assert_eq!(vf(&s).unwrap(), "fps=15,scale=-2:'min(ih,1080)':flags=bilinear");
    }
}


