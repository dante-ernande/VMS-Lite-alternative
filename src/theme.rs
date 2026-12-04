//! Visual: paleta, fontes e estilo dos widgets.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use std::sync::Arc;

pub const ACCENTS: &[(&str, [u8; 3])] = &[
    ("Azul", [79, 140, 255]),
    ("Verde-água", [24, 196, 160]),
    ("Violeta", [150, 110, 255]),
    ("Laranja", [255, 140, 60]),
];

#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    pub bg: Color32,
    pub panel: Color32,
    pub panel2: Color32,
    pub border: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub video_bg: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub bad: Color32,
}

impl Pal {
    pub fn new(dark: bool, accent: usize) -> Self {
        let a = ACCENTS[accent.min(ACCENTS.len() - 1)].1;
        let accent = Color32::from_rgb(a[0], a[1], a[2]);
        if dark {
            Self {
                dark,
                bg: Color32::from_rgb(12, 15, 20),
                panel: Color32::from_rgb(20, 24, 31),
                panel2: Color32::from_rgb(28, 33, 42),
                border: Color32::from_rgb(40, 47, 59),
                text: Color32::from_rgb(230, 234, 240),
                dim: Color32::from_rgb(136, 146, 164),
                accent,
                video_bg: Color32::from_rgb(7, 9, 12),
                ok: Color32::from_rgb(46, 204, 113),
                warn: Color32::from_rgb(241, 183, 60),
                bad: Color32::from_rgb(239, 68, 68),
            }
        } else {
            Self {
                dark,
                bg: Color32::from_rgb(236, 240, 245),
                panel: Color32::from_rgb(255, 255, 255),
                panel2: Color32::from_rgb(244, 246, 250),
                border: Color32::from_rgb(218, 223, 231),
                text: Color32::from_rgb(26, 33, 46),
                dim: Color32::from_rgb(102, 112, 133),
                accent,
                video_bg: Color32::from_rgb(18, 22, 28),
                ok: Color32::from_rgb(22, 163, 74),
                warn: Color32::from_rgb(217, 140, 10),
                bad: Color32::from_rgb(220, 38, 38),
            }
        }
    }

    pub fn apply(&self, ctx: &egui::Context) {
        let mut v = if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = self.panel;
        v.window_fill = self.panel;
        v.extreme_bg_color = if self.dark { Color32::from_rgb(14, 17, 23) } else { Color32::from_rgb(248, 249, 251) };
        v.faint_bg_color = self.panel2;
        v.code_bg_color = self.panel2;
        v.hyperlink_color = self.accent;
        v.selection.bg_fill = self.accent.gamma_multiply(if self.dark { 0.45 } else { 0.3 });
        v.selection.stroke = Stroke::new(1.0, self.accent);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.window_stroke = Stroke::new(1.0, self.border);
        v.override_text_color = Some(self.text);
        let r = CornerRadius::same(6);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = self.panel;
        w.noninteractive.weak_bg_fill = self.panel;
        w.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        w.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        w.noninteractive.corner_radius = r;
        let wfill = if self.dark { Color32::from_rgb(38, 46, 59) } else { Color32::from_rgb(226, 231, 239) };
        w.inactive.bg_fill = wfill;
        w.inactive.weak_bg_fill = self.panel2;
        w.inactive.bg_stroke = Stroke::new(1.0, self.border);
        w.inactive.fg_stroke = Stroke::new(1.0, self.text);
        w.inactive.corner_radius = r;
        v.slider_trailing_fill = true;
        let hov = if self.dark { Color32::from_rgb(44, 53, 68) } else { Color32::from_rgb(232, 236, 243) };
        w.hovered.bg_fill = hov;
        w.hovered.weak_bg_fill = hov;
        w.hovered.bg_stroke = Stroke::new(1.0, self.accent.gamma_multiply(0.7));
        w.hovered.fg_stroke = Stroke::new(1.5, self.text);
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;
        w.active.bg_fill = self.accent.gamma_multiply(0.6);
        w.active.weak_bg_fill = self.accent.gamma_multiply(0.6);
        w.active.bg_stroke = Stroke::new(1.0, self.accent);
        w.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        w.active.corner_radius = r;
        w.active.expansion = 0.0;
        w.open = w.hovered;
        ctx.set_visuals(v);
        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.button_padding = egui::vec2(10.0, 5.0);
            s.spacing.interact_size.y = 28.0;
            s.spacing.slider_width = 150.0;
            s.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
            s.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
            s.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
            s.text_styles.insert(TextStyle::Heading, FontId::new(20.0, FontFamily::Name("semi".into())));
            s.animation_time = 0.12;
        });
    }
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    let mut semi_set = false;
    if let Ok(b) = std::fs::read(dir.join("segoeui.ttf")) {
        fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(b)));
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "segoe".into());
    }
    if let Ok(b) = std::fs::read(dir.join("seguisb.ttf")) {
        fonts.font_data.insert("segoe-semi".into(), Arc::new(FontData::from_owned(b)));
        let mut fam = vec!["segoe-semi".to_string()];
        fam.extend(fonts.families[&FontFamily::Proportional].iter().cloned());
        fonts.families.insert(FontFamily::Name("semi".into()), fam);
        semi_set = true;
    }
    if let Ok(b) = std::fs::read(dir.join("seguisym.ttf")) {
        fonts.font_data.insert("segoe-sym".into(), Arc::new(FontData::from_owned(b)));
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().push("segoe-sym".into());
    }
    if !semi_set {
        let fam = fonts.families[&FontFamily::Proportional].clone();
        fonts.families.insert(FontFamily::Name("semi".into()), fam);
    }
    ctx.set_fonts(fonts);
}

pub fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}

/// Ícone do app (mesmo desenho do logo) em RGBA, com antisserrilhado.
pub fn app_icon_rgba(size: u32) -> Vec<u8> {
    let s = size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    let accent = [79.0f32, 140.0, 255.0];
    const SS: usize = 4;
    for y in 0..size {
        for x in 0..size {
            let (mut cov_bg, mut cov_w, mut cov_r) = (0.0f32, 0.0f32, 0.0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = (x as f32 + (sx as f32 + 0.5) / SS as f32) / s;
                    let py = (y as f32 + (sy as f32 + 0.5) / SS as f32) / s;
                    // quadrado arredondado
                    let r = 0.24;
                    let qx = (px - 0.5).abs() - (0.5 - r);
                    let qy = (py - 0.5).abs() - (0.5 - r);
                    let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
                    if d <= 0.0 {
                        cov_bg += 1.0;
                        let dc = ((px - 0.5).powi(2) + (py - 0.5).powi(2)).sqrt();
                        if (dc - 0.27).abs() <= 0.045 || dc <= 0.115 {
                            cov_w += 1.0;
                        }
                        if ((px - 0.79).powi(2) + (py - 0.21).powi(2)).sqrt() <= 0.075 {
                            cov_r += 1.0;
                        }
                    }
                }
            }
            let n = (SS * SS) as f32;
            let (a, w, rr) = (cov_bg / n, cov_w / n, cov_r / n);
            let mut c = accent;
            for k in 0..3 {
                c[k] = c[k] * (1.0 - w - rr).max(0.0) + 255.0 * w + [255.0, 90.0, 90.0][k] * rr;
            }
            let i = ((y * size + x) * 4) as usize;
            out[i] = c[0].min(255.0) as u8;
            out[i + 1] = c[1].min(255.0) as u8;
            out[i + 2] = c[2].min(255.0) as u8;
            out[i + 3] = (a * 255.0) as u8;
        }
    }
    out
}
