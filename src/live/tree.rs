//! Árvore de dispositivos à esquerda.

use super::*;

// ------------------------------------------------------------------ árvore

pub(super) fn device_tree(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Câmeras")).font(semi(16.0)));
        ui.label(RichText::new(app.cfg.all_channels().len().to_string()).color(p.dim));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(egui::Button::new(RichText::new("«").size(16.0)).frame(false)).on_hover_text(tr("Ocultar lista de câmeras (F2)")).clicked() {
                app.cfg.show_tree = false;
                app.mark_dirty();
            }
            if ui.add(egui::Button::new(RichText::new(tr("+  Adicionar")).size(13.0))).on_hover_text(tr("Adicionar câmera ou gravador")).clicked() {
                app.tab = Tab::Devices;
                app.form = Some(crate::config::Device { id: 0, ..Default::default() });
                app.form_is_new = true;
                app.form_test = None;
            }
        });
    });
    ui.add_space(4.0);
    ui.add(egui::TextEdit::singleline(&mut app.search).hint_text(tr("🔍  Buscar câmera…")).desired_width(f32::INFINITY));
    ui.add_space(6.0);
    let q = app.search.to_lowercase();
    let devices = app.cfg.devices.clone();
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        let mut groups: Vec<String> = Vec::new();
        for d in &devices {
            if !groups.contains(&d.group) {
                groups.push(d.group.clone());
            }
        }
        for g in groups {
            ui.add_space(4.0);
            section_title(ui, &p, if g.is_empty() { tr("Sem grupo") } else { &g });
            ui.add_space(2.0);
            for d in devices.iter().filter(|d| d.group == g) {
                let chans: Vec<u8> = (1..=d.channels.max(1))
                    .filter(|ch| q.is_empty() || d.channel_name(*ch).to_lowercase().contains(&q))
                    .collect();
                if chans.is_empty() {
                    continue;
                }
                let collapsed = app.collapsed.contains(&d.id) && q.is_empty();
                // status do dispositivo
                let sts: Vec<Option<Status>> = chans.iter().map(|ch| app.cam_status(ChannelRef { device: d.id, ch: *ch })).collect();
                let dev_status = if sts.iter().any(|s| s == &Some(Status::Live)) {
                    Some(Status::Live)
                } else if sts.iter().any(|s| matches!(s, Some(Status::Error(_)))) {
                    Some(Status::Error(String::new()))
                } else if sts.iter().any(|s| s.is_some()) {
                    Some(Status::Connecting)
                } else {
                    None
                };
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click_and_drag());
                let painter = ui.painter();
                if resp.hovered() {
                    painter.rect_filled(rect, 6.0, p.panel2);
                }
                // reordenar arrastando: solta acima deste dispositivo
                if resp.drag_started() && q.is_empty() {
                    egui::DragAndDrop::set_payload(ui.ctx(), DeviceDrag(d.id));
                }
                let dragging_other = egui::DragAndDrop::payload::<DeviceDrag>(ui.ctx()).map(|x| x.0 != d.id).unwrap_or(false);
                if dragging_other && resp.contains_pointer() {
                    painter.rect_filled(Rect::from_min_size(rect.left_top() - vec2(0.0, 2.0), vec2(rect.width(), 3.0)), 1.5, p.accent);
                }
                if let Some(src) = resp.dnd_release_payload::<DeviceDrag>() {
                    move_device(app, src.0, d.id);
                }
                let arrow = if collapsed { "▸" } else { "▾" };
                painter.text(pos2(rect.left() + 8.0, rect.center().y), Align2::LEFT_CENTER, arrow, FontId::proportional(13.0), p.dim);
                let icon = if d.channels > 1 { "🖴" } else { "📷" };
                painter.text(pos2(rect.left() + 24.0, rect.center().y), Align2::LEFT_CENTER, icon, FontId::proportional(14.0), p.dim);
                painter.text(pos2(rect.left() + 46.0, rect.center().y), Align2::LEFT_CENTER, &d.name, semi(14.0), p.text);
                painter.circle_filled(pos2(rect.right() - 10.0, rect.center().y), 4.0, status_color(&p, dev_status.as_ref()));
                if d.kind == DeviceKind::Demo {
                    painter.text(pos2(rect.right() - 22.0, rect.center().y), Align2::RIGHT_CENTER, tr("demo"), FontId::proportional(11.0), p.dim);
                }
                if resp.clicked() {
                    if collapsed {
                        app.collapsed.remove(&d.id);
                    } else {
                        app.collapsed.insert(d.id);
                    }
                }
                if resp.double_clicked() {
                    app.open_device_in_grid(d.id);
                }
                resp.context_menu(|ui| {
                    if ui.button(tr("▦  Abrir todos no mosaico")).clicked() {
                        app.open_device_in_grid(d.id);
                        ui.close_menu();
                    }
                    if ui.button(tr("✏  Editar")).clicked() {
                        app.form = Some(d.clone());
                        app.form_is_new = false;
                        app.form_test = None;
                        app.tab = Tab::Devices;
                        ui.close_menu();
                    }
                    if ui.button(tr("🗑  Remover")).clicked() {
                        app.tab = Tab::Devices;
                        app.confirm_delete = Some(d.id);
                        ui.close_menu();
                    }
                });
                if collapsed {
                    continue;
                }
                for (ch, st) in chans.iter().zip(sts) {
                    let c = ChannelRef { device: d.id, ch: *ch };
                    let custom = d.chan(*ch).name.trim().to_string();
                    let label = if !custom.is_empty() {
                        custom
                    } else if d.channels > 1 {
                        trf("Canal {}", &[&ch])
                    } else {
                        tr("Vídeo principal").into()
                    };
                    channel_row(app, ui, c, label, st);
                }
            }
        }
        if devices.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(tr("Nenhuma câmera ainda")).color(p.dim));
                if ui.button(tr("Adicionar a primeira")).clicked() {
                    app.tab = Tab::Devices;
                    app.form = Some(crate::config::Device { id: 0, ..Default::default() });
                    app.form_is_new = true;
                }
            });
        }
    });
}

