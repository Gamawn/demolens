//! Colours, fonts, small formatting helpers and reusable bits of UI.

use demolens_core::analysis::insights::Severity;
use demolens_core::demo::{GrenadeKind, Side};
use eframe::egui::{self, Color32, RichText, Stroke};

pub const T_COL: Color32 = Color32::from_rgb(234, 166, 72);
pub const CT_COL: Color32 = Color32::from_rgb(96, 164, 236);
pub const GOOD: Color32 = Color32::from_rgb(112, 204, 124);
pub const BAD: Color32 = Color32::from_rgb(236, 98, 92);
pub const WARN: Color32 = Color32::from_rgb(236, 192, 84);
pub const INFO: Color32 = Color32::from_rgb(150, 170, 200);
pub const MUTED: Color32 = Color32::from_gray(140);
pub const ACCENT: Color32 = Color32::from_rgb(64, 196, 180);
pub const PANEL: Color32 = Color32::from_rgb(26, 28, 32);
pub const CARD: Color32 = Color32::from_rgb(34, 37, 42);

pub fn side_color(s: Option<Side>) -> Color32 {
    match s {
        Some(Side::T) => T_COL,
        Some(Side::CT) => CT_COL,
        None => MUTED,
    }
}

pub fn severity_color(s: Severity) -> Color32 {
    match s {
        Severity::Bad => BAD,
        Severity::Warn => WARN,
        Severity::Info => INFO,
        Severity::Good => GOOD,
    }
}

pub fn severity_mark(s: Severity) -> &'static str {
    match s {
        Severity::Bad => "✖",
        Severity::Warn => "⚠",
        Severity::Info => "ℹ",
        Severity::Good => "✔",
    }
}

pub fn grenade_color(k: GrenadeKind) -> Color32 {
    match k {
        GrenadeKind::Smoke => Color32::from_rgb(200, 200, 200),
        GrenadeKind::Flash => Color32::from_rgb(250, 240, 140),
        GrenadeKind::He => Color32::from_rgb(240, 110, 80),
        GrenadeKind::Molotov => Color32::from_rgb(255, 150, 40),
        GrenadeKind::Decoy => Color32::from_rgb(140, 200, 140),
    }
}

pub fn pretty_map(map: &str) -> String {
    let s = map.trim_start_matches("de_").trim_start_matches("cs_");
    match s {
        "dust2" => "Dust II".into(),
        _ => {
            let mut c = s.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

pub fn opt(v: Option<f32>, unit: &str, decimals: usize) -> String {
    match v {
        Some(x) => format!("{x:.decimals$}{unit}"),
        None => "—".into(),
    }
}

pub fn mmss(secs: f32) -> String {
    let s = secs.max(0.0) as i32;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-symbol", "seguisym.ttf")] {
        if let Ok(bytes) = std::fs::read(windir.join("Fonts").join(file)) {
            fonts.font_data.insert(name.into(), egui::FontData::from_owned(bytes).into());
            let fam = fonts.families.entry(egui::FontFamily::Proportional).or_default();
            if name == "segoe" {
                fam.insert(0, name.into());
            } else {
                fam.push(name.into());
            }
        }
    }
    ctx.set_fonts(fonts);
    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = CARD;
    v.extreme_bg_color = Color32::from_rgb(18, 19, 22);
    v.faint_bg_color = Color32::from_rgb(31, 33, 38);
    v.selection.bg_fill = Color32::from_rgb(40, 110, 104);
    v.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(160, 240, 228));
    v.hyperlink_color = ACCENT;
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.5));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::proportional(21.0));
    });
}

/// A dark rounded box.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new().fill(CARD).corner_radius(6.0).inner_margin(10.0).show(ui, |ui| left_aligned(ui, add)).inner
}

/// `ui.columns` justifies: wrapped text gets wide gaps between the words. Keep the full width, but
/// align the contents to the left.
pub fn left_aligned<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if !ui.layout().horizontal_justify() {
        return add(ui);
    }
    ui.set_min_width(ui.available_width());
    ui.with_layout(egui::Layout::top_down(egui::Align::Min), add).inner
}

/// Big number with a caption and an optional comparison line.
pub fn stat(ui: &mut egui::Ui, caption: &str, value: String, color: Option<Color32>, sub: Option<String>) -> egui::Response {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(140.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(caption).small().color(MUTED));
                ui.label(RichText::new(value).size(22.0).strong().color(color.unwrap_or(Color32::from_gray(230))));
                // an empty line keeps all cards of a row equally high
                ui.label(RichText::new(sub.unwrap_or_else(|| " ".into())).small().color(MUTED));
            });
        })
        .response
}

/// Colour for "mine vs others": better is green, worse is red (`higher_better` sets the direction).
pub fn compare_color(mine: Option<f32>, others: Option<f32>, higher_better: bool) -> Option<Color32> {
    let (m, o) = (mine?, others?);
    if o.abs() < 1e-6 {
        return None;
    }
    let r = if higher_better { m / o } else { o / m.max(1e-6) };
    Some(if r >= 1.1 {
        GOOD
    } else if r <= 0.85 {
        BAD
    } else {
        Color32::from_gray(230)
    })
}

/// The window icon: a crosshair over a radar circle, drawn in code.
pub fn icon() -> egui::IconData {
    let n = 64usize;
    let mut rgba = vec![0u8; n * n * 4];
    let c = (n as f32 - 1.0) / 2.0;
    for y in 0..n {
        for x in 0..n {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let d = (dx * dx + dy * dy).sqrt();
            let i = (y * n + x) * 4;
            let mut px = [0u8, 0, 0, 0];
            if d <= 30.0 {
                px = [30, 36, 42, 255];
            }
            if (d - 29.0).abs() < 1.6 || (d - 16.0).abs() < 1.0 {
                px = [64, 196, 180, 255];
            }
            let on_cross = (dx.abs() < 1.5 && dy.abs() > 6.0 && dy.abs() < 24.0) || (dy.abs() < 1.5 && dx.abs() > 6.0 && dx.abs() < 24.0);
            if on_cross {
                px = [236, 240, 240, 255];
            }
            if d < 2.5 {
                px = [236, 98, 92, 255];
            }
            rgba[i..i + 4].copy_from_slice(&px);
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}
