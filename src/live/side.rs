//! Painel direito: câmera selecionada, som, PTZ e eventos.

use super::*;

// ------------------------------------------------------------------ painel direito

fn sound_section(app: &mut App, ui: &mut Ui, c: ChannelRef) {
    let p = app.pal;
    ui.add_space(12.0);
    section_title(ui, &p, tr("Som do ambiente"));
    ui.add_space(2.0);
    let st = app.audio_status(c);
    let on = st.is_some();
    ui.horizontal(|ui| {
        let b = egui::Button::new(RichText::new(if on { tr("🔊  Som ligado") } else { tr("🔇  Ouvir") }).color(if on { Color32::WHITE } else { p.text }))
            .fill(if on { p.accent } else { p.panel2 })
            .min_size(vec2(130.0, 30.0));
        if ui.add(b).on_hover_text(tr("Atalho: M")).clicked() {
            app.toggle_audio(c);
        }
        let (txt, col) = match &st {
            Some(AudioStatus::Playing) => (tr("tocando"), p.ok),
            Some(AudioStatus::Connecting) => (tr("conectando…"), p.warn),
            Some(AudioStatus::NoAudio) => (tr("sem áudio"), p.dim),
            Some(AudioStatus::Error(_)) => (tr("falhou"), p.bad),
            None => ("", p.dim),
        };
        ui.label(RichText::new(txt).color(col).size(12.5));
    });
    if let Some(AudioStatus::NoAudio) = &st {
        ui.label(
            RichText::new(tr("A câmera não enviou som. Verifique se o microfone/áudio está ativado no app da câmera (iCSee: Configurações → Áudio)."))
                .size(11.5)
                .color(p.dim),
        );
    }
    if let Some(AudioStatus::Error(e)) = &st {
        ui.label(RichText::new(e).size(11.5).color(p.bad));
    }
    if matches!(st, Some(AudioStatus::Playing)) {
        let lvl = app.audio_level().sqrt().clamp(0.0, 1.0);
        ui.add(egui::ProgressBar::new(lvl).desired_height(6.0).fill(if lvl > 0.85 { p.warn } else { p.ok }));
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Volume")).color(p.dim));
        ui.spacing_mut().slider_width = 120.0;
        let mut v = app.cfg.audio_volume * 100.0;
        if ui.add(egui::Slider::new(&mut v, 0.0..=150.0).suffix("%").integer()).changed() {
            app.cfg.audio_volume = v / 100.0;
            app.mark_dirty();
        }
    });
}

