//! Barra superior e página "Ao vivo" (árvore de câmeras, mosaico, PTZ).

mod side;
mod tree;
use side::right_panel;
use tree::{device_tree, drag_ghost};

use std::time::{Duration, Instant};

use chrono::Local;
use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui,
};

use crate::app::{layout_cells, layout_name, App, DZoom, Tab, LAYOUTS, ZOOM_MAX};
use crate::audio::AudioStatus;
use crate::config::{ChannelRef, DeviceKind};
use crate::onvif::PtzCmd;
use crate::theme::{semi, Pal};
use crate::video::Status;
use crate::i18n::{tr, trf};

pub fn card(p: &Pal) -> egui::Frame {
    egui::Frame::new()
        .fill(p.panel2)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
}

pub fn section_title(ui: &mut Ui, p: &Pal, s: &str) {
    ui.label(RichText::new(tr(s).to_uppercase()).size(11.0).color(p.dim).strong());
}

pub fn status_color(p: &Pal, s: Option<&Status>) -> Color32 {
    match s {
        Some(Status::Live) => p.ok,
        Some(Status::Connecting) => p.warn,
        Some(Status::Error(_)) => p.bad,
        _ => p.dim.gamma_multiply(0.6),
    }
}

fn logo(ui: &mut Ui, p: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(r, 8.0, p.accent);
    let c = r.center();
    painter.circle_stroke(c, 7.5, Stroke::new(2.2, Color32::WHITE));
    painter.circle_filled(c, 3.2, Color32::WHITE);
    painter.circle_filled(c + vec2(8.0, -8.0), 2.0, Color32::from_rgb(255, 90, 90));
}

pub fn top_bar(app: &mut App, ctx: &egui::Context) {
    if app.immersive {
        return;
    }
    let p = app.pal;
    egui::TopBottomPanel::top("top")
        .exact_height(54.0)
        .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(14, 0)).stroke(Stroke::new(1.0, p.border)))
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                logo(ui, &p);
                ui.add_space(4.0);
                ui.label(RichText::new(tr("VMS Lite")).font(semi(18.0)).color(p.text));
                ui.add_space(22.0);
                let tabs = [
                    (Tab::Live, tr("Ao vivo")),
                    (Tab::Playback, tr("Reprodução")),
                    (Tab::Devices, tr("Dispositivos")),
                    (Tab::Events, tr("Eventos")),
                    (Tab::Settings, tr("Configurações")),
                ];
                for (t, label) in tabs {
                    let sel = app.tab == t;
                    let badge = if t == Tab::Events && app.unseen_events > 0 { Some(app.unseen_events) } else { None };
                    if tab_button(ui, &p, label, sel, badge).clicked() {
                        app.tab = t;
                        if t == Tab::Events {
                            app.unseen_events = 0;
                        }
                        if t == Tab::Devices && app.form.is_none() {
                            app.confirm_delete = None;
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let now = Local::now();
                    ui.label(RichText::new(now.format("%H:%M:%S").to_string()).font(semi(16.0)).color(p.text));
                    ui.label(RichText::new(now.format("%d/%m/%Y").to_string()).color(p.dim));
                    ui.add_space(10.0);
                    let rec = app.recording_count();
                    if rec > 0 {
                        pill(ui, &trf("● {} gravando", &[&rec]), p.bad);
                    }
                    let live = app
                        .streams
                        .values()
                        .filter(|s| s.handle.shared.inner.lock().map(|i| i.status == Status::Live).unwrap_or(false))
                        .count();
                    let fps: f32 = app.streams.values().map(|s| s.handle.shared.inner.lock().map(|i| i.fps).unwrap_or(0.0)).sum();
                    let cpu = app.total_cpu();
                    let r = pill(ui, &trf("{} ao vivo · {} qps · CPU {}%", &[&live, &format!("{fps:.0}"), &format!("{cpu:.0}")]), if live > 0 { p.ok } else { p.dim })
                        .on_hover_text(tr("Desempenho: CPU e memória por câmera"));
                    if r.clicked() {
                        app.show_perf = !app.show_perf;
                    }
                    if ui.add(egui::Button::new(RichText::new("?").font(semi(14.0))).frame(false)).on_hover_text(tr("Atalhos e dicas (F1)")).clicked() {
                        app.show_help = !app.show_help;
                    }
                });
            });
        });
}

