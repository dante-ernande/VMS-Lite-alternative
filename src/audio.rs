//! Som ao vivo e na reprodução.
//!
//! Um processo ffmpeg separado decodifica apenas o áudio da câmera (no RTSP
//! só a trilha de áudio é pedida, então quase não gasta rede) e entrega PCM
//! `f32` estéreo na taxa da placa de som. O `cpal` toca esse PCM com um
//! pequeno buffer (~150 ms) para manter a latência baixa.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::video::{hidden, humanize, AudioTap};

#[derive(Clone, PartialEq, Debug)]
pub enum AudioStatus {
    Connecting,
    Playing,
    /// A câmera (ou o arquivo) não tem trilha de áudio.
    NoAudio,
    Error(String),
}

#[derive(Clone, Debug)]
pub enum AudioSource {
    Rtsp { url: String },
    File { path: PathBuf, offset: f64, speed: f32 },
    /// Áudio que já vem pela conexão do vídeo.
    Tap(Arc<AudioTap>),
}

pub struct AudioShared {
    pub status: Mutex<AudioStatus>,
    pub stop: AtomicBool,
    /// Volume 0..=1.5 (f32 em bits).
    pub volume: AtomicU32,
    /// Pico recente do sinal 0..=1 (f32 em bits) — para o medidor de nível.
    pub level: AtomicU32,
    child: Mutex<Option<Child>>,
}

impl AudioShared {
    pub fn status(&self) -> AudioStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or(AudioStatus::Connecting)
    }
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
    pub fn cpu_ticks(&self) -> Option<u64> {
        self.child.lock().ok().as_ref().and_then(|c| c.as_ref()).and_then(crate::perf::child_ticks)
    }
    pub fn set_volume(&self, v: f32) {
        self.volume.store(v.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
    }
}

pub struct AudioHandle {
    pub shared: Arc<AudioShared>,
}

impl Drop for AudioHandle {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Ok(mut c) = self.shared.child.lock() {
            if let Some(ch) = c.as_mut() {
                let _ = ch.kill();
            }
        }
    }
}

/// Buffer compartilhado entre o leitor (ffmpeg) e a placa de som.
struct Ring {
    q: VecDeque<f32>,
    /// Aguardando encher antes de tocar (evita estalos após falta de dados).
    priming: bool,
}

/// Nomes das saídas de som disponíveis.
pub fn output_devices() -> Vec<String> {
    cpal::default_host().output_devices().map(|it| it.filter_map(|d| d.name().ok()).collect()).unwrap_or_default()
}

/// A saída escolhida (por nome) ou a padrão, se ela não existir mais.
fn output_device(name: &str) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if !name.is_empty() {
        if let Some(d) = host.output_devices().ok().and_then(|mut it| it.find(|d| d.name().map(|n| n == name).unwrap_or(false))) {
            return Some(d);
        }
    }
    host.default_output_device()
}

/// Taxa de amostragem da saída (0 = não há saída de som).
pub fn output_rate(name: &str) -> u32 {
    output_device(name).and_then(|d| d.default_output_config().ok()).map(|c| c.sample_rate().0).unwrap_or(0)
}

pub fn start(ffmpeg: String, src: AudioSource, output: String, volume: f32, ctx: egui::Context) -> AudioHandle {
    let shared = Arc::new(AudioShared {
        status: Mutex::new(AudioStatus::Connecting),
        stop: AtomicBool::new(false),
        volume: AtomicU32::new(volume.clamp(0.0, 1.5).to_bits()),
        level: AtomicU32::new(0f32.to_bits()),
        child: Mutex::new(None),
    });
    let sh = shared.clone();
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || run(&sh, &ffmpeg, &src, &output, &ctx))
        .ok();
    AudioHandle { shared }
}

fn set_status(sh: &AudioShared, s: AudioStatus, ctx: &egui::Context) {
    if let Ok(mut cur) = sh.status.lock() {
        if *cur != s {
            *cur = s;
            ctx.request_repaint();
        }
    }
}

