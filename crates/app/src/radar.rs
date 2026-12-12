//! Radar canvas: map image, zoom (wheel) and pan (drag), world → screen transform.

use demolens_core::config::Paths;
use demolens_core::demo::Vec3;
use demolens_core::maps::{self, MapMeta, RADAR_PX};
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Response, Sense, Stroke, Vec2, pos2, vec2};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq)]
pub enum Download {
    Idle,
    Running,
    Done,
    Failed(String),
}

/// Radar textures, loaded once per map and level. Downloads the image pack on first need.
pub struct RadarImages {
    paths: Paths,
    textures: HashMap<(String, bool), Option<egui::TextureHandle>>,
    pub state: Arc<Mutex<Download>>,
}

impl RadarImages {
    pub fn new(paths: Paths) -> Self {
        let state = if maps::have_radars(&paths) { Download::Done } else { Download::Idle };
        RadarImages { paths, textures: HashMap::new(), state: Arc::new(Mutex::new(state)) }
    }

    pub fn start_download(&self, ctx: &egui::Context) {
        let mut st = self.state.lock().unwrap();
        if matches!(*st, Download::Running) {
            return;
        }
        *st = Download::Running;
        drop(st);
        let state = self.state.clone();
        let paths = self.paths.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = maps::download_radars(&paths);
            *state.lock().unwrap() = match r {
                Ok(_) => Download::Done,
                Err(e) => Download::Failed(e.to_string()),
            };
            ctx.request_repaint();
        });
    }

    pub fn texture(&mut self, ctx: &egui::Context, map: &str, lower: bool) -> Option<egui::TextureId> {
        let key = (map.to_string(), lower);
        if let Some(Some(t)) = self.textures.get(&key) {
            return Some(t.id());
        }
        let state = self.state.lock().unwrap().clone();
        if state == Download::Idle {
            self.start_download(ctx);
            return None;
        }
        if state != Download::Done {
            return None;
        }
        if self.textures.contains_key(&key) {
            return None; // tried, no image for this map
        }
        let tex = maps::radar_image(&self.paths, map, lower).and_then(|p| std::fs::read(p).ok()).and_then(|b| image::load_from_memory(&b).ok()).map(|img| {
            let img = img.to_rgba8();
            let (w, h) = img.dimensions();
            let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
            ctx.load_texture(format!("radar-{map}-{lower}"), ci, egui::TextureOptions::LINEAR)
        });
        let id = tex.as_ref().map(|t| t.id());
        self.textures.insert(key, tex);
        id
    }
}

#[derive(Debug, Clone)]
pub struct RadarState {
    pub zoom: f32,
    /// Radar pixel shown at the canvas centre.
    pub center: Vec2,
    pub lower: bool,
}

impl Default for RadarState {
    fn default() -> Self {
        RadarState { zoom: 1.0, center: vec2(RADAR_PX / 2.0, RADAR_PX / 2.0), lower: false }
    }
}