fn pill(ui: &mut Ui, text: &str, c: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(12.5), c);
    let (r, resp) = ui.allocate_exact_size(g.size() + vec2(20.0, 8.0), Sense::click());
    ui.painter().rect_filled(r, 12.0, c.gamma_multiply(if resp.hovered() { 0.28 } else { 0.16 }));
    ui.painter().galley(r.min + vec2(10.0, 4.0), g, c);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn tab_button(ui: &mut Ui, p: &Pal, label: &str, sel: bool, badge: Option<usize>) -> egui::Response {
    let font = semi(14.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, if sel { p.text } else { p.dim });
    let extra = if badge.is_some() { 22.0 } else { 0.0 };
    let size = vec2(galley.size().x + 26.0 + extra, 54.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    if resp.hovered() && !sel {
        painter.rect_filled(rect.shrink2(vec2(2.0, 11.0)), 7.0, p.panel2);
    }
    let text_pos = pos2(rect.left() + 13.0, rect.center().y - galley.size().y / 2.0);
    let col = if sel || resp.hovered() { p.text } else { p.dim };
    painter.galley(text_pos, galley, col);
    if sel {
        let r = Rect::from_min_max(pos2(rect.left() + 10.0, rect.bottom() - 3.0), pos2(rect.right() - 10.0, rect.bottom()));
        painter.rect_filled(r, 2.0, p.accent);
    }
    if let Some(n) = badge {
        let c = pos2(rect.right() - 18.0, rect.center().y);
        painter.circle_filled(c, 9.0, p.bad);
        painter.text(c, Align2::CENTER_CENTER, if n > 99 { "99+".into() } else { n.to_string() }, FontId::proportional(10.5), Color32::WHITE);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Payload ao arrastar uma tela do mosaico (para trocar de posição).
#[derive(Clone, Copy)]
struct TileDrag(usize);

/// Payload ao arrastar um dispositivo na lista (para reordenar).
#[derive(Clone, Copy)]
struct DeviceDrag(u32);

fn shortcuts(app: &mut App, ctx: &egui::Context) {
    if ctx.wants_keyboard_input() {
        return;
    }
    let (f2, plus, minus, zero, num, mute) = ctx.input(|i| {
        let keys = [
            egui::Key::Num1,
            egui::Key::Num2,
            egui::Key::Num3,
            egui::Key::Num4,
            egui::Key::Num5,
            egui::Key::Num6,
            egui::Key::Num7,
            egui::Key::Num8,
            egui::Key::Num9,
        ];
        let num = keys.iter().position(|k| i.modifiers.ctrl && i.key_pressed(*k));
        (
            i.key_pressed(egui::Key::F2),
            i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals),
            i.key_pressed(egui::Key::Minus),
            i.key_pressed(egui::Key::Num0) && !i.modifiers.ctrl,
            num,
            i.key_pressed(egui::Key::M),
        )
    });
    if mute {
        match (app.audio_want, app.tile_cam(app.selected)) {
            (Some(_), _) => {
                app.audio_want = None;
                app.audio_is_auto = false;
            }
            (None, Some(c)) => app.toggle_audio(c),
            _ => {}
        }
    }
    if f2 {
        app.cfg.show_tree = !app.cfg.show_tree;
        app.mark_dirty();
    }
    if let Some(k) = num {
        app.switch_view(k);
    }
    let i = app.selected;
    if let Some(c) = app.tile_cam(i) {
        if plus || minus {
            let mut dz = app.tile_zoom(i, Some(c)).unwrap_or(DZoom { cam: c, z: 1.0, c: pos2(0.5, 0.5) });
            dz.z = (dz.z * if plus { 1.25 } else { 0.8 }).clamp(1.0, ZOOM_MAX);
            app.zoom.insert(i, dz);
        }
        if zero {
            app.zoom.remove(&i);
        }
    }
}

pub fn page(app: &mut App, ctx: &egui::Context) {
    let p = app.pal;
    shortcuts(app, ctx);
    if !app.immersive {
        if app.cfg.show_tree {
            egui::SidePanel::left("tree")
            .resizable(true)
            .default_width(258.0)
            .width_range(200.0..=380.0)
            .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::same(12)).stroke(Stroke::new(1.0, p.border)))
            .show(ctx, |ui| device_tree(app, ui));
        }
        if app.cfg.show_ptz_panel {
            egui::SidePanel::right("ptz")
                .resizable(false)
                .exact_width(250.0)
                .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::same(12)).stroke(Stroke::new(1.0, p.border)))
                .show(ctx, |ui| right_panel(app, ui));
        }
        egui::TopBottomPanel::bottom("toolbar")
            .exact_height(50.0)
            .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(12, 0)).stroke(Stroke::new(1.0, p.border)))
            .show(ctx, |ui| toolbar(app, ui));
    }
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::same(if app.immersive { 0 } else { 8 })))
        .show(ctx, |ui| {
            if !app.immersive {
                view_tabs(app, ui);
                ui.add_space(6.0);
            }
            grid(app, ui)
        });
    drag_ghost(app, ctx);
}

// ------------------------------------------------------------------ visualizações

fn view_tabs(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let mut switch: Option<usize> = None;
    let mut remove: Option<usize> = None;
    let mut add = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if !app.cfg.show_tree {
            if tool_btn(ui, &p, tr("☰  Câmeras"), false, p.accent).on_hover_text(tr("Mostrar lista de câmeras (F2)")).clicked() {
                app.cfg.show_tree = true;
                app.mark_dirty();
            }
            ui.add_space(6.0);
        }
        let n = app.cfg.views.len();
        for k in 0..n {
            let sel = app.cfg.active_view == k;
            let name = app.cfg.views[k].name.clone();
            let g = ui.painter().layout_no_wrap(name, semi(13.0), if sel { p.text } else { p.dim });
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 24.0, 28.0), Sense::click());
            let painter = ui.painter();
            if sel {
                painter.rect_filled(r, 7.0, p.panel2);
                painter.rect_stroke(r, 7.0, Stroke::new(1.0, p.accent.gamma_multiply(0.7)), StrokeKind::Inside);
            } else if resp.hovered() {
                painter.rect_filled(r, 7.0, p.panel);
            }
            let col = if sel || resp.hovered() { p.text } else { p.dim };
            painter.galley(pos2(r.left() + 12.0, r.center().y - g.size().y / 2.0), g, col);
            if resp.clicked() && !sel {
                switch = Some(k);
            }
            let tip = if k < 9 { trf("Ctrl+{} · clique direito para renomear", &[&(k + 1)]) } else { tr("Clique direito para renomear").into() };
            let resp = resp.on_hover_text(tip);
            resp.context_menu(|ui| {
                ui.label(RichText::new(tr("Nome")).small().color(p.dim));
                if ui.text_edit_singleline(&mut app.cfg.views[k].name).changed() {
                    app.mark_dirty();
                }
                ui.separator();
                let open = app.cfg.popouts.contains(&k);
                if ui.button(if open { tr("🗗  Fechar a janela separada") } else { tr("🗗  Abrir em nova janela") }).on_hover_text(tr("Para usar em outro monitor")).clicked() {
                    if open {
                        app.cfg.popouts.retain(|x| *x != k);
                    } else {
                        app.cfg.popouts.push(k);
                    }
                    app.mark_dirty();
                    ui.close_menu();
                }
                if ui.add_enabled(n > 1, egui::Button::new(tr("🗑  Remover visualização"))).clicked() {
                    remove = Some(k);
                    ui.close_menu();
                }
            });
        }
        if ui.add(egui::Button::new(RichText::new("+").size(15.0)).min_size(vec2(28.0, 28.0))).on_hover_text(tr("Nova visualização")).clicked() {
            add = true;
        }
    });
    if let Some(k) = switch {
        app.switch_view(k);
    }
    if let Some(k) = remove {
        app.remove_view(k);
    }
    if add {
        app.add_view();
    }
}

