#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod export;
mod radar;
mod theme;
mod trends;
mod views;

use demolens_core::config::Paths;
use eframe::egui;
use std::path::PathBuf;

pub struct Args {
    pub data_dir: Option<PathBuf>,
    /// Walk through the screens, save a PNG of each into this folder and exit.
    pub shots: Option<PathBuf>,
    /// Demo files to import on start.
    pub import: Vec<PathBuf>,
}

fn parse_args() -> Args {
    let mut a = Args { data_dir: None, shots: None, import: vec![] };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--data-dir" => a.data_dir = it.next().map(PathBuf::from),
            "--shots" => a.shots = it.next().map(PathBuf::from),
            _ if demolens_core::demo::source::is_demo_name(&arg) => a.import.push(PathBuf::from(arg)),
            _ => {}
        }
    }
    a
}

fn main() -> eframe::Result<()> {
    let args = parse_args();
    let paths = Paths::resolve(args.data_dir.as_deref());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("demolens — разбор демок CS2")
            .with_inner_size([1480.0, 940.0])
            .with_min_inner_size([1100.0, 680.0])
            .with_icon(std::sync::Arc::new(theme::icon()))
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("demolens", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, paths, args)))))
}
