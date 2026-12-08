//! Zonas ignoradas pela detecção de movimento e notificações do Windows.

use std::path::PathBuf;

use egui::{pos2, vec2, Color32, Rect, RichText, Sense, Stroke};

use crate::app::App;
use crate::config::ChannelRef;
use crate::i18n::tr;

/// Grade das zonas: 16 colunas × 9 linhas (um bit por célula, na imagem
/// original da câmera, antes de girar ou espelhar).
pub const COLS: usize = 16;
pub const ROWS: usize = 9;
pub type Mask = [u16; ROWS];

/// Ponto da imagem original (0..1) → ponto na tela (girada/espelhada).
pub fn to_screen(x: f32, y: f32, rotate: u8, mirror: bool) -> (f32, f32) {
    let x = if mirror { 1.0 - x } else { x };
    match rotate % 4 {
        1 => (1.0 - y, x),
        2 => (1.0 - x, 1.0 - y),
        3 => (y, 1.0 - x),
        _ => (x, y),
    }
}

/// Inverso de `to_screen`.
pub fn to_source(u: f32, v: f32, rotate: u8, mirror: bool) -> (f32, f32) {
    let (x, y) = match rotate % 4 {
        1 => (v, 1.0 - u),
        2 => (1.0 - u, 1.0 - v),
        3 => (1.0 - v, u),
        _ => (u, v),
    };
    (if mirror { 1.0 - x } else { x }, y)
}

/// Janela para pintar as áreas que não disparam movimento.
pub fn zone_editor(app: &mut App, ctx: &egui::Context) {
    let Some(c) = app.zone_edit else { return };
    let ch = app.cfg.chan(c);
    let mut mask = ch.ignore;
    let mut open = true;
    egui::Window::new(format!("{} — {}", tr("Zonas ignoradas"), app.cfg.channel_name(c)))
        .id(egui::Id::new("zones"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label(RichText::new(tr("Arraste para marcar o que ignorar (árvores, rua). Botão direito apaga.")).size(12.5));
            let view = app.cam_stream_key(c).cloned().and_then(|k| app.view(ctx, &k));
            let aspect = view
                .as_ref()
                .filter(|v| v.res[1] > 0)
                .map(|v| {
                    let a = v.res[0] as f32 / v.res[1] as f32;
                    if ch.rotate % 2 == 1 { 1.0 / a } else { a }
                })
                .unwrap_or(16.0 / 9.0);
            let size = if aspect >= 1.0 { vec2(640.0, 640.0 / aspect) } else { vec2(480.0 * aspect, 480.0) };
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 0.0, Color32::BLACK);
            match &view {
                Some(v) if v.has_frame => {
                    let opts = crate::gpu::DrawOpts { rotate: ch.rotate, mirror: ch.mirror, ..Default::default() };
                    crate::live::draw_frame(&painter, rect, v, opts);
                }
                _ => {
                    painter.text(rect.center(), egui::Align2::CENTER_CENTER, tr("Abra a câmera no mosaico para ver a imagem"), egui::FontId::proportional(13.0), Color32::GRAY);
                }
            }
            let at = |x: f32, y: f32| {
                let (u, v) = to_screen(x, y, ch.rotate, ch.mirror);
                pos2(rect.left() + u * rect.width(), rect.top() + v * rect.height())
            };
            for (row, bits) in mask.iter().enumerate() {
                for col in 0..COLS {
                    let cell = Rect::from_two_pos(
                        at(col as f32 / COLS as f32, row as f32 / ROWS as f32),
                        at((col + 1) as f32 / COLS as f32, (row + 1) as f32 / ROWS as f32),
                    );
                    if bits & (1 << col) != 0 {
                        painter.rect_filled(cell, 0.0, Color32::from_rgba_unmultiplied(230, 60, 60, 120));
                    }
                    painter.rect_stroke(cell, 0.0, Stroke::new(0.5, Color32::from_white_alpha(40)), egui::StrokeKind::Inside);
                }
            }
            let erase = ui.input(|i| i.pointer.secondary_down());
            if resp.dragged() || resp.clicked() || resp.secondary_clicked() {
                if let Some(p) = resp.interact_pointer_pos().filter(|p| rect.contains(*p)) {
                    let (x, y) = to_source((p.x - rect.left()) / rect.width(), (p.y - rect.top()) / rect.height(), ch.rotate, ch.mirror);
                    let col = ((x * COLS as f32) as usize).min(COLS - 1);
                    let row = ((y * ROWS as f32) as usize).min(ROWS - 1);
                    if erase || resp.secondary_clicked() {
                        mask[row] &= !(1 << col);
                    } else {
                        mask[row] |= 1 << col;
                    }
                }
            }
            ui.horizontal(|ui| {
                if ui.button(tr("Limpar tudo")).clicked() {
                    mask = [0; ROWS];
                }
            });
        });
    if mask != ch.ignore {
        if let Some(cfg) = app.cfg.chan_mut(c) {
            cfg.ignore = mask;
            app.mark_dirty();
        }
    }
    if !open {
        app.zone_edit = None;
    }
}