// ------------------------------------------------------------------ barra inferior

fn layout_icon(ui: &mut Ui, p: &Pal, n: usize, sel: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 30.0), Sense::click());
    let painter = ui.painter();
    if sel {
        painter.rect_filled(rect, 6.0, p.accent.gamma_multiply(0.22));
    } else if resp.hovered() {
        painter.rect_filled(rect, 6.0, p.panel2);
    }
    let inner = Rect::from_center_size(rect.center(), vec2(18.0, 14.0));
    let col = if sel { p.accent } else if resp.hovered() { p.text } else { p.dim };
    for (x, y, w, h) in layout_cells(n) {
        let r = Rect::from_min_size(
            pos2(inner.left() + x * inner.width(), inner.top() + y * inner.height()),
            vec2(w * inner.width(), h * inner.height()),
        )
        .shrink(0.8);
        painter.rect_filled(r, 1.0, col);
    }
    resp.on_hover_text(layout_name(n))
}

fn tool_btn(ui: &mut Ui, p: &Pal, label: &str, active: bool, active_col: Color32) -> egui::Response {
    let b = egui::Button::new(RichText::new(tr(label)).size(13.5).color(if active { Color32::WHITE } else { p.text }))
        .fill(if active { active_col } else { p.panel2 })
        .min_size(vec2(0.0, 30.0));
    ui.add(b)
}

fn toolbar(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for &n in LAYOUTS {
            if layout_icon(ui, &p, n, app.cfg.layout == n && app.maximized.is_none()).clicked() {
                app.set_layout(n);
            }
        }
        ui.add_space(8.0);
        ui.separator();
        ui.spacing_mut().item_spacing.x = 6.0;
        if tool_btn(ui, &p, tr("⟳  Ronda"), app.tour, p.accent)
            .on_hover_text(trf("Alterna as câmeras a cada {} s", &[&app.cfg.tour_seconds]))
            .clicked()
        {
            app.tour = !app.tour;
            app.tour_last = Instant::now();
            app.maximized = None;
            app.zoom.clear();
        }
        if tool_btn(ui, &p, tr("✖  Limpar"), false, p.accent).on_hover_text(tr("Fechar todas as telas")).clicked() {
            app.tour = false;
            for t in app.cfg.tiles.iter_mut() {
                *t = None;
            }
            app.maximized = None;
            app.zoom.clear();
            app.mark_dirty();
        }
        // sem espaço para os textos (janela estreita, idiomas com palavras
        // longas), os botões da câmera mostram só o ícone
        let sel_cam = app.tile_cam(app.selected);
        // largura real do grupo com textos, medida no último quadro em que coube
        let wkey = Id::new(("toolbar_full_w", app.cfg.lang.clone()));
        let full_w = ui.ctx().memory(|m| m.data.get_temp::<f32>(wkey)).unwrap_or(0.0);
        // em etapas: primeiro só a Foto vira ícone, depois todos
        let photo_save = ui.fonts(|f| {
            let w = |t: &str| f.layout_no_wrap(t.to_string(), FontId::proportional(13.5), Color32::WHITE).size().x;
            w(tr("📷  Foto")) - w("📷")
        });
        let avail = ui.available_width();
        let level = if sel_cam.is_none() || avail >= full_w + 4.0 {
            0
        } else if avail >= full_w - photo_save + 4.0 {
            1
        } else {
            2
        };
        let compact = level > 0;
        let icon_only = |s: &str| s.split("  ").next().unwrap_or(s).to_string();
        let short = |s: &str| -> String { if level >= 2 { icon_only(s) } else { s.to_string() } };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if tool_btn(ui, &p, "⛶", app.immersive, p.accent).on_hover_text(tr("Tela cheia · F11 (Esc para sair)")).clicked() {
                app.immersive = !app.immersive;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(app.immersive));
            }
            let lbl = if app.cfg.show_ptz_panel { tr("PTZ ▸") } else { tr("◂ PTZ") };
            if tool_btn(ui, &p, lbl, false, p.accent).clicked() {
                app.cfg.show_ptz_panel = !app.cfg.show_ptz_panel;
                app.mark_dirty();
            }
            if let Some(c) = sel_cam {
                ui.separator();
                let rec = app.manual_rec.contains(&c) || app.is_recording(c);
                let lrec = if rec { tr("⏹  Parar") } else { tr("⏺  Gravar") };
                if tool_btn(ui, &p, &short(lrec), rec, p.bad).on_hover_text(lrec).clicked() {
                    app.toggle_record(c);
                }
                let lphoto = if level >= 1 { icon_only(tr("📷  Foto")) } else { tr("📷  Foto").to_string() };
                if tool_btn(ui, &p, &lphoto, false, p.accent).on_hover_text(tr("📷  Foto")).clicked() {
                    app.snapshot(c);
                }
                let on = app.audio_want == Some(c);
                let snd = tool_btn(ui, &p, &short(if on { tr("🔊  Som") } else { tr("🔇  Som") }), on, p.accent)
                    .on_hover_text(tr("Ouvir o som do ambiente desta câmera · M"));
                if snd.clicked() {
                    app.toggle_audio(c);
                }
                if !compact {
                    let w = ui.max_rect().right() - snd.rect.left();
                    ui.ctx().memory_mut(|m| m.data.insert_temp(wkey, w));
                }
            }
        });
    });
}

