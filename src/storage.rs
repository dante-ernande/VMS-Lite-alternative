//! Gravações em disco: agenda, limite de espaço/dias, uso por câmera e
//! pré-gravação (guardar os segundos anteriores ao movimento).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use chrono::{Datelike, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};

use crate::video::{hidden, Recorder};

const STAMP: &str = "%Y%m%d_%H%M%S";

// ------------------------------------------------------------ agenda

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Schedule {
    /// Segunda (0) a domingo (6).
    pub days: [bool; 7],
    /// Minutos desde 00:00. Início = fim significa o dia inteiro; início
    /// maior que o fim atravessa a meia-noite.
    pub from: u16,
    pub to: u16,
}

impl Default for Schedule {
    fn default() -> Self {
        Self { days: [true; 7], from: 18 * 60, to: 6 * 60 }
    }
}

impl Schedule {
    pub fn active(&self, t: NaiveDateTime) -> bool {
        let day = t.weekday().num_days_from_monday() as usize;
        let m = (t.hour() * 60 + t.minute()) as u16;
        if self.from == self.to {
            self.days[day]
        } else if self.from < self.to {
            self.days[day] && m >= self.from && m < self.to
        } else {
            // o trecho depois da meia-noite pertence ao dia em que começou
            (self.days[day] && m >= self.from) || (self.days[(day + 6) % 7] && m < self.to)
        }
    }
}

// ------------------------------------------------------------ uso e limite

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    /// Nome da pasta da câmera (`cam1_2`).
    pub cam: String,
    pub start: NaiveDateTime,
    pub size: u64,
    pub modified: SystemTime,
}

fn is_cam_dir(name: &str) -> bool {
    name.strip_prefix("cam")
        .and_then(|r| r.split_once('_'))
        .map(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u8>().is_ok())
        .unwrap_or(false)
}

fn stamp_of(p: &Path) -> Option<NaiveDateTime> {
    if p.extension()?.to_str()? != "mkv" {
        return None;
    }
    NaiveDateTime::parse_from_str(p.file_stem()?.to_str()?, STAMP).ok()
}

/// Lista só o que o próprio app grava (`camN_M/AAAAMMDD_HHMMSS.mkv`); nada
/// além disso pode ser apagado pelo limite de disco.
pub fn scan(record_dir: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(record_dir) else { return out };
    for d in dirs.flatten() {
        let cam = d.file_name().to_string_lossy().into_owned();
        if !is_cam_dir(&cam) {
            continue;
        }
        let Ok(files) = std::fs::read_dir(d.path()) else { continue };
        for f in files.flatten() {
            let path = f.path();
            let (Some(start), Ok(md)) = (stamp_of(&path), f.metadata()) else { continue };
            if md.is_file() {
                let modified = md.modified().unwrap_or_else(|_| SystemTime::now());
                out.push(Entry { path, cam: cam.clone(), start, size: md.len(), modified });
            }
        }
    }
    out
}

/// Bytes usados por pasta de câmera.
pub fn usage(entries: &[Entry]) -> BTreeMap<String, u64> {
    let mut m = BTreeMap::new();
    for e in entries {
        *m.entry(e.cam.clone()).or_insert(0) += e.size;
    }
    m
}

/// Arquivos a apagar (do mais antigo ao mais novo) para respeitar os limites.
/// 0 = sem limite. Arquivos alterados há menos de 2 minutos estão sendo
/// gravados e nunca são apagados.
pub fn plan_cleanup(entries: &[Entry], now: NaiveDateTime, clock: SystemTime, max_days: u32, max_bytes: u64) -> Vec<PathBuf> {
    let mut sorted: Vec<&Entry> = entries.iter().collect();
    sorted.sort_by_key(|e| e.start);
    let mut total: u64 = entries.iter().map(|e| e.size).sum();
    let cutoff = (max_days > 0).then(|| now - chrono::Duration::days(max_days as i64));
    let mut out = Vec::new();
    for e in sorted {
        let busy = clock.duration_since(e.modified).map(|d| d < Duration::from_secs(120)).unwrap_or(true);
        if busy {
            continue;
        }
        let old = cutoff.map(|c| e.start < c).unwrap_or(false);
        let full = max_bytes > 0 && total > max_bytes;
        if old || full {
            total = total.saturating_sub(e.size);
            out.push(e.path.clone());
        }
    }
    out
}

pub struct Report {
    pub usage: BTreeMap<String, u64>,
    pub removed: usize,
    pub freed: u64,
}

/// Aplica os limites e mede o uso (roda em segundo plano).
pub fn maintain(record_dir: &Path, max_days: u32, max_gb: u32) -> Report {
    let mut entries = scan(record_dir);
    let doomed = plan_cleanup(
        &entries,
        chrono::Local::now().naive_local(),
        SystemTime::now(),
        max_days,
        max_gb as u64 * 1_000_000_000,
    );
    let (mut removed, mut freed) = (0, 0);
    for p in doomed {
        if std::fs::remove_file(&p).is_ok() {
            removed += 1;
            if let Some(i) = entries.iter().position(|e| e.path == p) {
                freed += entries.swap_remove(i).size;
            }
        }
    }
    Report { usage: usage(&entries), removed, freed }
}