/// Move o dispositivo `src` para antes de `dst` (adotando o grupo de `dst`).
fn move_device(app: &mut App, src: u32, dst: u32) {
    if src == dst {
        return;
    }
    let Some(from) = app.cfg.devices.iter().position(|d| d.id == src) else { return };
    let mut dev = app.cfg.devices.remove(from);
    let Some(to) = app.cfg.devices.iter().position(|d| d.id == dst) else {
        app.cfg.devices.insert(from, dev);
        return;
    };
    dev.group = app.cfg.devices[to].group.clone();
    app.cfg.devices.insert(to, dev);
    app.mark_dirty();
}

fn channel_row(app: &mut App, ui: &mut Ui, c: ChannelRef, label: String, st: Option<Status>) {
    let p = app.pal;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click_and_drag());
    let on_grid = (0..app.tile_count()).any(|i| app.tile_cam(i) == Some(c));
    let painter = ui.painter();
    if resp.hovered() || resp.dragged() {
        painter.rect_filled(rect, 6.0, p.panel2);
    }
    if on_grid {
        painter.rect_filled(Rect::from_min_size(pos2(rect.left() + 18.0, rect.top() + 7.0), vec2(2.5, 14.0)), 1.0, p.accent);
    }
    painter.circle_filled(pos2(rect.left() + 32.0, rect.center().y), 3.5, status_color(&p, st.as_ref()));
    painter.text(pos2(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, &label, FontId::proportional(13.5), if on_grid { p.text } else { p.dim.gamma_multiply(1.3) });
    if app.is_recording(c) {
        painter.text(pos2(rect.right() - 8.0, rect.center().y), Align2::RIGHT_CENTER, tr("● REC"), FontId::proportional(11.0), p.bad);
    }
    if resp.drag_started() {
        egui::DragAndDrop::set_payload(ui.ctx(), c);
    }
    if resp.double_clicked() {
        app.place_cam(c);
    }
    let resp = resp.on_hover_text(tr("Arraste para o mosaico ou dê dois cliques"));
    resp.context_menu(|ui| {
        if ui.button(tr("▶  Exibir na posição selecionada")).clicked() {
            app.place_cam(c);
            ui.close_menu();
        }
        if ui.button(tr("📷  Tirar foto")).clicked() {
            app.snapshot(c);
            ui.close_menu();
        }
        let rec = app.manual_rec.contains(&c);
        if ui.button(if rec { tr("⏹  Parar gravação") } else { tr("⏺  Gravar") }).clicked() {
            app.toggle_record(c);
            ui.close_menu();
        }
        if ui.button(tr("🎞  Ver gravações")).clicked() {
            app.player.cam = Some(c);
            app.player.scanned = None;
            app.stop_player();
            app.tab = Tab::Playback;
            ui.close_menu();
        }
    });
}

pub(super) fn drag_ghost(app: &App, ctx: &egui::Context) {
    let c = egui::DragAndDrop::payload::<ChannelRef>(ctx)
        .map(|c| *c)
        .or_else(|| egui::DragAndDrop::payload::<TileDrag>(ctx).and_then(|t| app.tile_cam(t.0)));
    let label = match (c, egui::DragAndDrop::payload::<DeviceDrag>(ctx)) {
        (Some(c), _) => Some(format!("📷  {}", app.cfg.channel_name(c))),
        (None, Some(d)) => app.cfg.device(d.0).map(|d| format!("↕  {}", d.name)),
        _ => None,
    };
    if let Some(label) = label {
        if let Some(pos) = ctx.pointer_interact_pos() {
            let p = &app.pal;
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("ghost")));
            let g = painter.layout_no_wrap(label, FontId::proportional(13.0), Color32::WHITE);
            let r = Rect::from_min_size(pos + vec2(14.0, 10.0), g.size() + vec2(20.0, 10.0));
            painter.rect_filled(r, 8.0, p.accent);
            painter.galley(r.min + vec2(10.0, 5.0), g, Color32::WHITE);
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }
}