/// Ícone de alto-falante desenhado (não depende de fonte com emoji).
pub fn speaker_icon(painter: &egui::Painter, c: Pos2, s: f32, col: Color32, on: bool, level: f32) {
    let body = Rect::from_center_size(c + vec2(-s * 0.45, 0.0), vec2(s * 0.35, s * 0.45));
    painter.rect_filled(body, 1.0, col);
    let cone = vec![
        pos2(body.right(), body.top()),
        pos2(body.right() + s * 0.35, c.y - s * 0.45),
        pos2(body.right() + s * 0.35, c.y + s * 0.45),
        pos2(body.right(), body.bottom()),
    ];
    painter.add(egui::Shape::convex_polygon(cone, col, Stroke::NONE));
    let x0 = body.right() + s * 0.5;
    if on {
        let waves = 1 + (level * 6.0).clamp(0.0, 2.0) as usize;
        for k in 0..=waves.min(2) {
            let r = s * (0.22 + k as f32 * 0.2);
            let a = 0.9f32;
            let pts: Vec<Pos2> = (0..=8)
                .map(|t| {
                    let ang = -a + 2.0 * a * t as f32 / 8.0;
                    pos2(x0 - s * 0.12 + ang.cos() * r, c.y + ang.sin() * r)
                })
                .collect();
            painter.add(egui::Shape::line(pts, Stroke::new(1.4, col)));
        }
    } else {
        let d = s * 0.18;
        let m = pos2(x0 + s * 0.12, c.y);
        painter.line_segment([m + vec2(-d, -d), m + vec2(d, d)], Stroke::new(1.5, col));
        painter.line_segment([m + vec2(-d, d), m + vec2(d, -d)], Stroke::new(1.5, col));
    }
}

// ------------------------------------------------------------------ mosaico

fn grid(app: &mut App, ui: &mut Ui) {
    let area = ui.available_rect_before_wrap();
    ui.allocate_rect(area, Sense::hover());
    let gap = if app.immersive { 2.0 } else { 6.0 };
    let tiles: Vec<(usize, Rect)> = match app.maximized {
        Some(m) => vec![(m, area)],
        None => layout_cells(app.cfg.layout)
            .into_iter()
            .enumerate()
            .map(|(i, (x, y, w, h))| {
                let r = Rect::from_min_size(
                    pos2(area.left() + x * area.width(), area.top() + y * area.height()),
                    vec2(w * area.width(), h * area.height()),
                );
                (i, r.shrink(gap / 2.0))
            })
            .collect(),
    };
    for (i, r) in tiles {
        tile(app, ui, i, r);
    }
}

/// Retângulo onde a imagem é desenhada e a região (UV) visível sem zoom.
pub fn image_geom(fill: bool, rect: Rect, res: [usize; 2]) -> (Rect, Rect) {
    let aspect = res[0] as f32 / res[1].max(1) as f32;
    let tile_ar = rect.width() / rect.height().max(1.0);
    let ratio = (tile_ar / aspect).max(aspect / tile_ar);
    if fill && ratio < 1.6 {
        // preenche a tela cortando um pouco das bordas
        let uv = if tile_ar > aspect {
            let v = aspect / tile_ar;
            Rect::from_min_max(pos2(0.0, (1.0 - v) / 2.0), pos2(1.0, (1.0 + v) / 2.0))
        } else {
            let u = tile_ar / aspect;
            Rect::from_min_max(pos2((1.0 - u) / 2.0, 0.0), pos2((1.0 + u) / 2.0, 1.0))
        };
        (rect, uv)
    } else {
        let img = if tile_ar > aspect {
            Rect::from_center_size(rect.center(), vec2(rect.height() * aspect, rect.height()))
        } else {
            Rect::from_center_size(rect.center(), vec2(rect.width(), rect.width() / aspect))
        };
        (img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))
    }
}

/// Região UV visível com o zoom aplicado (mantida dentro da imagem).
fn zoom_window(base: Rect, z: DZoom) -> Rect {
    let size = base.size() / z.z.max(1.0);
    let half = size / 2.0;
    let c = pos2(
        z.c.x.clamp(base.min.x + half.x, base.max.x - half.x),
        z.c.y.clamp(base.min.y + half.y, base.max.y - half.y),
    );
    Rect::from_center_size(c, size)
}

