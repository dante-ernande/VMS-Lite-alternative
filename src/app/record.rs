//! Gravação (manual, agenda, pré-gravação, limite de disco) e fotos.

use super::*;

impl App {
    // ------------------------------------------------------------ gravação

    pub fn is_recording(&self, c: ChannelRef) -> bool {
        self.recorders.contains_key(&c) || self.prebufs.get(&c).map(|b| b.saving()).unwrap_or(false)
    }

    pub fn recording_count(&self) -> usize {
        self.recorders.len() + self.prebufs.values().filter(|b| b.saving()).count()
    }

    /// A agenda manda gravar este canal agora.
    pub(super) fn scheduled_now(&self, c: ChannelRef) -> bool {
        self.cfg.chan(c).scheduled && self.cfg.schedule.active(Local::now().naive_local())
    }

    /// Mantém os buffers de pré-gravação e devolve as câmeras atendidas por eles.
    pub(super) fn manage_prebufs(&mut self) -> HashSet<ChannelRef> {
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
    pub(super) fn manage_storage(&mut self) {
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

    pub(super) fn manage_recorders(&mut self) {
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

    pub(super) fn save_png(&mut self, i420: Vec<u8>, w: usize, h: usize, (full, bt709, rotate, mirror): (bool, bool, u8, bool), name: String) {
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
}