fn ptz_pad(app: &mut App, ui: &mut Ui, c: Option<ChannelRef>) {
    let p = app.pal;
    let size = 168.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), size), Sense::hover());
    let center = rect.center();
    let r_out = size / 2.0 - 2.0;
    let r_in = 26.0;
    let painter = ui.painter();
    painter.circle_filled(center, r_out, p.panel2);
    painter.circle_stroke(center, r_out, Stroke::new(1.0, p.border));
    let resp = ui.interact(Rect::from_center_size(center, vec2(size, size)), Id::new("ptzpad"), Sense::click_and_drag());
    let mut hover_dir: Option<usize> = None;
    let pointer = ui.ctx().pointer_hover_pos().or(ui.ctx().pointer_interact_pos());
    if let Some(pp) = pointer {
        let d = pp - center;
        let len = d.length();
        if len > r_in && len < r_out {
            let ang = d.y.atan2(d.x);
            let idx = (((ang / std::f32::consts::FRAC_PI_4).round() as i32 + 8) % 8) as usize;
            hover_dir = Some(idx);
        }
    }
    // 8 direções: 0=direita, 2=baixo, 4=esquerda, 6=cima
    let dirs: [(f32, f32); 8] = [(1.0, 0.0), (1.0, -1.0), (0.0, -1.0), (-1.0, -1.0), (-1.0, 0.0), (-1.0, 1.0), (0.0, 1.0), (1.0, 1.0)];
    let pressed = resp.is_pointer_button_down_on();
    for k in 0..8 {
        let ang = k as f32 * std::f32::consts::FRAC_PI_4;
        let dir = vec2(ang.cos(), ang.sin());
        let pos = center + dir * (r_out * 0.66);
        let active = hover_dir == Some(k) && (resp.hovered() || pressed);
        if active {
            painter.circle_filled(pos, 17.0, if pressed { p.accent } else { p.accent.gamma_multiply(0.25) });
        }
        // seta
        let col = if active && pressed { Color32::WHITE } else if active { p.accent } else { p.dim };
        let s = if k % 2 == 0 { 7.0 } else { 5.0 };
        let tip = pos + dir * s;
        let perp = vec2(-dir.y, dir.x);
        let base = pos - dir * s * 0.6;
        painter.add(egui::Shape::convex_polygon(vec![tip, base + perp * s, base - perp * s], col, Stroke::NONE));
    }
    painter.circle_filled(center, r_in, p.panel);
    painter.circle_stroke(center, r_in, Stroke::new(1.0, p.border));
    painter.text(center, Align2::CENTER_CENTER, tr("PTZ"), semi(12.0), p.dim);

    let want = if pressed { hover_dir.map(|k| dirs[k]) } else { None };
    let Some(c) = c else { return };
    let sp = app.ptz_speed;
    let cur = app.ptz_dir;
    let next = want.map(|(x, y)| (x * sp, y * sp, 0.0));
    if next != cur && cur.map(|v| v.2 == 0.0).unwrap_or(true) {
        match next {
            Some((x, y, z)) => app.ptz(c, PtzCmd::Move { pan: x, tilt: y, zoom: z }),
            None => app.ptz(c, PtzCmd::Stop),
        }
        app.ptz_dir = next;
    }
}