/// Roda do mouse / pinça amplia no ponto do cursor; arrastar move a imagem ampliada.
fn update_zoom(app: &mut App, ui: &Ui, resp: &egui::Response, i: usize, cam: ChannelRef, img: Rect, base: Rect) -> Option<DZoom> {
    let mut dz = app.tile_zoom(i, Some(cam)).unwrap_or(DZoom { cam, z: 1.0, c: base.center() });
    let dragging_payload = egui::DragAndDrop::has_any_payload(ui.ctx());
    if resp.hovered() && !dragging_payload {
        let (scroll, pinch, pointer) = ui.input(|inp| (inp.raw_scroll_delta.y, inp.zoom_delta(), inp.pointer.hover_pos()));
        let factor = if (pinch - 1.0).abs() > 1e-4 {
            pinch
        } else if scroll != 0.0 {
            (scroll / 240.0).exp()
        } else {
            1.0
        };
        if factor != 1.0 {
            let win = zoom_window(base, dz);
            let t = pointer
                .map(|pp| ((pp - img.min) / img.size()).clamp(vec2(0.0, 0.0), vec2(1.0, 1.0)))
                .unwrap_or(vec2(0.5, 0.5));
            let uv_at = win.min + t * win.size();
            dz.z = (dz.z * factor).clamp(1.0, ZOOM_MAX);
            let size = base.size() / dz.z;
            dz.c = uv_at - t * size + size / 2.0;
        }
    }
    if dz.z > 1.001 && resp.dragged_by(egui::PointerButton::Primary) && !dragging_payload {
        let win = zoom_window(base, dz);
        dz.c = win.center() - resp.drag_delta() / img.size() * win.size();
    }
    if dz.z > 1.001 {
        // normaliza o centro para não acumular deslocamento fora da imagem
        dz.c = zoom_window(base, dz).center();
        app.zoom.insert(i, dz);
        Some(dz)
    } else {
        app.zoom.remove(&i);
        None
    }
}

/// "1440p", "4K"… a partir da altura do quadro.
pub fn res_label(h: usize) -> String {
    match h {
        0 => "—".into(),
        h if h >= 2000 => "4K".into(),
        h => format!("{h}p"),
    }
}

/// Desenha um quadro: na GPU, ou pela textura RGB no modo de compatibilidade.
pub fn draw_frame(painter: &egui::Painter, rect: Rect, v: &crate::app::TileView, o: crate::gpu::DrawOpts) {
    if crate::gpu::available() {
        crate::gpu::paint(painter, rect, &v.src, o);
    } else if let Some(t) = v.tex {
        painter.image(t, rect, o.uv, Color32::from_white_alpha((o.alpha * 255.0) as u8));
    }
}

pub fn shadow_text(painter: &egui::Painter, pos: Pos2, anchor: Align2, text: &str, font: FontId, col: Color32) -> Rect {
    painter.text(pos + vec2(1.0, 1.0), anchor, text, font.clone(), Color32::from_black_alpha(160));
    painter.text(pos, anchor, text, font, col)
}

