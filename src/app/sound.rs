//! Som ao vivo e da reprodução: qual câmera toca e de onde vem o áudio.

use super::*;

impl App {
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

    pub(super) fn manage_audio(&mut self, ctx: &egui::Context) {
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
}
