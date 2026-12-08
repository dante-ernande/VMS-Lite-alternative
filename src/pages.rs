//! Páginas: Reprodução, Dispositivos, Eventos e Configurações.

use std::time::{Duration, Instant};

use chrono::{Duration as CDur, Local, Timelike};
use egui::{pos2, vec2, Align, Align2, Color32, FontId, Layout, Margin, Rect, RichText, Sense, Stroke, Ui};

use crate::app::{App, EvKind, Tab};
use crate::config::{ChannelRef, Device, DeviceKind, MAX_HEIGHTS, RTSP_PRESETS};
use crate::live::{card, section_title};
use crate::theme::{semi, ACCENTS};
use crate::i18n::{tr, trf};

fn page_frame(app: &App) -> egui::Frame {
    egui::Frame::new().fill(app.pal.bg).inner_margin(Margin::same(20))
}

// ================================================================== reprodução

pub fn playback(app: &mut App, ctx: &egui::Context) {
    let p = app.pal;
    let rescan = app.player.scanned.map(|t| t.elapsed() > Duration::from_secs(6)).unwrap_or(true);
    if rescan {
        let first = app.player.scanned.is_none();
        app.scan_recordings();
        if first && app.player.cur.is_none() && std::env::var("VMS_LITE_PLAY").is_ok() && !app.player.files.is_empty() {
            app.play_file(ctx, 0, 1.0);
        }
    }
    ctx.request_repaint_after(Duration::from_secs(6));

    egui::SidePanel::left("pb_left")
        .exact_width(270.0)
        .resizable(false)
        .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::same(12)).stroke(Stroke::new(1.0, p.border)))
        .show(ctx, |ui| {
            ui.label(RichText::new(tr("Gravações")).font(semi(16.0)));
            ui.add_space(6.0);
            section_title(ui, &p, tr("Câmera"));
            let cams = app.cfg.all_channels();
            let cur_name = app.player.cam.map(|c| app.cfg.channel_name(c)).unwrap_or_else(|| "—".into());
            let mut chosen: Option<ChannelRef> = None;
            egui::ComboBox::from_id_salt("pb_cam").width(ui.available_width()).selected_text(cur_name).show_ui(ui, |ui| {
                for c in &cams {
                    if ui.selectable_label(app.player.cam == Some(*c), app.cfg.channel_name(*c)).clicked() {
                        chosen = Some(*c);
                    }
                }
            });
            if let Some(c) = chosen {
                app.player.cam = Some(c);
                app.player.mark_in = None;
                app.player.mark_out = None;
                app.stop_player();
                app.scan_recordings();
            }
            ui.add_space(8.0);
            section_title(ui, &p, tr("Data"));
            ui.horizontal(|ui| {
                let mut changed = false;
                if ui.button("◀").clicked() {
                    app.player.date -= CDur::days(1);
                    changed = true;
                }
                ui.label(RichText::new(app.player.date.format("%d/%m/%Y").to_string()).font(semi(15.0)));
                if ui.button("▶").clicked() {
                    app.player.date += CDur::days(1);
                    changed = true;
                }
                if ui.button(tr("Hoje")).clicked() {
                    app.player.date = Local::now().date_naive();
                    changed = true;
                }
                if changed {
                    app.player.mark_in = None;
                    app.player.mark_out = None;
                    app.stop_player();
                    app.scan_recordings();
                }
            });
            ui.add_space(8.0);
            section_title(ui, &p, &trf("Arquivos ({})", &[&app.player.files.len()]));
            let mut play: Option<usize> = None;
            egui::ScrollArea::vertical().auto_shrink([false; 2]).max_height(ui.available_height() - 44.0).show(ui, |ui| {
                if app.player.files.is_empty() {
                    ui.add_space(10.0);
                    ui.label(RichText::new(tr("Nenhuma gravação nesta data.")).color(p.dim));
                    ui.label(RichText::new(tr("Use ⏺ Gravar no Ao vivo ou ative a gravação por movimento em Configurações.")).color(p.dim).size(12.0));
                }
                for (i, f) in app.player.files.iter().enumerate() {
                    let end = f.start + CDur::milliseconds((f.dur * 1000.0) as i64);
                    let sel = app.player.cur == Some(i);
                    let d = f.dur.max(0.0) as u64;
                    let short = if d >= 60 { format!("{}m{:02}", d / 60, d % 60) } else { format!("{d}s") };
                    let label = format!(
                        "{} → {}  {}{}",
                        f.start.format("%H:%M:%S"),
                        end.format("%H:%M:%S"),
                        short,
                        if f.estimated { "*" } else { "" }
                    );
                    if ui.selectable_label(sel, RichText::new(label).monospace().size(12.0)).clicked() {
                        play = Some(i);
                    }
                }
            });
            if let Some(i) = play {
                app.play_file(ctx, i, 0.0);
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                if ui.button(tr("📁  Abrir pasta das gravações")).clicked() {
                    let dir = app.player.cam.map(|c| app.cfg.cam_dir(c)).unwrap_or(app.cfg.record_dir.clone());
                    app.open_folder(&dir);
                }
            });
        });

    egui::TopBottomPanel::bottom("pb_timeline")
        .exact_height(162.0)
        .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(16, 10)).stroke(Stroke::new(1.0, p.border)))
        .show(ctx, |ui| {
            // controles
            ui.horizontal(|ui| {
                let playing = app.player.handle.is_some() && !app.player.paused;
                let lbl = if playing { tr("⏸  Pausar") } else { tr("▶  Reproduzir") };
                let b = egui::Button::new(RichText::new(lbl).color(Color32::WHITE)).fill(p.accent).min_size(vec2(120.0, 30.0));
                if ui.add(b).clicked() {
                    if playing {
                        app.player.base = app.player.pos();
                        app.player.handle = None;
                        app.player.paused = true;
                    } else if let Some(i) = app.player.cur {
                        let pos = app.player.base;
                        app.play_file(ctx, i, pos);
                    } else if !app.player.files.is_empty() {
                        app.play_file(ctx, 0, 0.0);
                    }
                }
                if ui.add(egui::Button::new(tr("⏹  Parar")).min_size(vec2(0.0, 30.0))).clicked() {
                    app.stop_player();
                }
                if ui.add(egui::Button::new("⏪ 10 s").min_size(vec2(0.0, 30.0))).clicked() {
                    if let Some(i) = app.player.cur {
                        let pos = (app.player.pos() - 10.0).max(0.0);
                        app.play_file(ctx, i, pos);
                    }
                }
                if ui.add(egui::Button::new("10 s ⏩").min_size(vec2(0.0, 30.0))).clicked() {
                    if let Some(i) = app.player.cur {
                        let pos = app.player.pos() + 10.0;
                        app.play_file(ctx, i, pos);
                    }
                }
                ui.separator();
                ui.label(RichText::new(tr("Velocidade")).color(p.dim));
                for s in [0.5f32, 1.0, 2.0, 4.0, 8.0] {
                    let sel = (app.player.speed - s).abs() < 0.01;
                    if ui.selectable_label(sel, format!("{s}×")).clicked() && !sel {
                        let pos = app.player.pos();
                        app.player.speed = s;
                        if let (Some(i), true) = (app.player.cur, app.player.handle.is_some()) {
                            app.play_file(ctx, i, pos);
                        } else {
                            app.player.base = pos;
                        }
                    }
                }
                ui.separator();
                let snd = app.cfg.audio_playback;
                let tip = if app.player.speed <= 2.0 { tr("Som da gravação") } else { tr("O som toca até a velocidade 2×") };
                if ui.selectable_label(snd, if snd { tr("🔊 Som") } else { tr("🔇 Som") }).on_hover_text(tip).clicked() {
                    app.cfg.audio_playback = !snd;
                    app.mark_dirty();
                    if let (Some(i), true) = (app.player.cur, app.player.handle.is_some()) {
                        let pos = app.player.pos();
                        app.play_file(ctx, i, pos);
                    }
                }
                if ui.add(egui::Button::new(tr("📷  Foto")).min_size(vec2(0.0, 30.0))).clicked() {
                    match app.player.last_src.clone() {
                        Some(src) if app.player.tex_seq > 0 => {
                            let name = app.player.cam.map(|c| app.cfg.channel_name(c)).unwrap_or_default();
                            let ch = app.player.cam.map(|c| app.cfg.chan(c)).unwrap_or_default();
                            app.save_frame(&src, format!("{name}_gravacao"), ch.rotate, ch.mirror);
                        }
                        _ => app.toast(tr("Reproduza um trecho para tirar a foto")),
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(f) = app.player.cur.and_then(|i| app.player.files.get(i)) {
                        let t = f.start + CDur::milliseconds((app.player.pos() * 1000.0) as i64);
                        ui.label(RichText::new(t.format("%H:%M:%S").to_string()).font(semi(18.0)));
                    }
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| export_controls(app, ui));
            ui.add_space(6.0);
            timeline(app, ui, ctx);
        });

    egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::same(12))).show(ctx, |ui| {
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 8.0, p.video_bg);
        let has_frame = app.player.tex_seq > 0 && app.player.cur.is_some() && app.player.last_src.is_some();
        if has_frame {
            let ch = app.player.cam.map(|c| app.cfg.chan(c)).unwrap_or_default();
            let (rw, rh) = (app.player.res[0] as f32, app.player.res[1].max(1) as f32);
            let aspect = if ch.rotate % 2 == 1 { rh / rw } else { rw / rh };
            let img = if rect.width() / rect.height() > aspect {
                Rect::from_center_size(rect.center(), vec2(rect.height() * aspect, rect.height()))
            } else {
                Rect::from_center_size(rect.center(), vec2(rect.width(), rect.width() / aspect))
            };
            let opts = crate::gpu::DrawOpts { rotate: ch.rotate, mirror: ch.mirror, ..Default::default() };
            match (&app.player.last_src, &app.player.tex) {
                (Some(src), _) if crate::gpu::available() => crate::gpu::paint(&painter, img, src, opts),
                (_, Some(t)) => {
                    painter.image(t.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                _ => {}
            }
            if app.player.paused {
                painter.rect_filled(Rect::from_center_size(rect.center(), vec2(70.0, 70.0)), 35.0, Color32::from_black_alpha(140));
                painter.text(rect.center(), Align2::CENTER_CENTER, "⏸", FontId::proportional(30.0), Color32::WHITE);
            }
        } else {
            painter.text(rect.center() - vec2(0.0, 14.0), Align2::CENTER_CENTER, "🎞", FontId::proportional(40.0), Color32::from_gray(90));
            let msg = if app.player.files.is_empty() {
                tr("Sem gravações para esta câmera e data")
            } else {
                tr("Escolha um arquivo ou clique na linha do tempo")
            };
            painter.text(rect.center() + vec2(0.0, 28.0), Align2::CENTER_CENTER, msg, FontId::proportional(14.0), Color32::from_gray(140));
        }
    });
}

/// Marcar início/fim e exportar.
fn export_controls(app: &mut App, ui: &mut Ui) {
    let hms = |s: f64| format!("{:02}:{:02}:{:02}", s as u32 / 3600, s as u32 / 60 % 60, s as u32 % 60);
    let pos = app.day_pos();
    let a = app.player.mark_in.map(hms).unwrap_or_else(|| tr("Início").into());
    if ui.add_enabled(pos.is_some(), egui::Button::new(format!("[ {a}"))).on_hover_text(tr("Marcar o início do trecho")).clicked() {
        app.player.mark_in = pos;
        if app.player.mark_out.zip(pos).map(|(o, p)| o <= p).unwrap_or(false) {
            app.player.mark_out = None;
        }
    }
    let b = app.player.mark_out.map(hms).unwrap_or_else(|| tr("Fim").into());
    if ui.add_enabled(pos.is_some(), egui::Button::new(format!("{b} ]"))).on_hover_text(tr("Marcar o fim do trecho")).clicked() {
        app.player.mark_out = pos;
        if app.player.mark_in.zip(pos).map(|(i, p)| i >= p).unwrap_or(false) {
            app.player.mark_in = None;
        }
    }
    let ready = app.player.mark_in.is_some() && app.player.mark_out.is_some() && !app.player.exporting;
    let label = if app.player.exporting { tr("Exportando…") } else { tr("⬇  Exportar MP4") };
    if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
        app.export_marked();
    }
    if app.player.view_span < 86400.0 && ui.button("24 h").on_hover_text(tr("Mostrar o dia inteiro")).clicked() {
        app.player.view_start = 0.0;
        app.player.view_span = 86400.0;
    }
}