fn tile(app: &mut App, ui: &mut Ui, i: usize, rect: Rect) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    let resp = ui.interact(rect, Id::new(("tile", i)), Sense::click_and_drag());
    let cam = app.tile_cam(i);
    let main = app.tile_main(i);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, p.video_bg);

    let chcfg = cam.map(|c| app.cfg.chan(c)).unwrap_or_default();
    let mut view = None;
    if let Some(c) = cam {
        let px = if chcfg.rotate % 2 == 1 { rect.width() } else { rect.height() } * ctx.pixels_per_point();
        let cap = app.want_cap(i, px);
        app.tile_cap[i.min(15)] = cap;
        if let Some(key) = app.touch_stream(&ctx, c, main, cap) {
            view = app.view(&ctx, &key);
            // trocando de resolução/qualidade: mostra o fluxo antigo até o novo ter imagem
            if view.as_ref().map(|v| !v.has_frame).unwrap_or(false) {
                if let Some(old) = app.fallback_view(&ctx, c, &key) {
                    view = Some(old);
                }
            }
        }
    }

    match (&cam, &view) {
        (Some(c), Some(v)) => {
            // resolução como aparece na tela (girada)
            let disp = if chcfg.rotate % 2 == 1 { [v.res[1], v.res[0]] } else { v.res };
            let opts = crate::gpu::DrawOpts { rotate: chcfg.rotate, mirror: chcfg.mirror, ..Default::default() };
            if v.has_frame {
                let (img, base) = image_geom(app.cfg.fill_tiles, rect, disp);
                let dz = update_zoom(app, ui, &resp, i, *c, img, base);
                let uv = match dz {
                    Some(z) => zoom_window(base, z),
                    None => base,
                };
                draw_frame(&painter, img, v, crate::gpu::DrawOpts { uv, ..opts });
                if let Some(z) = dz {
                    // minimapa mostrando a região ampliada
                    if rect.width() > 220.0 && rect.height() > 150.0 {
                        let mw = (rect.width() * 0.2).clamp(80.0, 160.0);
                        let aspect = disp[0] as f32 / disp[1].max(1) as f32;
                        let mini = Rect::from_min_size(pos2(rect.right() - mw - 10.0, rect.top() + 36.0), vec2(mw, mw / aspect));
                        painter.rect_filled(mini.expand(2.0), 4.0, Color32::from_black_alpha(160));
                        draw_frame(&painter, mini, v, crate::gpu::DrawOpts { alpha: 0.8, ..opts });
                        let w = Rect::from_min_max(
                            mini.min + uv.min.to_vec2() * mini.size(),
                            mini.min + uv.max.to_vec2() * mini.size(),
                        );
                        painter.rect_stroke(w, 1.0, Stroke::new(1.5, p.accent), StrokeKind::Inside);
                    }
                    // indicador do fator de zoom
                    let txt = format!("🔍 {:.1}×", z.z);
                    let g = painter.layout_no_wrap(txt, FontId::proportional(12.0), Color32::WHITE);
                    let r = Rect::from_min_size(pos2(rect.left() + 8.0, rect.top() + 36.0), g.size() + vec2(16.0, 6.0));
                    painter.rect_filled(r, 6.0, p.accent.gamma_multiply(0.85));
                    painter.galley(r.min + vec2(8.0, 3.0), g, Color32::WHITE);
                }
            }
            match &v.status {
                Status::Connecting if !v.has_frame => {
                    let sp = Rect::from_center_size(rect.center() - vec2(0.0, 10.0), vec2(26.0, 26.0));
                    egui::Spinner::new().size(26.0).color(p.accent).paint_at(ui, sp);
                    painter.text(rect.center() + vec2(0.0, 20.0), Align2::CENTER_CENTER, tr("Conectando…"), FontId::proportional(13.0), p.dim);
                }
                Status::Error(e) => {
                    painter.rect_filled(rect, 6.0, Color32::from_black_alpha(if v.has_frame { 150 } else { 0 }));
                    painter.text(rect.center() - vec2(0.0, 18.0), Align2::CENTER_CENTER, "⚠", FontId::proportional(24.0), p.warn);
                    let g = painter.layout(e.clone(), FontId::proportional(13.0), Color32::from_gray(220), rect.width() - 30.0);
                    let w = g.size().x;
                    painter.galley(pos2(rect.center().x - w / 2.0, rect.center().y + 2.0), g, Color32::from_gray(220));
                    painter.text(rect.center() + vec2(0.0, 40.0), Align2::CENTER_CENTER, tr("nova tentativa automática"), FontId::proportional(11.5), Color32::from_gray(140));
                }
                _ => {}
            }
            // OSD
            let small = rect.width() < 260.0;
            let name = app.cfg.channel_name(*c);
            let fsz = if small { 11.5 } else { 13.0 };
            let g = painter.layout_no_wrap(name, semi(fsz), Color32::WHITE);
            let pill = Rect::from_min_size(rect.min + vec2(8.0, 8.0), g.size() + vec2(16.0, 8.0));
            painter.rect_filled(pill, 6.0, Color32::from_black_alpha(140));
            painter.galley(pill.min + vec2(8.0, 4.0), g, Color32::WHITE);
            let mut x = rect.right() - 8.0;
            if app.is_recording(*c) {
                let blink = (ctx.input(|i| i.time) * 1.5).fract() < 0.6;
                let r = Rect::from_min_max(pos2(x - 52.0, rect.top() + 8.0), pos2(x, rect.top() + 28.0));
                painter.rect_filled(r, 6.0, p.bad.gamma_multiply(0.9));
                if blink {
                    painter.circle_filled(pos2(r.left() + 10.0, r.center().y), 3.5, Color32::WHITE);
                }
                painter.text(pos2(r.left() + 18.0, r.center().y), Align2::LEFT_CENTER, tr("REC"), FontId::proportional(11.5), Color32::WHITE);
                x = r.left() - 6.0;
                ctx.request_repaint_after(Duration::from_millis(300));
            }
            if v.motion {
                let r = Rect::from_min_max(pos2(x - 24.0, rect.top() + 8.0), pos2(x, rect.top() + 28.0));
                painter.rect_filled(r, 6.0, p.warn.gamma_multiply(0.9));
                painter.text(r.center(), Align2::CENTER_CENTER, "🏃", FontId::proportional(12.0), Color32::BLACK);
                x = r.left() - 6.0;
                ctx.request_repaint_after(Duration::from_millis(500));
            }
            if v.status == Status::Live && !small {
                let ts = Local::now().format("%d/%m/%Y %H:%M:%S").to_string();
                shadow_text(&painter, rect.left_bottom() + vec2(10.0, -10.0), Align2::LEFT_BOTTOM, &ts, FontId::monospace(12.0), Color32::from_gray(235));
                let q = res_label(v.res[1]);
                let stream = if main { tr("principal") } else { tr("leve") };
                let info = format!("{q} · {stream} · {:.0} {}", v.fps, tr("qps"));
                shadow_text(&painter, rect.right_bottom() + vec2(-10.0, -10.0), Align2::RIGHT_BOTTOM, &info, FontId::proportional(11.5), Color32::from_gray(210));
            }
            // som: sempre visível quando ligado, ao passar o mouse quando desligado
            let a_st = app.audio_status(*c);
            let is_demo = app.cfg.device(c.device).map(|d| d.kind == DeviceKind::Demo).unwrap_or(true);
            let hover_tile = resp.hovered() || ui.rect_contains_pointer(rect);
            if (a_st.is_some() || (hover_tile && !is_demo)) && rect.width() > 140.0 {
                let r = Rect::from_min_max(pos2(x - 30.0, rect.top() + 8.0), pos2(x, rect.top() + 28.0));
                let br = ui.interact(r, Id::new(("tile_audio", i)), Sense::click());
                let (fill, label) = match &a_st {
                    Some(AudioStatus::Playing) => (p.accent.gamma_multiply(0.9), tr("Som ligado · clique para silenciar (M)").to_string()),
                    Some(AudioStatus::Connecting) => (p.accent.gamma_multiply(0.5), tr("Conectando o som…").to_string()),
                    Some(AudioStatus::NoAudio) => (Color32::from_black_alpha(150), tr("Esta câmera não está enviando som").to_string()),
                    Some(AudioStatus::Error(e)) => (p.bad.gamma_multiply(0.8), format!("Som: {e}")),
                    None => (Color32::from_black_alpha(if br.hovered() { 200 } else { 140 }), tr("Ouvir o som do ambiente (M)").to_string()),
                };
                painter.rect_filled(r, 6.0, fill);
                let on = matches!(a_st, Some(AudioStatus::Playing) | Some(AudioStatus::Connecting));
                let lvl = if matches!(a_st, Some(AudioStatus::Playing)) { app.audio_level() } else { 0.0 };
                speaker_icon(&painter, r.center(), 14.0, Color32::WHITE, on, lvl);
                if br.clicked() {
                    app.selected = i;
                    app.toggle_audio(*c);
                }
                br.on_hover_text(label).on_hover_cursor(egui::CursorIcon::PointingHand);
            }
        }
        _ => {
            // posição vazia
            let hov = resp.hovered();
            let col = if hov { p.accent } else { Color32::from_gray(90) };
            let c = rect.center();
            painter.circle_stroke(c - vec2(0.0, 12.0), 16.0, Stroke::new(1.5, col));
            painter.text(c - vec2(0.0, 12.0), Align2::CENTER_CENTER, "+", FontId::proportional(20.0), col);
            if rect.width() > 200.0 {
                painter.text(c + vec2(0.0, 20.0), Align2::CENTER_CENTER, tr("Arraste uma câmera para cá"), FontId::proportional(12.5), Color32::from_gray(120));
            }
        }
    }

    // destaque de seleção / arraste
    let tile_drag_src = egui::DragAndDrop::payload::<TileDrag>(&ctx).map(|t| t.0);
    let hovering_drop = resp.contains_pointer()
        && (egui::DragAndDrop::has_payload_of_type::<ChannelRef>(&ctx) || tile_drag_src.map(|s| s != i).unwrap_or(false));
    if hovering_drop {
        painter.rect_stroke(rect.shrink(1.0), 6.0, Stroke::new(2.5, p.accent), StrokeKind::Inside);
        painter.rect_filled(rect, 6.0, p.accent.gamma_multiply(0.12));
    } else if app.selected == i && (app.tile_count() > 1 || app.maximized.is_some()) {
        painter.rect_stroke(rect, 6.0, Stroke::new(2.0, p.accent), StrokeKind::Inside);
    } else if resp.hovered() {
        painter.rect_stroke(rect, 6.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
    }

    if let Some(c) = resp.dnd_release_payload::<ChannelRef>() {
        app.tour = false;
        app.cfg.tiles[i] = Some(*c);
        app.selected = i;
        app.zoom.remove(&i);
        app.mark_dirty();
    }
    // arrastar uma tela sobre outra troca as duas de posição
    if let Some(src) = resp.dnd_release_payload::<TileDrag>() {
        let src = src.0;
        if src != i && app.maximized.is_none() {
            if app.tour {
                for k in 0..app.tile_count() {
                    app.cfg.tiles[k] = app.tile_cam(k);
                }
                app.tour = false;
            }
            app.cfg.tiles.swap(src, i);
            app.tile_quality.swap(src.min(15), i.min(15));
            let (a, b) = (app.zoom.remove(&src), app.zoom.remove(&i));
            if let Some(a) = a {
                app.zoom.insert(i, a);
            }
            if let Some(b) = b {
                app.zoom.insert(src, b);
            }
            app.selected = i;
            app.mark_dirty();
        }
    }
    let zoomed = app.tile_zoom(i, cam).is_some();
    if resp.drag_started_by(egui::PointerButton::Primary) && cam.is_some() && !zoomed && app.maximized.is_none() && app.tile_count() > 1 {
        egui::DragAndDrop::set_payload(&ctx, TileDrag(i));
    }
    if zoomed {
        let icon = if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab };
        if resp.hovered() || resp.dragged() {
            ctx.set_cursor_icon(icon);
        }
    }
    if resp.middle_clicked() {
        app.zoom.remove(&i);
    }
    if resp.clicked() {
        app.selected = i;
    }
    if resp.double_clicked() && cam.is_some() {
        app.maximized = if app.maximized.is_some() { None } else { Some(i) };
        app.selected = i;
    }
    resp.context_menu(|ui| {
        app.selected = i;
        if let Some(c) = cam {
            if ui.button(tr("📷  Tirar foto")).clicked() {
                app.snapshot(c);
                ui.close_menu();
            }
            let rec = app.manual_rec.contains(&c);
            if ui.button(if rec { tr("⏹  Parar gravação") } else { tr("⏺  Gravar") }).clicked() {
                app.toggle_record(c);
                ui.close_menu();
            }
            if ui.button(if app.maximized.is_some() { tr("▦  Voltar ao mosaico") } else { tr("⛶  Ampliar") }).clicked() {
                app.maximized = if app.maximized.is_some() { None } else { Some(i) };
                ui.close_menu();
            }
            ui.separator();
            ui.label(RichText::new(tr("Zoom digital  (roda do mouse · arraste · clique do meio redefine)")).small().color(app.pal.dim));
            ui.horizontal(|ui| {
                for z in [2.0f32, 4.0] {
                    if ui.button(format!("{z:.0}×")).clicked() {
                        let center = app.tile_zoom(i, Some(c)).map(|d| d.c).unwrap_or(pos2(0.5, 0.5));
                        app.zoom.insert(i, DZoom { cam: c, z, c: center });
                        ui.close_menu();
                    }
                }
                if ui.add_enabled(app.tile_zoom(i, Some(c)).is_some(), egui::Button::new(tr("Redefinir"))).clicked() {
                    app.zoom.remove(&i);
                    ui.close_menu();
                }
            });
            ui.separator();
            ui.menu_button(tr("⚙  Ajustes da câmera"), |ui| camera_menu(app, ui, c));
            ui.menu_button(tr("◐  Qualidade nesta tela"), |ui| {
                ui.label(RichText::new(tr("Só nesta posição do mosaico, até fechar o app")).small().color(app.pal.dim));
                for (v, l) in [(0u8, tr("Padrão da câmera")), (1, tr("Alta (fluxo principal)")), (2, tr("Leve (fluxo secundário)"))] {
                    if ui.radio(app.tile_quality[i] == v, l).clicked() {
                        app.tile_quality[i] = v;
                        ui.close_menu();
                    }
                }
            });
            ui.separator();
            if ui.button(tr("🎞  Ver gravações")).clicked() {
                app.player.cam = Some(c);
                app.player.scanned = None;
                app.tab = Tab::Playback;
                ui.close_menu();
            }
            if ui.button(tr("✖  Fechar esta tela")).clicked() {
                app.tour = false;
                app.cfg.tiles[i] = None;
                app.maximized = None;
                app.mark_dirty();
                ui.close_menu();
            }
        } else {
            ui.label(tr("Posição vazia"));
            ui.label(RichText::new(tr("Arraste uma câmera da lista")).small());
        }
    });
}