pub fn human_size(b: u64) -> String {
    if b >= 1_000_000_000 {
        format!("{:.1} GB", b as f64 / 1e9)
    } else {
        format!("{:.0} MB", b as f64 / 1e6)
    }
}

// ------------------------------------------------------------ pré-gravação

/// Duração pedida a cada pedaço do buffer (o corte cai no keyframe seguinte).
const PIECE_SECS: u32 = 2;

/// Grava continuamente pedaços curtos numa subpasta `.pre`. Sem movimento, os
/// antigos são descartados; com movimento, os pedaços do trecho (incluindo os
/// anteriores) são unidos num `.mkv` normal, sem recomprimir.
pub struct PreBuffer {
    pub rec: Recorder,
    dir: PathBuf,
    out_dir: PathBuf,
    ffmpeg: String,
    /// Início do trecho a guardar (já descontados os segundos anteriores).
    from: Option<NaiveDateTime>,
    /// Momento em que o movimento acabou.
    until: Option<NaiveDateTime>,
}

/// Pedaços do buffer, do mais antigo ao mais novo.
fn pieces(dir: &Path) -> Vec<(PathBuf, NaiveDateTime)> {
    let mut v: Vec<(PathBuf, NaiveDateTime)> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| stamp_of(&e.path()).map(|t| (e.path(), t))).collect())
        .unwrap_or_default();
    v.sort_by_key(|x| x.1);
    v
}

/// Une os pedaços em `out_dir`. Se a união falhar, move os pedaços soltos para
/// lá, para nada se perder.
pub fn join(ffmpeg: &str, files: &[(PathBuf, NaiveDateTime)], out_dir: &Path) {
    let Some(first) = files.first() else { return };
    let Some(dir) = first.0.parent() else { return };
    let list = dir.join("concat.txt");
    let text: String = files
        .iter()
        .filter_map(|f| f.0.file_name().and_then(|n| n.to_str()))
        .map(|n| format!("file '{n}'\n"))
        .collect();
    let out = out_dir.join(format!("{}.mkv", first.1.format(STAMP)));
    let ok = std::fs::write(&list, text).is_ok() && {
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "concat", "-safe", "0", "-i"])
            .arg(&list)
            .args(["-map", "0", "-c", "copy"])
            .arg(&out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hidden(&mut cmd);
        cmd.status().map(|s| s.success()).unwrap_or(false)
    };
    let _ = std::fs::remove_file(&list);
    for (p, _) in files {
        if ok {
            let _ = std::fs::remove_file(p);
        } else if let Some(n) = p.file_name() {
            let _ = std::fs::rename(p, out_dir.join(n));
        }
    }
}

impl PreBuffer {
    pub fn start(ffmpeg: &str, input: &[&str], url: &str, cam_dir: &Path) -> std::io::Result<Self> {
        let dir = cam_dir.join(".pre");
        let rec = Recorder::start_with(ffmpeg, input, url, &dir, PIECE_SECS)?;
        Ok(Self { rec, dir, out_dir: cam_dir.to_path_buf(), ffmpeg: ffmpeg.into(), from: None, until: None })
    }

    /// Há um trecho com movimento sendo guardado.
    pub fn saving(&self) -> bool {
        self.from.is_some()
    }

    /// Avança o estado. `motion`: há movimento agora; `pre`: segundos
    /// anteriores a guardar; `max`: duração máxima de cada arquivo.
    /// Devolve os pedaços prontos para unir (a união roda fora da interface).
    pub fn tick(&mut self, now: NaiveDateTime, motion: bool, pre: u32, max: u32) -> Option<Vec<(PathBuf, NaiveDateTime)>> {
        let secs = |s: u32| chrono::Duration::seconds(s as i64);
        if motion {
            self.until = None;
            self.from.get_or_insert(now - secs(pre));
        } else if self.from.is_some() {
            self.until.get_or_insert(now);
        }
        let all = pieces(&self.dir);
        // o último pedaço ainda está sendo escrito
        let done = all.len().saturating_sub(1);
        let Some(from) = self.from else {
            // descarta o que terminou antes da janela de pré-gravação
            let keep_from = now - secs(pre);
            for i in 0..done {
                if all[i + 1].1 <= keep_from {
                    let _ = std::fs::remove_file(&all[i].0);
                }
            }
            return None;
        };
        // pedaços que terminam depois do início do trecho
        let wanted: Vec<_> = (0..done).filter(|i| all[i + 1].1 > from).map(|i| all[i].clone()).collect();
        let current = all.last().map(|x| x.1);
        let ended = self.until.map(|u| current.map(|c| c > u).unwrap_or(false)).unwrap_or(false);
        let long = current.map(|c| (c - from).num_seconds() >= max.max(10) as i64).unwrap_or(false);
        if !ended && !long {
            return None;
        }
        self.from = if ended { None } else { current };
        if ended {
            self.until = None;
        }
        (!wanted.is_empty()).then_some(wanted)
    }

