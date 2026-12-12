//! "Для нейросети": hand the JSON export over as a file or through the clipboard.

use crate::theme;
use demolens_core::config::Paths;
use demolens_core::{export, pipeline};
use eframe::egui::{self, RichText};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Save,
    Copy,
}

/// The two ways out, for a menu. `what` names the contents.
pub fn choices(ui: &mut egui::Ui, what: &str) -> Option<How> {
    let mut how = None;
    ui.label(RichText::new(what).small().color(theme::MUTED));
    if ui.button("Сохранить файл и показать в папке").clicked() {
        how = Some(How::Save);
    }
    if ui.button("Скопировать в буфер обмена").clicked() {
        how = Some(How::Copy);
    }
    if how.is_some() {
        ui.close_menu();
    }
    how
}

/// What the last export ended with; fades out by itself.
pub struct Note {
    pub text: String,
    pub ok: bool,
    at: Instant,
}

impl Note {
    pub fn new(ok: bool, text: impl Into<String>) -> Self {
        Note { text: text.into(), ok, at: Instant::now() }
    }
    pub fn show(&self, ui: &mut egui::Ui) {
        let left = Duration::from_secs(20).saturating_sub(self.at.elapsed());
        if !left.is_zero() {
            ui.label(RichText::new(&self.text).small().color(if self.ok { theme::GOOD } else { theme::BAD }));
            ui.ctx().request_repaint_after(left);
        }
    }
}

pub fn deliver(ctx: &egui::Context, paths: &Paths, how: How, name: &str, text: String) -> Note {
    let size = format!("{} КБ, примерно {} тыс. токенов", text.len() / 1024, export::tokens(&text).div_ceil(1000));
    match how {
        How::Copy => {
            ctx.copy_text(text);
            Note::new(true, format!("JSON скопирован ({size}) — вставь его в чат с нейросетью, задание уже внутри"))
        }
        How::Save => match export::save(paths, name, &text) {
            Ok(path) => {
                pipeline::reveal(&path);
                Note::new(true, format!("Сохранено: {} ({size}) — приложи файл к чату с нейросетью, задание уже внутри", path.display()))
            }
            Err(e) => Note::new(false, format!("Файл не сохранился: {e:#}")),
        },
    }
}