fn sleep_unless_stopped(sh: &AudioShared, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end {
        if sh.stop.load(Ordering::SeqCst) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Abre a saída de som. O `cpal::Stream` precisa viver nesta thread.
fn open_output(sh: &Arc<AudioShared>, ring: &Arc<Mutex<Ring>>, output: &str) -> Result<(cpal::Stream, u32), String> {
    let dev = output_device(output).ok_or("nenhuma saída de som encontrada")?;
    let cfg = dev.default_output_config().map_err(|e| format!("saída de som: {e}"))?;
    let rate = cfg.sample_rate().0;
    let fmt = cfg.sample_format();
    let cfg: cpal::StreamConfig = cfg.into();
    let stream = match fmt {
        cpal::SampleFormat::F32 => build::<f32>(&dev, &cfg, sh.clone(), ring.clone()),
        cpal::SampleFormat::I16 => build::<i16>(&dev, &cfg, sh.clone(), ring.clone()),
        cpal::SampleFormat::U16 => build::<u16>(&dev, &cfg, sh.clone(), ring.clone()),
        cpal::SampleFormat::I32 => build::<i32>(&dev, &cfg, sh.clone(), ring.clone()),
        other => return Err(format!("formato de som não suportado: {other:?}")),
    }?;
    stream.play().map_err(|e| format!("saída de som: {e}"))?;
    Ok((stream, rate))
}

fn build<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, sh: Arc<AudioShared>, ring: Arc<Mutex<Ring>>) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = cfg.channels as usize;
    let rate = cfg.sample_rate.0 as usize;
    let prime = rate * 2 * 120 / 1000; // ~120 ms de estéreo antes de tocar
    dev.build_output_stream(
        cfg,
        move |out: &mut [T], _| {
            let vol = f32::from_bits(sh.volume.load(Ordering::Relaxed));
            let mut r = match ring.lock() {
                Ok(r) => r,
                Err(_) => return,
            };
            if r.priming && r.q.len() >= prime {
                r.priming = false;
            }
            for frame in out.chunks_mut(channels) {
                let (l, rr) = if r.priming {
                    (0.0, 0.0)
                } else {
                    match (r.q.pop_front(), r.q.pop_front()) {
                        (Some(a), Some(b)) => (a * vol, b * vol),
                        _ => {
                            r.priming = true;
                            (0.0, 0.0)
                        }
                    }
                };
                for (k, s) in frame.iter_mut().enumerate() {
                    let v = match (channels, k) {
                        (1, _) => (l + rr) * 0.5,
                        (_, 0) => l,
                        (_, 1) => rr,
                        _ => 0.0,
                    };
                    *s = T::from_sample(v.clamp(-1.0, 1.0));
                }
            }
        },
        |e| eprintln!("áudio: {e}"),
        None,
    )
    .map_err(|e| format!("saída de som: {e}"))
}

fn is_no_audio(err: &str) -> bool {
    let l = err.to_lowercase();
    l.contains("matches no streams")
        || l.contains("does not contain any stream")
        || l.contains("no audio")
        || l.contains("nothing was set up")
        || (l.contains("output file") && l.contains("empty"))
}

/// Passa o PCM recebido para o buffer da placa de som e mede o pico.
struct Feeder {
    max_q: usize,
    keep_q: usize,
    peak: f32,
    peak_t: Instant,
    carry: Vec<u8>,
}

impl Feeder {
    fn new(rate: u32) -> Self {
        Self {
            max_q: rate as usize * 2 / 2,         // no máximo ~0,5 s de atraso
            keep_q: rate as usize * 2 * 15 / 100, // volta para ~150 ms
            peak: 0.0,
            peak_t: Instant::now(),
            carry: Vec::new(),
        }
    }

    fn push(&mut self, sh: &AudioShared, ring: &Mutex<Ring>, data: &[u8]) {
        self.carry.extend_from_slice(data);
        let whole = self.carry.len() / 4 * 4;
        let vol = f32::from_bits(sh.volume.load(Ordering::Relaxed));
        if let Ok(mut r) = ring.lock() {
            for c in self.carry[..whole].chunks_exact(4) {
                let s = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                self.peak = self.peak.max((s * vol).abs());
                r.q.push_back(s);
            }
            if r.q.len() > self.max_q {
                let drop_n = (r.q.len() - self.keep_q) / 2 * 2;
                r.q.drain(..drop_n);
            }
        }
        self.carry.drain(..whole);
        if self.peak_t.elapsed() >= Duration::from_millis(80) {
            let old = f32::from_bits(sh.level.load(Ordering::Relaxed));
            let v = if self.peak > old { self.peak } else { old * 0.6 + self.peak * 0.4 };
            sh.level.store(v.min(1.0).to_bits(), Ordering::Relaxed);
            self.peak = 0.0;
            self.peak_t = Instant::now();
        }
    }
}

