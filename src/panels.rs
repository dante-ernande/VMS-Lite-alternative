//! Janelas auxiliares: Desempenho e Ajuda (atalhos).

use chrono::Local;
use egui::{pos2, vec2, Align2, Color32, FontId, Id, Margin, Rect, RichText, Sense};

use crate::app::{layout_cells, App};
use crate::live::{draw_frame, image_geom, res_label, shadow_text, status_color};
use crate::theme::semi;
use crate::video::Status;
use crate::i18n::{tr, trf};

fn cpu_color(app: &App, pct: f32) -> Color32 {
    if pct >= 60.0 {
        app.pal.bad
    } else if pct >= 30.0 {
        app.pal.warn
    } else {
        app.pal.ok
    }
}

/// Câmera, fluxo, resolução, qps, CPU, memória, GPU, ao vivo.
type Row = (String, String, String, f32, f32, f32, f32, bool);

/// Janela "Desempenho": CPU e memória do app e de cada processo ffmpeg.
pub fn perf_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_perf {
        return;
    }
    let p = app.pal;
    let mut open = true;
    egui::Window::new(RichText::new(tr("Desempenho")).font(semi(16.0)))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(Align2::RIGHT_TOP, vec2(-16.0, 64.0))
        .show(ctx, |ui| {
            let total = app.total_cpu();
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{total:.0}%")).font(semi(26.0)).color(cpu_color(app, total)));
                ui.vertical(|ui| {
                    ui.label(RichText::new(tr("da CPU no total (100% = todos os núcleos)")).color(p.dim).size(12.5));
                    ui.label(
                        RichText::new(trf(
                            "Interface {}% (GPU {}%) · {} MB de memória · {} núcleos",
                            &[&format!("{:.1}", app.perf.app.pct), &format!("{:.0}", app.perf.app_gpu), &format!("{:.0}", app.perf.app_mem), &(crate::perf::cores() as u32)],
                        ))
                        .color(p.dim)
                        .size(12.5),
                    );
                });
            });
            let gpu = if crate::gpu::available() {
                (tr("● Vídeo convertido na GPU (YUV → RGB em shader)"), p.ok)
            } else {
                (tr("● Modo de compatibilidade: conversão de cor na CPU"), p.warn)
            };
            ui.label(RichText::new(gpu.0).color(gpu.1).size(12.5));
            ui.add_space(8.0);

            let mut rows: Vec<Row> = app
                .streams
                .values()
                .map(|s| {
                    let (w, h, fps, live) = s
                        .handle
                        .shared
                        .inner
                        .lock()
                        .map(|i| (i.w, i.h, i.fps, i.status == Status::Live))
                        .unwrap_or((0, 0, 0.0, false));
                    let res = if h > 0 { format!("{w}×{h} ({})", res_label(h)) } else { "—".into() };
                    (
                        app.cfg.channel_name(s.cam),
                        if s.main { tr("principal").into() } else { tr("leve").into() },
                        res,
                        fps,
                        s.cpu.pct,
                        s.mem_mb,
                        s.gpu,
                        live,
                    )
                })
                .collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            egui::Grid::new("perf_grid").striped(true).num_columns(7).spacing([14.0, 6.0]).show(ui, |ui| {
                for h in [tr("Câmera"), tr("Fluxo"), tr("Resolução"), tr("qps"), tr("CPU"), tr("Memória"), "GPU"] {
                    ui.label(RichText::new(h).color(p.dim).size(12.0).strong());
                }
                ui.end_row();
                for (name, kind, res, fps, cpu, mem, gpu, live) in &rows {
                    ui.label(RichText::new(name).color(if *live { p.text } else { p.dim }));
                    ui.label(RichText::new(kind).color(p.dim));
                    ui.label(RichText::new(res).monospace().size(12.5));
                    ui.label(format!("{fps:.0}"));
                    ui.label(RichText::new(format!("{cpu:.1}%")).color(cpu_color(app, *cpu * 4.0)));
                    ui.label(RichText::new(if *mem > 0.0 { format!("{mem:.0} MB") } else { "—".into() }).color(p.dim));
                    ui.label(format!("{gpu:.0}%"));
                    ui.end_row();
                }
                if let Some(a) = &app.live_audio {
                    ui.label(format!("🔊 {}", app.cfg.channel_name(a.cam)));
                    ui.label(RichText::new(tr("som")).color(p.dim));
                    ui.label("");
                    ui.label("");
                    ui.label(format!("{:.1}%", app.perf.audio.pct));
                    ui.label("");
                    ui.end_row();
                }
                for (c, m) in &app.perf.rec {
                    ui.label(format!("⏺ {}", app.cfg.channel_name(*c)));
                    ui.label(RichText::new(tr("gravação")).color(p.dim));
                    ui.label(RichText::new(tr("cópia direta")).color(p.dim));
                    ui.label("");
                    ui.label(format!("{:.1}%", m.pct));
                    ui.label("");
                    ui.end_row();
                }
            });
            if rows.is_empty() {
                ui.label(RichText::new(tr("Nenhum fluxo aberto.")).color(p.dim));
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new(
                    "Dica: se a CPU ficar alta com muitas câmeras, limite a resolução do fluxo principal ou ligue a \
                     resolução adaptativa em Configurações → Imagem e desempenho.",
                )
                .size(12.0)
                .color(p.dim),
            );
        });
    if !open {
        app.show_perf = false;
    }
    if app.show_perf {
        ctx.request_repaint_after(std::time::Duration::from_millis(1000));
    }
}