const DAY: f64 = 86400.0;
const MIN_SPAN: f64 = 120.0;

/// Nova janela da linha do tempo, com zoom (`factor`) em volta de `at`.
fn zoom_view(start: f64, span: f64, at: f64, factor: f64) -> (f64, f64) {
    let new = (span * factor).clamp(MIN_SPAN, DAY);
    let start = at - (at - start) * new / span;
    (start.clamp(0.0, DAY - new), new)
}

/// Intervalo entre as marcas para caberem uns 8–12 rótulos.
fn tick_step(span: f64) -> f64 {
    [10.0, 30.0, 60.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 10800.0]
        .into_iter()
        .find(|s| span / s <= 12.0)
        .unwrap_or(10800.0)
}

fn timeline(app: &mut App, ui: &mut Ui, ctx: &egui::Context) {
    let p = app.pal;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click_and_drag());
    let painter = ui.painter_at(rect.expand(2.0));
    let bar = Rect::from_min_max(pos2(rect.left(), rect.top() + 4.0), pos2(rect.right(), rect.top() + 32.0));

    // roda do mouse: zoom no cursor; rolagem horizontal (ou Shift): desliza
    if let Some(hp) = resp.hover_pos() {
        let d = ui.input(|i| i.smooth_scroll_delta);
        let (mut start, mut span) = (app.player.view_start, app.player.view_span);
        if d.y != 0.0 {
            let at = start + ((hp.x - bar.left()) / bar.width()) as f64 * span;
            (start, span) = zoom_view(start, span, at, (-d.y as f64 / 200.0).exp());
        }
        if d.x != 0.0 {
            start = (start - (d.x / bar.width()) as f64 * span).clamp(0.0, DAY - span);
        }
        app.player.view_start = start;
        app.player.view_span = span;
    }
    // acompanha a reprodução quando ela sai da janela
    if app.player.handle.is_some() && app.player.scrub.is_none() {
        if let Some(pos) = app.day_pos() {
            let (s, w) = (app.player.view_start, app.player.view_span);
            if pos > s + w && pos < s + w + 5.0 {
                app.player.view_start = (pos - w * 0.05).clamp(0.0, DAY - w);
            }
        }
    }
    let (start, span) = (app.player.view_start, app.player.view_span);
    let x_of = |s: f64| bar.left() + ((s - start) / span) as f32 * bar.width();
    let s_of = |x: f32| (start + ((x - bar.left()) / bar.width()) as f64 * span).clamp(0.0, DAY - 1.0);
    let hms = |s: f64| format!("{:02}:{:02}:{:02}", s as u32 / 3600, s as u32 / 60 % 60, s as u32 % 60);

    painter.rect_filled(bar, 6.0, p.panel2);
    let inner = ui.painter_at(bar);
    let day0 = app.player.date.and_hms_opt(0, 0, 0).unwrap();
    for f in &app.player.files {
        let s = (f.start - day0).num_seconds() as f64;
        let r = Rect::from_min_max(pos2(x_of(s), bar.top() + 3.0), pos2(x_of(s + f.dur).max(x_of(s) + 2.0), bar.bottom() - 3.0));
        inner.rect_filled(r, 2.0, p.accent.gamma_multiply(0.85));
    }
    // trecho marcado
    if let (Some(a), Some(b)) = (app.player.mark_in, app.player.mark_out) {
        inner.rect_filled(Rect::from_min_max(pos2(x_of(a), bar.top()), pos2(x_of(b), bar.bottom())), 0.0, p.ok.gamma_multiply(0.35));
    }
    for m in [app.player.mark_in, app.player.mark_out].into_iter().flatten() {
        inner.line_segment([pos2(x_of(m), bar.top()), pos2(x_of(m), bar.bottom())], Stroke::new(2.0, p.ok));
    }
    // marcas de movimento do dia
    for e in app.events.iter().filter(|e| e.kind == EvKind::Motion && e.cam == app.player.cam) {
        if e.time.date_naive() == app.player.date {
            inner.circle_filled(pos2(x_of(e.time.num_seconds_from_midnight() as f64), bar.bottom() - 2.0), 2.5, p.warn);
        }
    }
    let step = tick_step(span);
    let mut s = (start / step).ceil() * step;
    while s <= start + span {
        let x = x_of(s);
        painter.line_segment([pos2(x, bar.bottom()), pos2(x, bar.bottom() + 6.0)], Stroke::new(1.0, p.dim));
        if s < DAY && x < bar.right() - 30.0 {
            let t = if step < 60.0 { hms(s) } else { hms(s)[..5].to_string() };
            painter.text(pos2(x + 2.0, bar.bottom() + 8.0), Align2::LEFT_TOP, t, FontId::proportional(11.0), p.dim);
        }
        s += step;
    }
    // agora
    if app.player.date == Local::now().date_naive() {
        let x = x_of(Local::now().num_seconds_from_midnight() as f64);
        inner.line_segment([pos2(x, bar.top()), pos2(x, bar.bottom())], Stroke::new(1.0, p.ok.gamma_multiply(0.7)));
    }
    // cabeça de reprodução (ou a posição arrastada)
    if let Some(s) = app.player.scrub.or_else(|| app.day_pos()) {
        let x = x_of(s);
        if (bar.left() - 1.0..=bar.right() + 1.0).contains(&x) {
            painter.line_segment([pos2(x, bar.top() - 3.0), pos2(x, bar.bottom() + 3.0)], Stroke::new(2.0, Color32::WHITE));
            painter.circle_filled(pos2(x, bar.top() - 3.0), 4.0, Color32::WHITE);
        }
    }

    // arrastar mostra a prévia; soltar reproduz a partir dali
    if resp.dragged() {
        if let Some(pp) = resp.interact_pointer_pos() {
            let s = s_of(pp.x);
            app.player.scrub = Some(s);
            app.want_thumb(s);
            egui::Area::new(egui::Id::new("scrub_thumb"))
                .order(egui::Order::Tooltip)
                .pivot(Align2::CENTER_BOTTOM)
                .fixed_pos(pos2(pp.x.clamp(rect.left() + 128.0, rect.right() - 128.0), rect.top() - 50.0))
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        if let Some((_, t)) = &app.player.thumb {
                            ui.image((t.id(), t.size_vec2()));
                        }
                        ui.label(hms(s));
                    });
                });
        }
    } else if let Some(hp) = resp.hover_pos() {
        painter.line_segment([pos2(hp.x, bar.top()), pos2(hp.x, bar.bottom())], Stroke::new(1.0, p.text.gamma_multiply(0.5)));
        resp.clone().on_hover_text(format!("{}\n{}", hms(s_of(hp.x)), tr("Role para aproximar · arraste para ver a prévia")));
    }
    if resp.drag_stopped() {
        if let Some(s) = app.player.scrub.take() {
            app.seek_day(ctx, s);
        }
    } else if resp.clicked() {
        if let Some(pp) = resp.interact_pointer_pos() {
            app.seek_day(ctx, s_of(pp.x));
        }
    }
}