/// Toca o áudio que chega pela conexão do vídeo.
fn run_tap(sh: &Arc<AudioShared>, tap: &AudioTap, ring: &Mutex<Ring>, rate: u32, ctx: &egui::Context) {
    let (tx, rx) = std::sync::mpsc::sync_channel(32);
    if let Ok(mut s) = tap.sink.lock() {
        *s = Some(tx);
    }
    let mut feeder = Feeder::new(rate);
    while !sh.stop.load(Ordering::SeqCst) {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(data) => {
                set_status(sh, AudioStatus::Playing, ctx);
                feeder.push(sh, ring, &data);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            // outro tocador assumiu este fluxo
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn run(sh: &Arc<AudioShared>, ffmpeg: &str, src: &AudioSource, output: &str, ctx: &egui::Context) {
    let ring = Arc::new(Mutex::new(Ring { q: VecDeque::new(), priming: true }));
    let (_stream, rate) = match open_output(sh, &ring, output) {
        Ok(x) => x,
        Err(e) => {
            set_status(sh, AudioStatus::Error(e), ctx);
            return;
        }
    };
    if let AudioSource::Tap(tap) = src {
        run_tap(sh, tap, &ring, rate, ctx);
        return;
    }
    let is_file = matches!(src, AudioSource::File { .. });
    let mut backoff = 2u64;
    let mut no_audio_hits = 0;
    loop {
        if sh.stop.load(Ordering::SeqCst) {
            return;
        }
        set_status(sh, AudioStatus::Connecting, ctx);
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        match src {
            AudioSource::Rtsp { url } => {
                cmd.args([
                    "-rtsp_transport", "tcp", "-allowed_media_types", "audio", "-timeout", "6000000",
                    "-fflags", "nobuffer", "-flags", "low_delay", "-analyzeduration", "1000000", "-probesize", "200000",
                ]);
                cmd.arg("-i").arg(url);
            }
            AudioSource::File { path, offset, speed } => {
                cmd.args(["-ss", &format!("{:.2}", offset.max(0.0)), "-readrate", &format!("{speed:.2}")]);
                cmd.arg("-i").arg(path);
            }
            AudioSource::Tap(_) => return,
        }
        if let AudioSource::File { speed, .. } = src {
            if (speed - 1.0).abs() > 0.01 {
                // muda a velocidade sem mudar o tom
                cmd.args(["-af", &format!("atempo={speed:.2}")]);
            }
        }
        cmd.args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "2", "-ar"])
            .arg(rate.to_string())
            .args(["-f", "f32le", "pipe:1"]);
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
                set_status(sh, AudioStatus::Error(msg), ctx);
                return;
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
        // (todas as linhas de erro, última linha)
        let errs = Arc::new(Mutex::new((String::new(), String::new())));
        if let Some(se) = stderr {
            let le = errs.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(se).lines().map_while(Result::ok) {
                    let l = line.trim().to_string();
                    if !l.is_empty() {
                        let mut g = le.lock().unwrap();
                        if g.0.len() < 8192 {
                            g.0.push_str(&l);
                            g.0.push('\n');
                        }
                        if !l.starts_with("To ignore this") {
                            g.1 = l;
                        }
                    }
                }
            });
        }
        let mut got = 0usize;
        if let Some(mut out) = stdout {
            let mut buf = vec![0u8; 4096 * 4];
            let mut feeder = Feeder::new(rate);
            loop {
                if sh.stop.load(Ordering::Relaxed) {
                    break;
                }
                let n = match out.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                if got == 0 {
                    set_status(sh, AudioStatus::Playing, ctx);
                }
                got += n;
                feeder.push(sh, &ring, &buf[..n]);
            }
        }
        if let Some(mut c) = sh.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        sh.level.store(0f32.to_bits(), Ordering::Relaxed);
        if let Ok(mut r) = ring.lock() {
            r.q.clear();
            r.priming = true;
        }
        if sh.stop.load(Ordering::SeqCst) {
            return;
        }
        // dá um instante para a thread de stderr registrar a última linha
        std::thread::sleep(Duration::from_millis(50));
        let (all, e) = errs.lock().unwrap().clone();
        if got == 0 && is_no_audio(&all) {
            set_status(sh, AudioStatus::NoAudio, ctx);
            return;
        }
        if is_file {
            if got == 0 {
                set_status(sh, AudioStatus::NoAudio, ctx);
            }
            return;
        }
        if got == 0 {
            // conectou mas não veio nenhum áudio: depois de algumas vezes,
            // assume que a câmera não envia som
            let l = e.to_lowercase();
            let network = ["401", "unauthorized", "timed out", "timeout", "refused", "unreachable", "404"]
                .iter()
                .any(|k| l.contains(k));
            if !network {
                no_audio_hits += 1;
            }
            if no_audio_hits >= 3 {
                set_status(sh, AudioStatus::NoAudio, ctx);
                return;
            }
        } else {
            no_audio_hits = 0;
            backoff = 2;
        }
        set_status(sh, AudioStatus::Error(humanize(&e)), ctx);
        sleep_unless_stopped(sh, Duration::from_secs(backoff));
        backoff = (backoff * 2).min(30);
    }
}

