//! Reprodução: arquivos do dia, busca, prévia e exportação.

use super::*;

impl App {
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

    pub(super) fn day_files(&self) -> Vec<(PathBuf, f64, f64)> {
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

    pub(super) fn tick_player(&mut self, ctx: &egui::Context) {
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
}