// ================================================================== dispositivos

pub fn devices(app: &mut App, ctx: &egui::Context) {
    let p = app.pal;
    if app.form.is_some() {
        egui::SidePanel::right("dev_form")
            .exact_width(380.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::same(18)).stroke(Stroke::new(1.0, p.border)))
            .show(ctx, |ui| device_form(app, ui));
    }
    egui::CentralPanel::default().frame(page_frame(app)).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Dispositivos")).font(semi(22.0)));
            ui.label(RichText::new(trf("{} cadastrados", &[&app.cfg.devices.len()])).color(p.dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let b = egui::Button::new(RichText::new(tr("+  Adicionar")).color(Color32::WHITE)).fill(p.accent).min_size(vec2(0.0, 32.0));
                if ui.add(b).clicked() {
                    app.form = Some(Device::default());
                    app.form_is_new = true;
                    app.form_test = None;
                }
                let lbl = if app.discovering { tr("Procurando…") } else { tr("🔍  Procurar na rede") };
                if ui.add_enabled(!app.discovering, egui::Button::new(lbl).min_size(vec2(0.0, 32.0))).clicked() {
                    app.start_discovery();
                }
            });
        });
        ui.add_space(12.0);

        if let Some(found) = app.found.clone() {
            card(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(trf("Encontradas na rede: {}", &[&found.len()])).font(semi(15.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("✖").clicked() {
                            app.found = None;
                        }
                    });
                });
                if found.is_empty() {
                    ui.label(RichText::new(tr("Nenhuma câmera ONVIF respondeu. Verifique se estão na mesma rede e com ONVIF ativo.")).color(p.dim));
                }
                for f in &found {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&f.ip).monospace());
                        ui.label(RichText::new(trf("porta {}", &[&f.port])).color(p.dim));
                        ui.label(&f.name);
                        let exists = app.cfg.devices.iter().any(|d| d.host == f.ip);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if exists {
                                ui.label(RichText::new(tr("já cadastrada")).color(p.dim));
                            } else if ui.button(tr("Adicionar")).clicked() {
                                app.form = Some(Device {
                                    name: f.name.clone(),
                                    host: f.ip.clone(),
                                    onvif_port: f.port,
                                    ..Default::default()
                                });
                                app.form_is_new = true;
                                app.form_test = None;
                            }
                        });
                    });
                }
            });
            ui.add_space(12.0);
        }

        if let Some(id) = app.confirm_delete {
            let name = app.cfg.device(id).map(|d| d.name.clone()).unwrap_or_default();
            card(&p).fill(p.bad.gamma_multiply(0.12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(trf("Remover \"{}\"? As gravações já feitas continuam na pasta.", &[&name])));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(tr("Cancelar")).clicked() {
                            app.confirm_delete = None;
                        }
                        if ui.add(egui::Button::new(RichText::new(tr("Remover")).color(Color32::WHITE)).fill(p.bad)).clicked() {
                            app.remove_device(id);
                            app.confirm_delete = None;
                            if app.form.as_ref().map(|f| f.id == id).unwrap_or(false) {
                                app.form = None;
                            }
                        }
                    });
                });
            });
            ui.add_space(12.0);
        }

        let devs = app.cfg.devices.clone();
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            for d in &devs {
                let st = (1..=d.channels.max(1)).filter_map(|ch| app.cam_status(ChannelRef { device: d.id, ch })).collect::<Vec<_>>();
                let live = st.iter().filter(|s| **s == crate::video::Status::Live).count();
                let err = st.iter().find_map(|s| if let crate::video::Status::Error(e) = s { Some(e.clone()) } else { None });
                let editing = app.form.as_ref().map(|f| f.id == d.id && !app.form_is_new).unwrap_or(false);
                let fr = card(&p);
                let fr = if editing { fr.stroke(Stroke::new(1.5, p.accent)) } else { fr };
                fr.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                        ui.painter().rect_filled(r, 10.0, p.accent.gamma_multiply(0.18));
                        let icon = if d.kind == DeviceKind::Demo { "🎬" } else if d.channels > 1 { "🖴" } else { "📷" };
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, icon, FontId::proportional(18.0), p.accent);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&d.name).font(semi(15.5)));
                            let addr = if d.kind == DeviceKind::Demo {
                                tr("Vídeo de demonstração (sem rede)").to_string()
                            } else {
                                trf("{}:{} · {} canal(is) · grupo {}", &[&d.host, &d.rtsp_port, &d.channels, &d.group])
                            };
                            ui.label(RichText::new(addr).color(p.dim).size(12.5));
                            if let Some(w) = crate::security::weak_password(d) {
                                ui.label(RichText::new(format!("⚠ {}", tr(w))).color(p.warn).size(12.0));
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("🗑").on_hover_text(tr("Remover")).clicked() {
                                app.confirm_delete = Some(d.id);
                            }
                            if ui.button(tr("✏  Editar")).clicked() {
                                app.form = Some(d.clone());
                                app.form_is_new = false;
                                app.form_test = None;
                            }
                            if d.kind == DeviceKind::Rtsp && ui.button("🕑").on_hover_text(tr("Acertar o relógio da câmera com o do PC")).clicked() {
                                let c = ChannelRef { device: d.id, ch: 1 };
                                app.ptz(c, crate::onvif::PtzCmd::SyncTime);
                            }
                            if ui.button(tr("▦  Abrir no mosaico")).clicked() {
                                app.open_device_in_grid(d.id);
                            }
                            ui.add_space(10.0);
                            let (txt, col) = if live > 0 {
                                (trf("● {} ao vivo", &[&live]), p.ok)
                            } else if let Some(e) = &err {
                                (format!("● {e}"), p.bad)
                            } else if !st.is_empty() {
                                (tr("● conectando").into(), p.warn)
                            } else {
                                (tr("○ fora do mosaico").into(), p.dim)
                            };
                            ui.add(egui::Label::new(RichText::new(txt).color(col).size(12.5)).truncate());
                        });
                    });
                });
                ui.add_space(8.0);
            }
            ui.add_space(8.0);
            card(&p).fill(p.accent.gamma_multiply(0.07)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(tr("Como conectar câmeras iCSee / XMEye")).font(semi(15.0)));
                ui.add_space(4.0);
                for line in [
                    tr("1. A câmera e o computador precisam estar na mesma rede (Wi-Fi ou cabo)."),
                    tr("2. Descubra o IP da câmera no app do celular ou com \"Procurar na rede\"."),
                    tr("3. Use o usuário (normalmente admin) e a senha da câmera; porta RTSP 554, ONVIF 8899."),
                    tr("4. Em \"Marca / modelo de endereço\" escolha iCSee / XMEye e clique em Testar conexão."),
                    tr("Gravadores (NVR/DVR): informe o número de canais — cada canal vira uma câmera na lista."),
                ] {
                    ui.label(RichText::new(line).color(p.dim).size(13.0));
                }
            });
            if devs.is_empty() {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(tr("Nenhum dispositivo")).font(semi(18.0)));
                    ui.label(RichText::new(tr("Adicione uma câmera IP ou gravador (NVR/DVR) pelo endereço IP, ou procure na rede.")).color(p.dim));
                });
            }
        });
    });
}