pub(super) fn right_panel(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let c = app.tile_cam(app.selected);
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        section_title(ui, &p, tr("Câmera selecionada"));
        ui.add_space(2.0);
        match c {
            Some(c) => {
                ui.label(RichText::new(app.cfg.channel_name(c)).font(semi(16.0)));
                let key = app.cam_stream_key(c).cloned();
                let info = key.and_then(|k| app.streams.get(&k)).and_then(|s| {
                    s.handle.shared.inner.lock().ok().map(|i| (i.status.clone(), i.fps, i.w, i.h, i.motion_level))
                });
                if let Some((st, fps, w, h, ml)) = info {
                    let (txt, col) = match &st {
                        Status::Live => (tr("Ao vivo").to_string(), p.ok),
                        Status::Connecting => (tr("Conectando…").to_string(), p.warn),
                        Status::Error(e) => (e.clone(), p.bad),
                        Status::Ended => (tr("Encerrado").to_string(), p.dim),
                    };
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.0, col);
                        ui.label(RichText::new(txt).color(col).size(13.0));
                    });
                    ui.label(RichText::new(format!("{w}×{h} ({}) · {fps:.0} {}", res_label(h), tr("qps"))).color(p.dim).size(12.5));
                    let cpu = app.cam_stream_key(c).and_then(|k| app.streams.get(k)).map(|s| s.cpu.pct).unwrap_or(0.0);
                    ui.label(RichText::new(trf("Decodificação: {}% da CPU", &[&format!("{cpu:.1}")])).color(p.dim).size(12.5));
                    if app.cfg.motion_enabled {
                        ui.add_space(4.0);
                        ui.label(RichText::new(tr("Movimento na cena")).color(p.dim).size(12.0));
                        let bar = (ml * 12.0).clamp(0.0, 1.0);
                        ui.add(egui::ProgressBar::new(bar).desired_height(6.0).fill(if bar > 0.15 { p.warn } else { p.accent }));
                    }
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(tr("📷 Foto")).min_size(vec2(105.0, 30.0))).clicked() {
                        app.snapshot(c);
                    }
                    let rec = app.manual_rec.contains(&c) || app.is_recording(c);
                    let b = egui::Button::new(RichText::new(if rec { tr("⏹ Parar") } else { tr("⏺ Gravar") }).color(if rec { Color32::WHITE } else { p.text }))
                        .fill(if rec { p.bad } else { p.panel2 })
                        .min_size(vec2(105.0, 30.0));
                    if ui.add(b).clicked() {
                        app.toggle_record(c);
                    }
                });
                sound_section(app, ui, c);
            }
            None => {
                ui.label(RichText::new(tr("Clique em uma tela do mosaico")).color(p.dim));
            }
        }

        ui.add_space(14.0);
        section_title(ui, &p, tr("Controle PTZ"));
        ui.add_space(4.0);
        ptz_pad(app, ui, c);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Zoom")).color(p.dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (lbl, z) in [("+", 1.0f32), ("−", -1.0)] {
                    let r = ui.add(egui::Button::new(RichText::new(lbl).size(15.0)).min_size(vec2(44.0, 28.0)));
                    if let Some(c) = c {
                        let down = r.is_pointer_button_down_on();
                        let cur_zoom = app.ptz_dir.map(|v| v.2 == z * app.ptz_speed).unwrap_or(false);
                        if down && !cur_zoom {
                            let v = (0.0, 0.0, z * app.ptz_speed);
                            app.ptz(c, PtzCmd::Move { pan: 0.0, tilt: 0.0, zoom: v.2 });
                            app.ptz_dir = Some(v);
                        } else if !down && cur_zoom {
                            app.ptz(c, PtzCmd::Stop);
                            app.ptz_dir = None;
                        }
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Velocidade")).color(p.dim));
            ui.spacing_mut().slider_width = 110.0;
            ui.add(egui::Slider::new(&mut app.ptz_speed, 0.1..=1.0).show_value(false));
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Posição")).color(p.dim));
            ui.add(egui::DragValue::new(&mut app.preset).range(1..=255).speed(0.1));
            if ui.button(tr("Ir")).clicked() {
                if let Some(c) = c {
                    app.ptz(c, PtzCmd::GotoPreset(app.preset.to_string()));
                }
            }
            if ui.button(tr("Salvar")).on_hover_text(tr("Salva a posição atual da câmera")).clicked() {
                if let Some(c) = c {
                    app.ptz(c, PtzCmd::SetPreset(app.preset));
                }
            }
        });

        if let Some(c) = c {
            preset_list(app, ui, c);
        }

        ui.add_space(14.0);
        section_title(ui, &p, tr("Últimos eventos"));
        ui.add_space(2.0);
        let mut goto_events = false;
        for e in app.events.iter().take(6) {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, e.kind.color(&p));
                ui.label(RichText::new(e.time.format("%H:%M:%S").to_string()).color(p.dim).size(12.0).monospace());
                ui.add(egui::Label::new(RichText::new(format!("{} — {}", e.source, e.text)).size(12.0)).truncate());
            });
        }
        if ui.link(tr("Ver todos")).clicked() {
            goto_events = true;
        }
        if goto_events {
            app.tab = Tab::Events;
            app.unseen_events = 0;
        }
    });
}

/// Posições salvas na câmera, com nome.
fn preset_list(app: &mut App, ui: &mut Ui, c: ChannelRef) {
    if app.cfg.device(c.device).map(|d| d.kind != crate::config::DeviceKind::Rtsp).unwrap_or(true) {
        return;
    }
    let list = app.presets.get(&c).cloned();
    ui.horizontal(|ui| {
        let mut go = None;
        egui::ComboBox::from_id_salt("presets").width(150.0).selected_text(tr("Posições salvas")).show_ui(ui, |ui| {
            match &list {
                Some(l) if !l.is_empty() => {
                    for (token, name) in l {
                        if ui.selectable_label(false, name).clicked() {
                            go = Some(token.clone());
                        }
                    }
                }
                Some(_) => {
                    ui.label(tr("Nenhuma posição salva"));
                }
                None => {
                    ui.label(tr("Clique em ⟳ para ler da câmera"));
                }
            }
        });
        if let Some(t) = go {
            app.ptz(c, PtzCmd::GotoPreset(t));
        }
        if ui.button("⟳").on_hover_text(tr("Ler as posições da câmera")).clicked() {
            app.ptz(c, PtzCmd::ListPresets);
        }
    });
}
