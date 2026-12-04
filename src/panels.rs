//! Janelas auxiliares: Desempenho e Ajuda (atalhos).

use egui::{vec2, Align2, Color32, RichText};

use crate::app::App;
use crate::live::res_label;
use crate::theme::semi;
use crate::video::Status;

fn cpu_color(app: &App, pct: f32) -> Color32 {
    if pct >= 60.0 {
        app.pal.bad
    } else if pct >= 30.0 {
        app.pal.warn
    } else {
        app.pal.ok
    }
}

/// Janela "Desempenho": CPU e memória do app e de cada processo ffmpeg.
pub fn perf_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_perf {
        return;
    }
    let p = app.pal;
    let mut open = true;
    egui::Window::new(RichText::new("Desempenho").font(semi(16.0)))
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
                    ui.label(RichText::new("da CPU no total (100% = todos os núcleos)").color(p.dim).size(12.5));
                    ui.label(
                        RichText::new(format!(
                            "Interface {:.1}% · {:.0} MB de memória · {} núcleos",
                            app.perf.app.pct,
                            app.perf.app_mem,
                            crate::perf::cores() as u32
                        ))
                        .color(p.dim)
                        .size(12.5),
                    );
                });
            });
            let gpu = if crate::gpu::available() {
                ("● Vídeo convertido na GPU (YUV → RGB em shader)", p.ok)
            } else {
                ("● Modo de compatibilidade: conversão de cor na CPU", p.warn)
            };
            ui.label(RichText::new(gpu.0).color(gpu.1).size(12.5));
            ui.add_space(8.0);

            let mut rows: Vec<(String, String, String, f32, f32, f32, bool)> = app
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
                        if s.main { "principal".into() } else { "leve".into() },
                        res,
                        fps,
                        s.cpu.pct,
                        s.mem_mb,
                        live,
                    )
                })
                .collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            egui::Grid::new("perf_grid").striped(true).num_columns(6).spacing([14.0, 6.0]).show(ui, |ui| {
                for h in ["Câmera", "Fluxo", "Resolução", "qps", "CPU", "Memória"] {
                    ui.label(RichText::new(h).color(p.dim).size(12.0).strong());
                }
                ui.end_row();
                for (name, kind, res, fps, cpu, mem, live) in &rows {
                    ui.label(RichText::new(name).color(if *live { p.text } else { p.dim }));
                    ui.label(RichText::new(kind).color(p.dim));
                    ui.label(RichText::new(res).monospace().size(12.5));
                    ui.label(format!("{fps:.0}"));
                    ui.label(RichText::new(format!("{cpu:.1}%")).color(cpu_color(app, *cpu * 4.0)));
                    ui.label(RichText::new(if *mem > 0.0 { format!("{mem:.0} MB") } else { "—".into() }).color(p.dim));
                    ui.end_row();
                }
                if let Some(a) = &app.live_audio {
                    ui.label(format!("🔊 {}", app.cfg.channel_name(a.cam)));
                    ui.label(RichText::new("som").color(p.dim));
                    ui.label("");
                    ui.label("");
                    ui.label(format!("{:.1}%", app.perf.audio.pct));
                    ui.label("");
                    ui.end_row();
                }
                for (c, m) in &app.perf.rec {
                    ui.label(format!("⏺ {}", app.cfg.channel_name(*c)));
                    ui.label(RichText::new("gravação").color(p.dim));
                    ui.label(RichText::new("cópia direta").color(p.dim));
                    ui.label("");
                    ui.label(format!("{:.1}%", m.pct));
                    ui.label("");
                    ui.end_row();
                }
            });
            if rows.is_empty() {
                ui.label(RichText::new("Nenhum fluxo aberto.").color(p.dim));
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
    egui::Window::new(RichText::new("Atalhos e dicas").font(semi(16.0)))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let sections: [(&str, &[(&str, &str)]); 3] = [
                (
                    "Teclado",
                    &[
                        ("F1", "Esta ajuda"),
                        ("F2", "Mostrar / ocultar a lista de câmeras"),
                        ("F11 · Esc", "Tela cheia · sair"),
                        ("Ctrl+1…9", "Trocar de visualização"),
                        ("M", "Ligar / desligar o som da câmera selecionada"),
                        ("+  −  0", "Zoom digital na tela selecionada / redefinir"),
                    ],
                ),
                (
                    "Mouse",
                    &[
                        ("Duplo clique", "Ampliar a tela / voltar ao mosaico"),
                        ("Roda", "Zoom digital no ponto do cursor"),
                        ("Arrastar (com zoom)", "Mover a imagem ampliada"),
                        ("Clique do meio", "Redefinir o zoom"),
                        ("Arrastar tela → tela", "Trocar as câmeras de lugar"),
                        ("Arrastar câmera da lista", "Colocar no mosaico (ou reordenar dispositivos)"),
                        ("Clique direito", "Foto, gravar, girar, espelhar, renomear, qualidade…"),
                    ],
                ),
                (
                    "Janelas",
                    &[
                        ("Clique direito na aba da visualização", "Abrir em outra janela (outro monitor)"),
                        ("Clique no indicador \"ao vivo · qps\"", "Painel de desempenho"),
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