fn field(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(tr(label)).size(12.5).color(ui.visuals().weak_text_color()));
}

fn device_form(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let Some(mut d) = app.form.clone() else { return };
    let mut close = false;
    let mut save = false;
    let mut test = false;
    let mut fill = false;
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        ui.label(RichText::new(if app.form_is_new { tr("Novo dispositivo") } else { tr("Editar dispositivo") }).font(semi(18.0)));
        ui.add_space(10.0);
        let w = ui.available_width();
        field(ui, "Nome");
        ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(w));
        field(ui, "Grupo");
        ui.add(egui::TextEdit::singleline(&mut d.group).desired_width(w).hint_text(tr("ex.: Casa, Loja")));
        field(ui, "Tipo");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut d.kind, DeviceKind::Rtsp, tr("Câmera / gravador IP"));
            ui.selectable_value(&mut d.kind, DeviceKind::Demo, tr("Demonstração"));
        });
        if d.kind == DeviceKind::Rtsp {
            ui.add_space(4.0);
            field(ui, "Endereço IP ou nome");
            ui.add(egui::TextEdit::singleline(&mut d.host).desired_width(w).hint_text("192.168.1.10"));
            egui::Grid::new("ports").num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
                field(ui, "Porta RTSP");
                field(ui, "Porta ONVIF");
                field(ui, "Canais");
                ui.end_row();
                ui.add(egui::DragValue::new(&mut d.rtsp_port).range(1..=65535));
                ui.add(egui::DragValue::new(&mut d.onvif_port).range(1..=65535));
                ui.add(egui::DragValue::new(&mut d.channels).range(1..=64));
                ui.end_row();
            });
            field(ui, "Usuário");
            ui.add(egui::TextEdit::singleline(&mut d.user).desired_width(w));
            field(ui, "Senha");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut d.password).password(!app.form_show_pass).desired_width(w - 44.0));
                if ui.button(if app.form_show_pass { "🙈" } else { "👁" }).clicked() {
                    app.form_show_pass = !app.form_show_pass;
                }
            });
            if let Some(w) = crate::security::weak_password(&d) {
                ui.label(RichText::new(format!("⚠ {}", tr(w))).color(p.warn).size(12.0));
            }
            ui.add_space(4.0);
            field(ui, "Marca / modelo de endereço");
            let cur = RTSP_PRESETS.iter().find(|x| x.1 == d.path_template).map(|x| x.0).unwrap_or(tr("Personalizado"));
            egui::ComboBox::from_id_salt("preset").width(w).selected_text(cur).show_ui(ui, |ui| {
                for (n, t) in RTSP_PRESETS {
                    if ui.selectable_label(d.path_template == *t, *n).clicked() {
                        d.path_template = t.to_string();
                        d.paths.clear();
                    }
                }
            });
            if ui.add(egui::TextEdit::singleline(&mut d.path_template).desired_width(w).font(egui::TextStyle::Monospace)).changed() {
                d.paths.clear();
            }
            ui.horizontal(|ui| {
                let b = egui::Button::new(tr("Preencher pela câmera (ONVIF)"));
                if ui.add_enabled(!app.testing, b).clicked() {
                    fill = true;
                }
                if !d.paths.is_empty() {
                    ui.label(RichText::new(tr("usando o endereço da câmera")).size(11.5).color(p.ok));
                }
            });
            ui.label(
                RichText::new(tr("Marcadores: {user} {pass} {ch} {stream} (0 principal, 1 secundário)"))
                    .size(11.5)
                    .color(p.dim),
            );
            let mut preview = d.clone();
            if !preview.password.is_empty() {
                preview.password = "••••".into();
            }
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(preview.rtsp_url(1, true)).monospace().size(11.5).color(p.dim)).wrap());
        } else {
            field(ui, "Canais");
            ui.add(egui::DragValue::new(&mut d.channels).range(1..=16));
        }
        ui.add_space(8.0);
        let n = d.channels.max(1);
        egui::CollapsingHeader::new(RichText::new(trf("Ajustes por canal ({})", &[&n])).size(13.5))
            .id_salt("chan_cfg")
            .default_open(n <= 4)
            .show(ui, |ui| {
                egui::Grid::new("chan_grid").num_columns(5).spacing([6.0, 4.0]).show(ui, |ui| {
                    for h in ["", tr("Nome"), tr("Girar"), tr("Esp."), tr("Qualidade")] {
                        ui.label(RichText::new(h).size(11.5).color(p.dim));
                    }
                    ui.end_row();
                    for ch in 1..=n {
                        let mut auto = d.clone();
                        auto.chans.clear();
                        let hint = auto.channel_name(ch);
                        let c = d.chan_mut(ch);
                        ui.label(RichText::new(ch.to_string()).color(p.dim));
                        ui.add(egui::TextEdit::singleline(&mut c.name).hint_text(hint).desired_width(130.0));
                        if ui.button(format!("{}°", c.rotate as u32 * 90)).on_hover_text(tr("Clique para girar 90°")).clicked() {
                            c.rotate = (c.rotate + 1) % 4;
                        }
                        ui.checkbox(&mut c.mirror, "");
                        let q = [tr("Auto"), tr("Alta"), tr("Leve")];
                        egui::ComboBox::from_id_salt(("q", ch)).width(64.0).selected_text(q[c.quality.min(2) as usize]).show_ui(ui, |ui| {
                            for (v, l) in q.iter().enumerate() {
                                ui.selectable_value(&mut c.quality, v as u8, *l);
                            }
                        });
                        ui.end_row();
                    }
                });
            });
        if d.kind == DeviceKind::Rtsp {
            let mut all = (1..=n).all(|ch| d.chan(ch).scheduled);
            if ui.checkbox(&mut all, tr("Gravar nos horários da agenda (definida em Configurações)")).changed() {
                for ch in 1..=n {
                    d.chan_mut(ch).scheduled = all;
                }
            }
        }
        d.chans.truncate(n as usize);
        while d.chans.last().map(|c| *c == crate::config::ChanCfg::default()).unwrap_or(false) {
            d.chans.pop();
        }
        ui.add_space(12.0);
        if d.kind == DeviceKind::Rtsp {
            ui.horizontal(|ui| {
                if ui.add_enabled(!app.testing, egui::Button::new(if app.testing { tr("Testando…") } else { tr("🔌  Testar conexão") })).clicked() {
                    test = true;
                }
                if app.testing {
                    ui.spinner();
                }
            });
            match &app.form_test {
                Some(Ok(s)) => {
                    ui.label(RichText::new(trf("✔ Conectou: {}", &[&s])).color(p.ok));
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("✖ {e}")).color(p.bad));
                }
                None => {}
            }
        }
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let b = egui::Button::new(RichText::new(tr("Salvar")).color(Color32::WHITE)).fill(p.accent).min_size(vec2(110.0, 32.0));
            if ui.add(b).clicked() {
                save = true;
            }
            if ui.add(egui::Button::new(tr("Cancelar")).min_size(vec2(90.0, 32.0))).clicked() {
                close = true;
            }
        });
    });
    if test {
        app.start_test(&d);
    }
    if fill {
        // o resultado é aplicado ao formulário quando a câmera responder
        app.start_onvif_fill(&d);
    }
    if save {
        d.name = d.name.trim().to_string();
        if d.name.is_empty() {
            d.name = d.host.clone();
        }
        d.channels = d.channels.max(1);
        if app.form_is_new {
            d.id = app.cfg.next_id;
            app.cfg.next_id += 1;
            let name = d.name.clone();
            let id = d.id;
            app.cfg.devices.push(d);
            app.log(EvKind::System, None, trf("Dispositivo adicionado: {}", &[&name]));
            // coloca no mosaico automaticamente se houver espaço
            let n = app.tile_count();
            if let Some(i) = (0..n).find(|i| app.cfg.tiles[*i].is_none()) {
                app.cfg.tiles[i] = Some(ChannelRef { device: id, ch: 1 });
            }
        } else if let Some(slot) = app.cfg.devices.iter_mut().find(|x| x.id == d.id) {
            *slot = d;
        }
        app.form = None;
        app.mark_dirty();
        app.toast(tr("Dispositivo salvo"));
        return;
    }
    if close {
        app.form = None;
    } else {
        app.form = Some(d);
    }
}