impl RadarState {
    /// Centre on a set of world points and zoom so that they fit with some margin.
    pub fn fit(&mut self, meta: &MapMeta, pts: &[Vec3]) {
        let pts: Vec<(f32, f32)> = pts.iter().filter(|p| p.is_valid()).map(|p| meta.to_px(p.x, p.y)).collect();
        if pts.is_empty() {
            return;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (x, y) in &pts {
            x0 = x0.min(*x);
            y0 = y0.min(*y);
            x1 = x1.max(*x);
            y1 = y1.max(*y);
        }
        self.center = vec2((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let span = (x1 - x0).max(y1 - y0).max(60.0) * 1.6;
        self.zoom = (RADAR_PX / span).clamp(1.0, 8.0);
    }
}

#[derive(Clone)]
pub struct Canvas {
    pub rect: Rect,
    pub meta: MapMeta,
    /// Screen pixels per radar pixel.
    pub scale: f32,
    pub center: Vec2,
    pub lower: bool,
}

impl Canvas {
    pub fn px_to_screen(&self, px: f32, py: f32) -> Pos2 {
        self.rect.center() + (vec2(px, py) - self.center) * self.scale
    }
    pub fn xy(&self, x: f32, y: f32) -> Pos2 {
        let (px, py) = self.meta.to_px(x, y);
        self.px_to_screen(px, py)
    }
    pub fn world(&self, v: Vec3) -> Pos2 {
        self.xy(v.x, v.y)
    }
    /// World units → screen pixels.
    pub fn units(&self, u: f32) -> f32 {
        u / self.meta.scale * self.scale
    }
    /// Is this height on the level currently shown? (always true for one-level maps)
    pub fn on_level(&self, z: f32) -> bool {
        !z.is_finite() || self.meta.lower_z.is_none() || self.meta.is_lower(z) == self.lower
    }
    /// Marker size that grows a little with zoom.
    pub fn dot(&self, base: f32) -> f32 {
        base * (self.scale * RADAR_PX / self.rect.width().min(self.rect.height())).sqrt().clamp(0.8, 2.2)
    }
}

/// Draw the radar background and handle zoom/pan. Draw overlays with the returned painter (clipped).
pub fn show(ui: &mut egui::Ui, imgs: &mut RadarImages, meta: &MapMeta, st: &mut RadarState, size: Vec2) -> (Response, Painter, Canvas) {
    let side = size.x.min(size.y).max(200.0);
    let (resp, painter) = ui.allocate_painter(vec2(size.x.max(side), side), Sense::click_and_drag());
    let rect = Rect::from_center_size(resp.rect.center(), vec2(side, side));
    let base = side / RADAR_PX;
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            let old = st.zoom;
            st.zoom = (st.zoom * (1.0 + scroll * 0.0025)).clamp(1.0, 8.0);
            if let Some(hp) = resp.hover_pos() {
                let px = st.center + (hp - rect.center()) / (base * old);
                st.center = px - (hp - rect.center()) / (base * st.zoom);
            }
        }
    }
    if resp.dragged() {
        st.center -= resp.drag_delta() / (base * st.zoom);
    }
    if resp.double_clicked() {
        let lower = st.lower;
        *st = RadarState { lower, ..Default::default() };
    }
    let painter = painter.with_clip_rect(rect);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(16, 17, 20));
    let canvas = Canvas { rect, meta: meta.clone(), scale: base * st.zoom, center: st.center, lower: st.lower };
    match imgs.texture(ui.ctx(), &meta.name, st.lower) {
        Some(tex) => {
            let img = Rect::from_min_max(canvas.px_to_screen(0.0, 0.0), canvas.px_to_screen(RADAR_PX, RADAR_PX));
            painter.image(tex, img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_gray(200));
        }
        None => {
            // grid instead of the picture
            let step = 128.0;
            let mut v = 0.0;
            while v <= RADAR_PX {
                let a = canvas.px_to_screen(v, 0.0);
                let b = canvas.px_to_screen(v, RADAR_PX);
                painter.line_segment([a, b], Stroke::new(1.0_f32, Color32::from_gray(34)));
                let a = canvas.px_to_screen(0.0, v);
                let b = canvas.px_to_screen(RADAR_PX, v);
                painter.line_segment([a, b], Stroke::new(1.0_f32, Color32::from_gray(34)));
                v += step;
            }
            let msg = match imgs.state.lock().unwrap().clone() {
                Download::Running | Download::Idle => "загружаю картинки радаров…".to_string(),
                Download::Failed(e) => format!("радары не загрузились: {e}"),
                Download::Done => format!("нет картинки для {}", meta.name),
            };
            painter.text(rect.left_top() + vec2(10.0, 10.0), egui::Align2::LEFT_TOP, msg, egui::FontId::proportional(13.0), Color32::from_gray(150));
        }
    }
    (resp, painter, canvas)
}

/// Small "X" marker.
pub fn cross(p: &Painter, at: Pos2, r: f32, stroke: Stroke) {
    p.line_segment([at + vec2(-r, -r), at + vec2(r, r)], stroke);
    p.line_segment([at + vec2(-r, r), at + vec2(r, -r)], stroke);
}

/// View direction from a yaw (degrees, CS convention: 0 = +x, 90 = +y; screen y is flipped).
pub fn dir(yaw: f32) -> Vec2 {
    let r = yaw.to_radians();
    vec2(r.cos(), -r.sin())
}
