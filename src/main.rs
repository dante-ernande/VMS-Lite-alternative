#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! VMS Lite — monitor de câmeras IP leve e rápido.

mod app;
mod audio;
mod gpu;
mod config;
mod onvif;
mod pages;
mod panels;
mod perf;
mod theme;
mod live;
mod video;

use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut screenshot: Option<PathBuf> = None;
    while let Some(a) = args.next() {
        if a == "--screenshot" {
            screenshot = args.next().map(PathBuf::from);
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("VMS Lite")
            .with_inner_size([1440.0, 860.0])
            .with_min_inner_size([980.0, 600.0]),
        vsync: true,
        ..Default::default()
    };
    eframe::run_native(
        "VMS Lite",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, screenshot)))),
    )
}