// ================================================================== eventos

pub fn events(app: &mut App, ctx: &egui::Context) {
    let p = app.pal;
    app.unseen_events = 0;
    egui::CentralPanel::default().frame(page_frame(app)).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Eventos")).font(semi(22.0)));
            ui.label(RichText::new(trf("{} registrados", &[&app.events.len()])).color(p.dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(tr("🗑  Limpar lista")).clicked() {
                    app.events.clear();
                }
                if ui.button(tr("📁  Abrir registro")).clicked() {
                    let d = app.cfg.record_dir.clone();
                    app.open_folder(&d);
                }
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let kinds = [None, Some(EvKind::Motion), Some(EvKind::Connection), Some(EvKind::Record), Some(EvKind::Snapshot), Some(EvKind::Noise), Some(EvKind::Ptz), Some(EvKind::System)];
            for k in kinds {
                let label = k.map(|k| k.label()).unwrap_or(tr("Todos"));
                let n = app.events.iter().filter(|e| k.map(|k| e.kind == k).unwrap_or(true)).count();
                if ui.selectable_label(app.ev_filter == k, format!("{label}  {n}")).clicked() {
                    app.ev_filter = k;
                }
            }
        });
        ui.add_space(10.0);
        let mut goto: Option<(ChannelRef, chrono::DateTime<Local>)> = None;
        card(&p).inner_margin(Margin::same(0)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(ui.available_height());
            let rows: Vec<usize> = app
                .events
                .iter()
                .enumerate()
                .filter(|(_, e)| app.ev_filter.map(|k| e.kind == k).unwrap_or(true))
                .map(|(i, _)| i)
                .collect();
            if rows.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| ui.label(RichText::new(tr("Nada por aqui ainda")).color(p.dim)));
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show_rows(ui, 34.0, rows.len(), |ui, range| {
                for ri in range {
                    let e = &app.events[rows[ri]];
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                    let painter = ui.painter();
                    if resp.hovered() {
                        painter.rect_filled(rect, 0.0, p.panel);
                    } else if ri % 2 == 1 {
                        painter.rect_filled(rect, 0.0, p.bg.gamma_multiply(0.25));
                    }
                    let y = rect.center().y;
                    painter.circle_filled(pos2(rect.left() + 18.0, y), 4.5, e.kind.color(&p));
                    painter.text(pos2(rect.left() + 34.0, y), Align2::LEFT_CENTER, e.time.format("%d/%m %H:%M:%S").to_string(), FontId::monospace(12.5), p.dim);
                    painter.text(pos2(rect.left() + 170.0, y), Align2::LEFT_CENTER, e.kind.label(), semi(13.0), e.kind.color(&p));
                    painter.text(pos2(rect.left() + 270.0, y), Align2::LEFT_CENTER, &e.source, FontId::proportional(13.5), p.text);
                    painter.text(pos2(rect.left() + 500.0, y), Align2::LEFT_CENTER, &e.text, FontId::proportional(13.5), p.dim.gamma_multiply(1.25));
                    if e.kind == EvKind::Motion {
                        if let Some(c) = e.cam {
                            if resp.hovered() {
                                painter.text(pos2(rect.right() - 14.0, y), Align2::RIGHT_CENTER, tr("ver gravação ▸"), FontId::proportional(12.5), p.accent);
                            }
                            if resp.clicked() {
                                goto = Some((c, e.time));
                            }
                        }
                    }
                }
            });
        });
        if let Some((c, t)) = goto {
            app.player.cam = Some(c);
            app.player.date = t.date_naive();
            app.tab = Tab::Playback;
            app.scan_recordings();
            let s = t.num_seconds_from_midnight() as f64 - 5.0;
            app.seek_day(ctx, s.max(0.0));
        }
    });
}