/// Submenu "Ajustes da câmera": nome, rotação, espelho e qualidade (salvos).
pub fn camera_menu(app: &mut App, ui: &mut Ui, c: ChannelRef) {
    let p = app.pal;
    let auto_name = app.cfg.device(c.device).map(|d| {
        let mut d = d.clone();
        d.chans.clear();
        d.channel_name(c.ch)
    });
    let Some(ch) = app.cfg.chan_mut(c) else { return };
    let mut changed = false;
    ui.set_min_width(240.0);
    ui.label(RichText::new(tr("Nome")).small().color(p.dim));
    changed |= ui
        .add(egui::TextEdit::singleline(&mut ch.name).hint_text(auto_name.unwrap_or_default()).desired_width(230.0))
        .changed();
    ui.add_space(4.0);
    ui.label(RichText::new(tr("Imagem")).small().color(p.dim));
    ui.horizontal(|ui| {
        if ui.button(tr("⟲ Girar")).on_hover_text(tr("90° anti-horário")).clicked() {
            ch.rotate = (ch.rotate + 3) % 4;
            changed = true;
        }
        if ui.button(tr("⟳ Girar")).on_hover_text(tr("90° horário")).clicked() {
            ch.rotate = (ch.rotate + 1) % 4;
            changed = true;
        }
        ui.label(RichText::new(format!("{}°", ch.rotate as u32 * 90)).color(p.dim));
    });
    changed |= ui.checkbox(&mut ch.mirror, tr("Espelhar (inverter esquerda/direita)")).changed();
    ui.add_space(4.0);
    ui.label(RichText::new(tr("Qualidade padrão")).small().color(p.dim));
    for (v, l) in [(0u8, tr("Automática")), (1, tr("Sempre alta (principal)")), (2, tr("Sempre leve (secundário)"))] {
        changed |= ui.radio_value(&mut ch.quality, v, l).changed();
    }
    ui.add_space(4.0);
    ui.label(RichText::new(tr("Detecção de movimento")).small().color(p.dim));
    let mut own = ch.sensitivity > 0.0;
    if ui.checkbox(&mut own, tr("Sensibilidade própria desta câmera")).changed() {
        ch.sensitivity = if own { 0.6 } else { 0.0 };
        changed = true;
    }
    if own {
        changed |= ui.add(egui::Slider::new(&mut ch.sensitivity, 0.05..=1.0).show_value(false)).changed();
    }
    let zones = ui.button(tr("Zonas ignoradas…")).clicked();
    if zones {
        app.zone_edit = Some(c);
        ui.close_menu();
    }
    if changed {
        app.mark_dirty();
    }
}

pub fn toast_overlay(app: &mut App, ctx: &egui::Context) {
    let Some((msg, t)) = app.toast.clone() else { return };
    let el = t.elapsed().as_secs_f32();
    if el > 3.2 {
        app.toast = None;
        return;
    }
    ctx.request_repaint_after(Duration::from_millis(100));
    let alpha = if el > 2.8 { (3.2 - el) / 0.4 } else { 1.0 };
    let screen = ctx.screen_rect();
    egui::Area::new(Id::new("toast"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -70.0))
        .interactable(false)
        .show(ctx, |ui| {
            let _ = screen;
            egui::Frame::new()
                .fill(Color32::from_rgb(30, 36, 46).gamma_multiply(alpha))
                .stroke(Stroke::new(1.0, app.pal.accent.gamma_multiply(alpha)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(16, 10))
                .show(ui, |ui| {
                    ui.label(RichText::new(msg).color(Color32::WHITE.gamma_multiply(alpha)));
                });
        });
}