/// Janela de ajuda com atalhos (F1).
pub fn help_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_help {
        return;
    }
    let p = app.pal;
    let mut open = true;
    egui::Window::new(RichText::new(tr("Atalhos e dicas")).font(semi(16.0)))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let sections: [(&str, &[(&str, &str)]); 3] = [
                (
                    tr("Teclado"),
                    &[
                        ("F1", tr("Esta ajuda")),
                        ("F2", tr("Mostrar / ocultar a lista de câmeras")),
                        (tr("F11 · Esc"), tr("Tela cheia · sair")),
                        (tr("Ctrl+1…9"), tr("Trocar de visualização")),
                        ("M", tr("Ligar / desligar o som da câmera selecionada")),
                        ("+  −  0", tr("Zoom digital na tela selecionada / redefinir")),
                    ],
                ),
                (
                    tr("Mouse"),
                    &[
                        (tr("Duplo clique"), tr("Ampliar a tela / voltar ao mosaico")),
                        (tr("Roda"), tr("Zoom digital no ponto do cursor")),
                        (tr("Arrastar (com zoom)"), tr("Mover a imagem ampliada")),
                        (tr("Clique do meio"), tr("Redefinir o zoom")),
                        (tr("Arrastar tela → tela"), tr("Trocar as câmeras de lugar")),
                        (tr("Arrastar câmera da lista"), tr("Colocar no mosaico (ou reordenar dispositivos)")),
                        (tr("Clique direito"), tr("Foto, gravar, girar, espelhar, renomear, qualidade…")),
                    ],
                ),
                (
                    tr("Janelas"),
                    &[
                        (tr("Clique direito na aba da visualização"), tr("Abrir em outra janela (outro monitor)")),
                        (tr("Clique no indicador \"ao vivo · qps\""), tr("Painel de desempenho")),
                    ],
                ),
            ];
            for (title, rows) in sections {
                ui.add_space(4.0);
                ui.label(RichText::new(title.to_uppercase()).size(11.0).color(p.dim).strong());
                egui::Grid::new(title).num_columns(2).spacing([18.0, 4.0]).show(ui, |ui| {
                    for (k, v) in rows {
                        ui.label(RichText::new(*k).monospace().color(p.accent));
                        ui.label(*v);
                        ui.end_row();
                    }
                });
            }
        });
    if !open {
        app.show_help = false;
    }
}

/// Visualizações abertas em janelas separadas (outros monitores).
pub fn popout_windows(app: &mut App, ctx: &egui::Context) {
    // criar outra janela logo no primeiro quadro trava o backend OpenGL:
    // espera a janela principal aparecer
    if app.frame < 10 {
        if !app.cfg.popouts.is_empty() {
            ctx.request_repaint();
        }
        return;
    }
    let list = app.cfg.popouts.clone();
    let mut close = Vec::new();
    for k in list {
        if k >= app.cfg.views.len() {
            close.push(k);
            continue;
        }
        let title = format!("VMS Lite — {}", app.cfg.views[k].name);
        let id = egui::ViewportId::from_hash_of(("popout", k));
        let builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([960.0, 600.0])
            .with_min_inner_size([320.0, 200.0]);
        let closed = ctx.show_viewport_immediate(id, builder, |vctx, _| {
            popout_ui(app, vctx, k);
            vctx.input(|i| i.viewport().close_requested())
        });
        if closed {
            close.push(k);
        }
    }
    if !close.is_empty() {
        app.cfg.popouts.retain(|k| !close.contains(k));
        for k in close {
            app.popout_max.remove(&k);
        }
        app.mark_dirty();
    }
}

