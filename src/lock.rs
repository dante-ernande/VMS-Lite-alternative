//! Tela de senha e o cartão "Segurança" das Configurações.

use egui::{vec2, Color32, RichText, Ui};

use crate::app::{App, Tab};
use crate::i18n::tr;
use crate::security::{hash_password, verify_password};
use crate::theme::semi;

/// Pede a senha. `admin`: só Dispositivos/Configurações (dá para voltar).
pub fn screen(app: &mut App, ctx: &egui::Context, admin: bool) {
    let p = app.pal;
    egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg)).show(ctx, |ui| {
        ui.add_space(ui.available_height() * 0.3);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(format!("🔒  {}", tr("Digite a senha do VMS Lite"))).font(semi(18.0)));
            ui.add_space(10.0);
            let r = ui.add(egui::TextEdit::singleline(&mut app.lock_input).password(true).desired_width(240.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !enter && ui.memory(|m| m.focused().is_none()) {
                r.request_focus();
            }
            ui.add_space(6.0);
            let ok = ui
                .add(egui::Button::new(RichText::new(tr("Entrar")).color(Color32::WHITE)).fill(p.accent).min_size(vec2(240.0, 30.0)))
                .clicked();
            if ok || enter {
                if verify_password(&app.lock_input, &app.cfg.lock_hash) {
                    app.admin_unlocked = admin;
                    app.unlocked = true;
                    app.lock_error = false;
                } else {
                    app.lock_error = true;
                }
                app.lock_input.clear();
            }
            if app.lock_error {
                ui.label(RichText::new(tr("Senha incorreta")).color(p.bad));
            }
            if admin && ui.button(tr("Voltar ao vivo")).clicked() {
                app.tab = Tab::Live;
                app.lock_input.clear();
                app.lock_error = false;
            }
        });
    });
}

/// Criar, trocar ou remover a senha (já dentro das Configurações liberadas).
pub fn settings(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let has = !app.cfg.lock_hash.is_empty();
    ui.label(if has { tr("Senha do app ativa") } else { tr("Sem senha: qualquer pessoa neste PC pode mudar as câmeras") });
    ui.horizontal(|ui| {
        let hint = tr("nova senha (mínimo 4)");
        ui.add(egui::TextEdit::singleline(&mut app.lock_new).password(true).hint_text(hint).desired_width(180.0));
        let label = if has { tr("Trocar senha") } else { tr("Definir senha") };
        if ui.add_enabled(app.lock_new.chars().count() >= 4, egui::Button::new(label)).clicked() {
            if let Some(h) = hash_password(&app.lock_new) {
                app.cfg.lock_hash = h;
                // quem acabou de definir continua dentro
                app.unlocked = true;
                app.admin_unlocked = true;
                app.lock_new.clear();
                app.toast(tr("Senha salva"));
            }
        }
        if has && ui.button(tr("Remover senha")).clicked() {
            app.cfg.lock_hash.clear();
            app.cfg.lock_open = false;
        }
    });
    ui.add_enabled_ui(has, |ui| {
        ui.checkbox(&mut app.cfg.lock_open, tr("Pedir a senha também para abrir o app"));
    });
    ui.label(RichText::new(tr("As senhas das câmeras são gravadas cifradas pelo Windows.")).size(12.0).color(p.dim));
}
