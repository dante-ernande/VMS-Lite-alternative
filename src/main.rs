#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! VMS Lite — monitor de câmeras IP leve e rápido.

mod alerts;
mod app;
mod diag;
mod audio;
mod gpu;
mod gpustat;
mod i18n;
mod lock;
mod motion;
mod security;
mod storage;
mod icon;
mod config;
mod export;
mod onvif;
mod pages;
mod panels;
mod perf;
mod theme;
mod tray;
mod live;
mod video;

use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    diag::install_panic_hook();
    let mut args = std::env::args().skip(1);
    let mut screenshot: Option<PathBuf> = None;
    let mut minimized = false;
    while let Some(a) = args.next() {
        if a == "--screenshot" {
            screenshot = args.next().map(PathBuf::from);
        } else if a == "--minimized" {
            minimized = true;
        }
    }
    // duas cópias gravariam e avisariam em dobro, e uma apagaria as
    // configurações da outra
    if screenshot.is_none() && !tray::claim_instance(!minimized) {
        return Ok(());
    }
    let icon = egui::IconData { rgba: theme::app_icon_rgba(64), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("VMS Lite")
            .with_inner_size([1440.0, 860.0])
            .with_min_inner_size([980.0, 600.0])
            .with_icon(std::sync::Arc::new(icon)),
        vsync: true,
        ..Default::default()
    };
    eframe::run_native(
        "VMS Lite",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, screenshot, minimized)))),
    )
}