    pub fn join_in_background(&self, files: Vec<(PathBuf, NaiveDateTime)>) {
        let (ff, out) = (self.ffmpeg.clone(), self.out_dir.clone());
        std::thread::spawn(move || join(&ff, &files, &out));
    }

    /// Encerra o ffmpeg, salva o trecho em andamento e limpa o buffer.
    pub fn finish(mut self) {
        self.rec.quit_signal();
        self.rec.wait_or_kill(3000);
        let all = pieces(&self.dir);
        match self.from {
            Some(from) => {
                let wanted: Vec<_> =
                    (0..all.len()).filter(|i| all.get(i + 1).map(|n| n.1 > from).unwrap_or(true)).map(|i| all[i].clone()).collect();
                join(&self.ffmpeg, &wanted, &self.out_dir);
            }
            None => {
                for (p, _) in all {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, STAMP).unwrap()
    }

    #[test]
    fn agenda_atravessa_a_meia_noite() {
        // 2026-12-07 é segunda-feira
        let mut s = Schedule { days: [false; 7], from: 22 * 60, to: 6 * 60 };
        s.days[0] = true;
        assert!(s.active(t("20261207_230000")));
        assert!(s.active(t("20261208_055900")));
        assert!(!s.active(t("20261208_060000")));
        assert!(!s.active(t("20261207_050000")), "madrugada de segunda pertence a domingo");
        assert!(!s.active(t("20261208_230000")));
        s.from = 8 * 60;
        s.to = 18 * 60;
        assert!(s.active(t("20261207_120000")));
        assert!(!s.active(t("20261207_180000")));
        s.to = s.from;
        assert!(s.active(t("20261207_030000")));
    }

    #[test]
    fn limpeza_respeita_dias_tamanho_e_arquivo_em_uso() {
        let clock = SystemTime::now();
        let old = clock - Duration::from_secs(3600);
        let e = |name: &str, size, modified| Entry {
            path: name.into(),
            cam: "cam1_1".into(),
            start: t(name),
            size,
            modified,
        };
        let v = vec![
            e("20261201_000000", 100, old),
            e("20261206_000000", 100, old),
            e("20261207_000000", 100, old),
            e("20261207_100000", 100, clock),
        ];
        let now = t("20261207_100100");
        assert!(plan_cleanup(&v, now, clock, 0, 0).is_empty());
        assert_eq!(plan_cleanup(&v, now, clock, 3, 0), vec![PathBuf::from("20261201_000000")]);
        assert_eq!(plan_cleanup(&v, now, clock, 0, 250).len(), 2);
        // nem o limite mínimo apaga o que está sendo gravado
        assert_eq!(plan_cleanup(&v, now, clock, 0, 1).len(), 3);
    }

    #[test]
    fn varredura_ignora_arquivos_de_terceiros() {
        let root = std::env::temp_dir().join(format!("vms-lite-scan-{}", std::process::id()));
        for (dir, file) in [
            ("cam1_1", "20261207_100000.mkv"),
            ("cam1_1", "ferias.mkv"),
            ("cam1_1", "20261207_100000.mp4"),
            ("outros", "20261207_100000.mkv"),
            ("cam1_1/.pre", "20261207_100000.mkv"),
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join(file), b"x").unwrap();
        }
        let v = scan(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(usage(&v)["cam1_1"], 1);
    }

    /// Usa o ffmpeg de verdade: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn pre_gravacao_com_ffmpeg() {
        let root = std::env::temp_dir().join(format!("vms-lite-pre-{}", std::process::id()));
        // um H.264 com keyframe a cada 2 s, como o de uma câmera
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("camera.mp4");
        let made = Command::new("ffmpeg")
            .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=10:duration=60", "-g", "20", "-pix_fmt", "yuv420p"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(made.success());
        let mut b = PreBuffer::start("ffmpeg", &["-re", "-i"], src.to_str().unwrap(), &root).unwrap();
        let t0 = std::time::Instant::now();
        let mut joined = false;
        while t0.elapsed() < Duration::from_secs(45) && !joined {
            std::thread::sleep(Duration::from_millis(500));
            let motion = (12..18).contains(&t0.elapsed().as_secs());
            if let Some(files) = b.tick(chrono::Local::now().naive_local(), motion, 4, 600) {
                join("ffmpeg", &files, &root);
                joined = true;
            }
        }
        assert!(joined, "nenhum trecho salvo");
        b.finish();
        let files = pieces(&root);
        assert_eq!(files.len(), 1, "{files:?}");
        let d = crate::video::probe_duration("ffmpeg", &files[0].0).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        // 6 s de movimento + ~4 s anteriores
        assert!((8.0..25.0).contains(&d), "duração {d}");
    }
}