// ================================================================== configurações

/// Agenda, limite de disco e espaço usado por câmera.
fn alert_settings(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    section_title(ui, &p, tr("Avisos por Telegram e e-mail"));
    ui.add_space(4.0);
    ui.label(
        RichText::new(tr("Movimento e barulho enviam a foto da cena para fora deste PC, pelo serviço escolhido. No máximo um aviso por câmera por minuto."))
            .size(12.0)
            .color(p.dim),
    );
    let a = &mut app.cfg.alerts;
    let line = |ui: &mut Ui, label: &str, v: &mut String, secret: bool| {
        ui.horizontal(|ui| {
            ui.label(label);
            ui.add(egui::TextEdit::singleline(v).password(secret).desired_width(f32::INFINITY));
        });
    };
    ui.checkbox(&mut a.telegram, "Telegram");
    if a.telegram {
        line(ui, tr("Token do bot"), &mut a.telegram_token, true);
        line(ui, tr("ID da conversa"), &mut a.telegram_chat, false);
    }
    ui.checkbox(&mut a.email, tr("E-mail"));
    if a.email {
        line(ui, tr("Servidor SMTP"), &mut a.smtp_host, false);
        ui.horizontal(|ui| {
            ui.label(tr("Porta"));
            ui.add(egui::DragValue::new(&mut a.smtp_port).range(1..=65535));
        });
        line(ui, tr("Usuário (e-mail)"), &mut a.smtp_user, false);
        line(ui, tr("Senha"), &mut a.smtp_pass, true);
        line(ui, tr("Enviar para"), &mut a.email_to, false);
    }
    if ui.add_enabled(a.any(), egui::Button::new(tr("Enviar aviso de teste"))).clicked() {
        let (cfg, tx) = (a.clone(), app.bg_tx.clone());
        std::thread::spawn(move || {
            let r = crate::alerts::send(&cfg, "VMS Lite", tr("Aviso de teste"), None);
            let _ = tx.send(crate::app::Bg::Alert(r, true));
        });
    }
}

fn diag_settings(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    section_title(ui, &p, tr("Diagnóstico"));
    ui.add_space(4.0);
    ui.checkbox(&mut app.cfg.diag_log, tr("Gravar log de diagnóstico (para suporte)"));
    ui.label(RichText::new(tr("Senhas são removidas. O arquivo pode conter nomes e endereços das câmeras.")).size(12.0).color(p.dim));
    if ui.button(tr("Abrir a pasta do log")).clicked() {
        if let Some(dir) = crate::diag::path().parent() {
            app.open_folder(dir);
        }
    }
}