fn popout_ui(app: &mut App, ctx: &egui::Context, k: usize) {
    let p = app.pal;
    let (layout, tiles) = app.view_tiles(k);
    let mut maxed = app.popout_max.get(&k).copied().flatten();
    let (f11, esc, fs) = ctx.input(|i| {
        (i.key_pressed(egui::Key::F11), i.key_pressed(egui::Key::Escape), i.viewport().fullscreen.unwrap_or(false))
    });
    if f11 {
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
    }
    if esc {
        if maxed.is_some() {
            maxed = None;
        } else if fs {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
    }
    egui::CentralPanel::default().frame(egui::Frame::new().fill(p.video_bg).inner_margin(Margin::same(2))).show(ctx, |ui| {
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let cells: Vec<(usize, Rect)> = match maxed {
            Some(m) => vec![(m, area)],
            None => layout_cells(layout)
                .into_iter()
                .enumerate()
                .map(|(i, (x, y, w, h))| {
                    let r = Rect::from_min_size(
                        pos2(area.left() + x * area.width(), area.top() + y * area.height()),
                        vec2(w * area.width(), h * area.height()),
                    );
                    (i, r.shrink(1.5))
                })
                .collect(),
        };
        let shown = cells.len();
        for (i, r) in cells {
            let cam = tiles
                .get(i)
                .copied()
                .flatten()
                .filter(|c| app.cfg.device(c.device).map(|d| c.ch <= d.channels.max(1)).unwrap_or(false));
            let resp = ui.interact(r, Id::new(("pop", k, i)), Sense::click());
            let painter = ui.painter_at(r);
            painter.rect_filled(r, 4.0, Color32::from_rgb(10, 12, 16));
            if let Some(c) = cam {
                let ch = app.cfg.chan(c);
                let main = app.cam_main(c, shown);
                let px = if ch.rotate % 2 == 1 { r.width() } else { r.height() } * ctx.pixels_per_point();
                let cap = app.cap_for(maxed.is_none() && shown >= 6, px);
                let mut view = app.touch_stream(ctx, c, main, cap).and_then(|key| {
                    let v = app.view(ctx, &key)?;
                    if v.has_frame {
                        Some(v)
                    } else {
                        app.fallback_view(ctx, c, &key).or(Some(v))
                    }
                });
                if let Some(v) = view.take() {
                    let disp = if ch.rotate % 2 == 1 { [v.res[1], v.res[0]] } else { v.res };
                    if v.has_frame {
                        let (img, uv) = image_geom(app.cfg.fill_tiles, r, disp);
                        let o = crate::gpu::DrawOpts { uv, rotate: ch.rotate, mirror: ch.mirror, ..Default::default() };
                        draw_frame(&painter, img, &v, o);
                    } else {
                        let msg = match &v.status {
                            Status::Error(e) => e.clone(),
                            _ => tr("Conectando…").into(),
                        };
                        painter.text(r.center(), Align2::CENTER_CENTER, msg, FontId::proportional(13.0), p.dim);
                    }
                    let name = app.cfg.channel_name(c);
                    let fsz = if r.width() < 260.0 { 11.5 } else { 13.0 };
                    let g = painter.layout_no_wrap(name, semi(fsz), Color32::WHITE);
                    let pill = Rect::from_min_size(r.min + vec2(8.0, 8.0), g.size() + vec2(22.0, 8.0));
                    painter.rect_filled(pill, 6.0, Color32::from_black_alpha(140));
                    painter.circle_filled(pos2(pill.left() + 9.0, pill.center().y), 3.5, status_color(&p, Some(&v.status)));
                    painter.galley(pill.min + vec2(16.0, 4.0), g, Color32::WHITE);
                    if app.is_recording(c) {
                        let rr = Rect::from_min_size(pos2(r.right() - 52.0, r.top() + 8.0), vec2(44.0, 20.0));
                        painter.rect_filled(rr, 6.0, p.bad.gamma_multiply(0.9));
                        painter.text(rr.center(), Align2::CENTER_CENTER, tr("REC"), FontId::proportional(11.5), Color32::WHITE);
                    }
                    if v.has_frame && r.width() > 260.0 {
                        let ts = Local::now().format("%d/%m/%Y %H:%M:%S").to_string();
                        shadow_text(&painter, r.left_bottom() + vec2(10.0, -10.0), Align2::LEFT_BOTTOM, &ts, FontId::monospace(12.0), Color32::from_gray(235));
                    }
                }
                if resp.double_clicked() {
                    maxed = if maxed.is_some() { None } else { Some(i) };
                }
            }
            resp.context_menu(|ui| {
                if let Some(c) = cam {
                    if ui.button(tr("📷  Tirar foto")).clicked() {
                        app.snapshot(c);
                        ui.close_menu();
                    }
                    if ui.button(if maxed.is_some() { tr("▦  Voltar ao mosaico") } else { tr("⛶  Ampliar") }).clicked() {
                        maxed = if maxed.is_some() { None } else { Some(i) };
                        ui.close_menu();
                    }
                }
                if ui.button(if fs { tr("Sair da tela cheia") } else { tr("⛶  Tela cheia (F11)") }).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
                    ui.close_menu();
                }
                if ui.button(tr("✖  Fechar esta janela")).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    ui.close_menu();
                }
            });
        }
    });
    app.popout_max.insert(k, maxed);
}