// ------------------------------------------------------------ notificações

/// Notificação do Windows com a foto da cena (em segundo plano).
pub fn notify(app: &App, c: ChannelRef, text: &str) {
    // quadro atual do fluxo, se houver
    let frame = app.cam_stream_key(c).and_then(|k| app.streams.get(k)).and_then(|s| {
        let i = s.handle.shared.inner.lock().ok()?;
        (i.seq > 0).then(|| (i.buf.clone(), i.w, i.h, i.full_range, i.bt709))
    });
    let ch = app.cfg.chan(c);
    let (title, text) = (app.cfg.channel_name(c), text.to_string());
    let file = std::env::temp_dir().join(format!("vms-lite-aviso-{}_{}.png", c.device, c.ch));
    let (windows, alerts, tx) = (app.cfg.notify, app.cfg.alerts.clone(), app.bg_tx.clone());
    std::thread::spawn(move || {
        let photo = frame.and_then(|(buf, w, h, full, bt709)| {
            let rgb = crate::video::i420_to_rgb(&buf, w, h, full, bt709);
            let mut img = image::RgbImage::from_raw(w as u32, h as u32, rgb)?;
            if ch.mirror {
                image::imageops::flip_horizontal_in_place(&mut img);
            }
            img = match ch.rotate % 4 {
                1 => image::imageops::rotate90(&img),
                2 => image::imageops::rotate180(&img),
                3 => image::imageops::rotate270(&img),
                _ => img,
            };
            let small = image::imageops::thumbnail(&img, 360, 360 * img.height() / img.width().max(1));
            small.save(&file).ok().map(|_| file)
        });
        if windows {
            show(&title, &text, photo.clone());
        }
        if alerts.any() {
            let _ = tx.send(crate::app::Bg::Alert(crate::alerts::send(&alerts, &title, &text, photo.as_deref()), false));
        }
    });
}

#[cfg(windows)]
fn show(title: &str, text: &str, photo: Option<PathBuf>) {
    use tauri_winrt_notification::{IconCrop, Toast};
    // sem instalador não há identificador próprio: usa o do PowerShell
    let mut t = Toast::new(Toast::POWERSHELL_APP_ID).title(title).text1(text);
    if let Some(p) = &photo {
        t = t.icon(p, IconCrop::Square, "");
    }
    if let Err(e) = t.show() {
        crate::diag::log(&format!("notificação: {e}"));
    }
}

#[cfg(not(windows))]
fn show(_title: &str, _text: &str, _photo: Option<PathBuf>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn giro_e_espelho_ida_e_volta() {
        for rotate in 0..4 {
            for mirror in [false, true] {
                let (u, v) = to_screen(0.2, 0.7, rotate, mirror);
                let (x, y) = to_source(u, v, rotate, mirror);
                assert!((x - 0.2).abs() < 1e-6 && (y - 0.7).abs() < 1e-6, "{rotate} {mirror}");
            }
        }
        // 90° horário: o canto superior esquerdo vai para o superior direito
        assert_eq!(to_screen(0.0, 0.0, 1, false), (1.0, 0.0));
    }
}