fn storage_settings(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    section_title(ui, &p, tr("Agenda de gravação"));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        for (i, d) in ["Seg", "Ter", "Qua", "Qui", "Sex", "Sáb", "Dom"].iter().enumerate() {
            ui.toggle_value(&mut app.cfg.schedule.days[i], tr(d));
        }
    });
    ui.horizontal(|ui| {
        let time = |ui: &mut Ui, v: &mut u16| {
            let drag = egui::DragValue::new(v)
                .range(0..=1439)
                .speed(5)
                .custom_formatter(|m, _| format!("{:02}:{:02}", m as u32 / 60, m as u32 % 60))
                .custom_parser(|s| {
                    let (h, m) = s.split_once(':').unwrap_or((s, "0"));
                    Some((h.trim().parse::<u32>().ok()? * 60 + m.trim().parse::<u32>().ok()?) as f64)
                });
            ui.add(drag);
        };
        ui.label(tr("Das"));
        time(ui, &mut app.cfg.schedule.from);
        ui.label(tr("às"));
        time(ui, &mut app.cfg.schedule.to);
    });
    ui.label(RichText::new(tr("Marque as câmeras no cadastro de cada dispositivo. Início igual ao fim = dia inteiro.")).size(12.0).color(p.dim));
    ui.add_space(10.0);
    section_title(ui, &p, tr("Espaço em disco"));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(tr("Apagar gravações com mais de"));
        ui.add(egui::DragValue::new(&mut app.cfg.max_days).range(0..=3650).suffix(format!(" {}", tr("dias"))));
    });
    ui.horizontal(|ui| {
        ui.label(tr("Tamanho máximo das gravações"));
        ui.add(egui::DragValue::new(&mut app.cfg.max_gb).range(0..=100_000).suffix(" GB"));
    });
    ui.label(RichText::new(tr("0 = sem limite. As mais antigas são apagadas de forma definitiva.")).size(12.0).color(p.dim));
    let total: u64 = app.disk_usage.values().sum();
    ui.horizontal(|ui| {
        ui.label(trf("Em uso: {}", &[&crate::storage::human_size(total)]));
        if ui.small_button("⟳").clicked() {
            app.storage_next = Instant::now();
        }
    });
    for c in app.cfg.all_channels() {
        if let Some(b) = app.disk_usage.get(&format!("cam{}_{}", c.device, c.ch)) {
            ui.label(RichText::new(format!("{}: {}", app.cfg.channel_name(c), crate::storage::human_size(*b))).size(12.0).color(p.dim));
        }
    }
}

