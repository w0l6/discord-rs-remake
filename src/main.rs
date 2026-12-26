#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod demo;
mod journal;
mod members;
mod model;
mod net;
mod plugins;
mod proto;
mod quests;
mod store;
mod upload;
mod ui;
mod voice;

use eframe::egui;

fn main() -> eframe::Result {
    let demo = std::env::args().any(|a| a == "--demo");
    if let Some(d) = dirs::config_dir().filter(|_| !demo) {
        journal::init(&d.join("FaultCord"));
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("FaultCord")
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([820.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native("FaultCord", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, demo)))))
}