pub fn settings(app: &mut App, ctx: &egui::Context) {
    let p = app.pal;
    egui::CentralPanel::default().frame(page_frame(app)).show(ctx, |ui| {
        ui.label(RichText::new(tr("Configurações")).font(semi(22.0)));
        ui.add_space(12.0);
        // (comparar os campos: as senhas cifradas mudam a cada serialização)
        let before = app.cfg.clone();
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let full = ui.available_width();
            let col_w = ((full - 16.0) / 2.0).max(360.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, &p, tr("Aparência"));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut app.cfg.dark, true, tr("🌙  Escuro"));
                            ui.selectable_value(&mut app.cfg.dark, false, tr("☀  Claro"));
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(tr("Idioma"));
                            for (code, name) in crate::i18n::LANGS {
                                if ui.selectable_label(app.cfg.lang == code, name).clicked() && app.cfg.lang != code {
                                    app.cfg.lang = code.to_string();
                                    crate::i18n::set(code);
                                    app.mark_dirty();
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(tr("Cor de destaque"));
                            for (i, (name, c)) in ACCENTS.iter().enumerate() {
                                let col = Color32::from_rgb(c[0], c[1], c[2]);
                                let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                                ui.painter().circle_filled(r.center(), 10.0, col);
                                if app.cfg.accent == i {
                                    ui.painter().circle_stroke(r.center(), 12.0, Stroke::new(2.0, p.text));
                                }
                                if resp.on_hover_text(tr(name)).clicked() {
                                    app.cfg.accent = i;
                                }
                            }
                        });
                    });
                    ui.add_space(12.0);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, &p, tr("Imagem e desempenho"));
                        ui.add_space(4.0);
                        ui.checkbox(&mut app.cfg.best_quality, tr("Sempre abrir as câmeras na melhor resolução (fluxo principal)"));
                        ui.add_enabled_ui(!app.cfg.best_quality, |ui| {
                            ui.checkbox(&mut app.cfg.auto_substream, tr("Mosaico usa o fluxo leve; tela única usa alta qualidade"));
                        });
                        ui.horizontal(|ui| {
                            ui.label(tr("Resolução do fluxo principal"));
                            let cur = MAX_HEIGHTS.iter().find(|(h, _)| *h == app.cfg.max_height).map(|x| tr(x.1)).unwrap_or(tr("Nativa"));
                            egui::ComboBox::from_id_salt("max_h").selected_text(cur).show_ui(ui, |ui| {
                                for (h, n) in MAX_HEIGHTS {
                                    ui.selectable_value(&mut app.cfg.max_height, *h, tr(n));
                                }
                            });
                        });
                        ui.label(
                            RichText::new(tr("Nativa = a imagem exatamente como a câmera envia (ideal para zoom digital). Com muitas câmeras abertas, um limite alivia o processador."))
                                .size(12.0)
                                .color(p.dim),
                        );
                        ui.checkbox(&mut app.cfg.adaptive_res, tr("Resolução adaptativa: com 6 telas ou mais, cada tela recebe só a resolução que cabe nela"));
                        ui.checkbox(&mut app.cfg.hwaccel, tr("Usar a placa de vídeo para decodificar (recomendado)"));
                        ui.checkbox(&mut app.cfg.fill_tiles, tr("Preencher as telas do mosaico (corta um pouco as bordas)"));
                        ui.horizontal(|ui| {
                            ui.label(tr("Limite de quadros no mosaico"));
                            ui.add(egui::Slider::new(&mut app.cfg.grid_fps, 0..=30).suffix(format!(" {}", tr("qps"))));
                        });
                        ui.label(RichText::new(tr("Vale para o fluxo leve. 0 = sem limite. Valores menores economizam processador.")).size(12.0).color(p.dim));
                    });
                    ui.add_space(12.0);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, &p, tr("Som"));
                        ui.add_space(4.0);
                        ui.checkbox(&mut app.cfg.audio_auto, tr("Ligar o som automaticamente ao ampliar uma câmera"));
                        ui.checkbox(&mut app.cfg.audio_playback, tr("Tocar o som das gravações (até 2×)"));
                        ui.horizontal(|ui| {
                            ui.label(tr("Volume"));
                            let mut v = app.cfg.audio_volume * 100.0;
                            if ui.add(egui::Slider::new(&mut v, 0.0..=150.0).suffix("%").integer()).changed() {
                                app.cfg.audio_volume = v / 100.0;
                            }
                        });
                        let outputs = app.audio_outputs.get_or_insert_with(crate::audio::output_devices).clone();
                        ui.horizontal(|ui| {
                            ui.label(tr("Saída de som"));
                            let def = tr("Padrão do Windows");
                            let cur = if app.cfg.audio_device.is_empty() { def.to_string() } else { app.cfg.audio_device.clone() };
                            egui::ComboBox::from_id_salt("audio_out").width(220.0).selected_text(cur).show_ui(ui, |ui| {
                                ui.selectable_value(&mut app.cfg.audio_device, String::new(), def);
                                for o in &outputs {
                                    ui.selectable_value(&mut app.cfg.audio_device, o.clone(), o);
                                }
                            });
                            if ui.button("⟳").clicked() {
                                app.audio_outputs = None;
                            }
                        });
                        ui.checkbox(&mut app.cfg.shared_audio, tr("Trazer vídeo e som pela mesma conexão (recomendado)"));
                        ui.add_enabled_ui(app.cfg.shared_audio, |ui| {
                            ui.checkbox(&mut app.cfg.noise_alert, tr("Avisar quando houver barulho alto nas câmeras abertas"));
                            ui.add_enabled_ui(app.cfg.noise_alert, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(tr("Disparar acima de"));
                                    let mut v = app.cfg.noise_threshold * 100.0;
                                    if ui.add(egui::Slider::new(&mut v, 5.0..=100.0).suffix("%").integer()).changed() {
                                        app.cfg.noise_threshold = v / 100.0;
                                    }
                                });
                            });
                        });
                        ui.label(
                            RichText::new(tr("Só uma câmera toca por vez. No Ao vivo use o ícone 🔊 da tela, o botão Som ou a tecla M."))
                                .size(12.0)
                                .color(p.dim),
                        );
                    });
                    ui.add_space(12.0);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, &p, tr("Detecção de movimento"));
                        ui.add_space(4.0);
                        ui.checkbox(&mut app.cfg.motion_enabled, tr("Detectar movimento nas câmeras abertas"));
                        ui.checkbox(&mut app.cfg.notify, tr("Notificação do Windows com foto (movimento e barulho)"));
                        ui.add_enabled_ui(app.cfg.motion_enabled, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(tr("Sensibilidade"));
                                ui.add(egui::Slider::new(&mut app.cfg.motion_sensitivity, 0.05..=1.0).show_value(false));
                            });
                            ui.label(RichText::new(tr("Zonas e sensibilidade por câmera: clique direito na tela do Ao vivo.")).size(12.0).color(p.dim));
                            ui.checkbox(&mut app.cfg.motion_record, tr("Gravar automaticamente ao detectar movimento"));
                            ui.horizontal(|ui| {
                                ui.label(tr("Gravar por"));
                                ui.add(egui::DragValue::new(&mut app.cfg.motion_record_secs).range(5..=600).suffix(" s"));
                                ui.label(tr("após o último movimento"));
                            });
                            ui.add_enabled_ui(app.cfg.motion_record, |ui| {
                                ui.checkbox(&mut app.cfg.motion_in_schedule, tr("Só nos horários da agenda"));
                                ui.horizontal(|ui| {
                                    ui.label(tr("Guardar antes do movimento"));
                                    ui.add(egui::DragValue::new(&mut app.cfg.prerecord_secs).range(0..=30).suffix(" s"));
                                });
                                if app.cfg.prerecord_secs > 0 {
                                    ui.label(RichText::new(tr("A pré-gravação usa uma conexão contínua a mais por câmera aberta.")).size(12.0).color(p.dim));
                                }
                            });
                        });
                    });
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, &p, tr("Gravações e fotos"));
                        ui.add_space(4.0);
                        ui.label(tr("Pasta das gravações"));
                        let mut rd = app.cfg.record_dir.to_string_lossy().into_owned();
                        ui.horizontal(|ui| {
                            if ui.add(egui::TextEdit::singleline(&mut rd).desired_width(ui.available_width() - 70.0)).changed() {
                                app.cfg.record_dir = rd.clone().into();
                            }
                            if ui.button(tr("Abrir")).clicked() {
                                app.open_folder(&app.cfg.record_dir);
                            }
                        });
                        ui.label(tr("Pasta das fotos"));
                        let mut sd = app.cfg.snapshot_dir.to_string_lossy().into_owned();
                        ui.horizontal(|ui| {
                            if ui.add(egui::TextEdit::singleline(&mut sd).desired_width(ui.available_width() - 70.0)).changed() {
                                app.cfg.snapshot_dir = sd.clone().into();
                            }
                            if ui.button(tr("Abrir")).clicked() {
                                app.open_folder(&app.cfg.snapshot_dir);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(tr("Dividir arquivos a cada"));
                            ui.add(egui::DragValue::new(&mut app.cfg.segment_minutes).range(1..=120).suffix(" min"));
                        });
                        ui.label(RichText::new(tr("A gravação copia o vídeo da câmera sem recomprimir — quase não usa processador.")).size(12.0).color(p.dim));
                    });
                    ui.add_space(12.0);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        storage_settings(app, ui);
                    });
                    ui.add_space(12.0);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        alert_settings(app, ui);
                    });
                    ui.add_space(12.0);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, &p, tr("Segurança"));
                        ui.add_space(4.0);
                        crate::lock::settings(app, ui);
                    });
                    ui.add_space(12.0);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, &p, tr("Ronda automática"));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(tr("Trocar câmeras a cada"));
                            ui.add(egui::DragValue::new(&mut app.cfg.tour_seconds).range(3..=600).suffix(" s"));
                        });
                    });
                    ui.add_space(12.0);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_title(ui, &p, tr("Sistema"));
                        ui.add_space(4.0);
                        ui.label(tr("Programa de vídeo (ffmpeg)"));
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut app.cfg.ffmpeg).desired_width(ui.available_width() - 92.0));
                            if ui.button(tr("Verificar")).clicked() {
                                app.ffmpeg_info = None;
                                app.check_ffmpeg();
                            }
                        });
                        match &app.ffmpeg_info {
                            Some(Ok(s)) => {
                                ui.label(RichText::new(format!("✔ {s}")).color(p.ok).size(12.5));
                            }
                            Some(Err(e)) => {
                                ui.label(RichText::new(format!("✖ ffmpeg {e}")).color(p.bad).size(12.5));
                            }
                            None => {}
                        }
                        ui.add_space(6.0);
                        ui.add_space(4.0);
                        ui.checkbox(&mut app.cfg.tray, tr("Ao fechar a janela, continuar na bandeja (segue gravando)"));
                        let mut auto = app.cfg.autostart;
                        if ui.checkbox(&mut auto, tr("Iniciar com o Windows (minimizado na bandeja)")).changed() {
                            match crate::tray::set_autostart(auto) {
                                Ok(()) => app.cfg.autostart = auto,
                                Err(e) => app.toast(trf("Não foi possível alterar o início automático: {}", &[&e])),
                            }
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new(trf("Configuração salva em {}", &[&crate::config::Config::path().display()])).size(12.0).color(p.dim));
                        ui.label(RichText::new(trf("VMS Lite {} · local, sem nuvem", &[&env!("CARGO_PKG_VERSION")])).size(12.0).color(p.dim));
                    });
                    ui.add_space(12.0);
                    card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        diag_settings(app, ui);
                    });
                });
            });
        });
        if before != app.cfg {
            app.mark_dirty();
            // dá tempo de terminar de digitar antes de apagar qualquer coisa
            let limits = |c: &crate::config::Config| (c.max_days, c.max_gb, c.record_dir.clone());
            if limits(&before) != limits(&app.cfg) {
                app.storage_next = Instant::now() + Duration::from_secs(60);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_da_linha_do_tempo() {
        // aproxima mantendo o ponto sob o cursor no lugar
        let (s, w) = zoom_view(0.0, DAY, 43200.0, 0.5);
        assert_eq!((s, w), (21600.0, 43200.0));
        // não passa das bordas nem do mínimo
        assert_eq!(zoom_view(0.0, DAY, 100.0, 2.0), (0.0, DAY));
        assert_eq!(zoom_view(0.0, DAY, DAY, 0.0).1, MIN_SPAN);
        assert_eq!(tick_step(DAY), 10800.0);
        assert_eq!(tick_step(MIN_SPAN), 10.0);
    }
}
