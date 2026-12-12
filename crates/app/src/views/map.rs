//! Map: presence heatmap, kills, deaths, opening duels and grenades on the radar, with filters.

use super::{Loaded, Nav};
use crate::radar::{self, RadarImages, RadarState};
use crate::theme::{self, BAD, GOOD, MUTED, WARN};
use demolens_core::demo::{Pid, Side};
use demolens_core::maps::RADAR_PX;
use eframe::egui::{self, Color32, Pos2, RichText, Stroke, vec2};

const GRID: usize = 128;
/// The latest second a round can reach: 1:55, then a plant at the last moment and 40 s of the bomb.
const T_MAX: f32 = 175.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Me,
    All,
}

pub struct MapState {
    pub radar: RadarState,
    pub heat: bool,
    pub kills: bool,
    pub deaths: bool,
    pub openings: bool,
    pub nades: bool,
    pub who: Who,
    pub side: Option<Side>,
    pub t: [f32; 2],
    pub rounds: [u16; 2],
    cache: Option<(String, Vec<u32>, u32)>,
}

impl MapState {
    pub fn new(l: &Loaded) -> Self {
        MapState {
            radar: RadarState::default(),
            heat: true,
            kills: true,
            deaths: true,
            openings: false,
            nades: false,
            who: Who::Me,
            side: None,
            t: [0.0, T_MAX],
            rounds: [1, l.m.rounds.len().max(1) as u16],
            cache: None,
        }
    }
}

struct Marker {
    pos: Pos2,
    text: String,
    round: u16,
    tick: i32,
}

pub fn ui(ui: &mut egui::Ui, l: &Loaded, focus: Pid, st: &mut MapState, radars: &mut RadarImages) -> Option<Nav> {
    let Some(meta) = l.meta.clone() else {
        ui.label(format!("Для карты {} нет координат радара.", l.m.meta.map));
        return None;
    };
    let m = &l.m;
    let mut nav = None;
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(250.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Чьи данные").strong());
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut st.who, Who::Me, l.name(focus));
                    ui.selectable_value(&mut st.who, Who::All, "все 10");
                });
                ui.label(RichText::new("Сторона").strong());
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut st.side, None, "обе");
                    ui.selectable_value(&mut st.side, Some(Side::T), RichText::new("T").color(theme::T_COL));
                    ui.selectable_value(&mut st.side, Some(Side::CT), RichText::new("CT").color(theme::CT_COL));
                });
                ui.label(RichText::new("Время раунда, с").strong());
                ui.add(egui::Slider::new(&mut st.t[0], 0.0..=T_MAX).text("от").integer());
                ui.add(egui::Slider::new(&mut st.t[1], 0.0..=T_MAX).text("до").integer());
                let n = m.rounds.len().max(1) as u16;
                ui.label(RichText::new("Раунды").strong());
                ui.add(egui::Slider::new(&mut st.rounds[0], 1..=n).text("с"));
                ui.add(egui::Slider::new(&mut st.rounds[1], 1..=n).text("по"));
                if st.t[0] > st.t[1] {
                    st.t.swap(0, 1);
                }
                if st.rounds[0] > st.rounds[1] {
                    st.rounds.swap(0, 1);
                }
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Слои").strong());
                ui.checkbox(&mut st.heat, "где проводил время");
                if st.heat {
                    heat_scale(ui);
                }
                ui.checkbox(&mut st.kills, RichText::new("● убийства").color(GOOD));
                ui.checkbox(&mut st.deaths, RichText::new("✖ смерти").color(BAD));
                ui.checkbox(&mut st.openings, RichText::new("◎ первые дуэли раунда").color(WARN));
                ui.checkbox(&mut st.nades, "гранаты (полёт и место взрыва)");
                if meta.lower_z.is_some() {
                    ui.separator();
                    ui.checkbox(&mut st.radar.lower, "нижний уровень");
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new("колесо — зум, перетаскивание — сдвиг, двойной клик — сброс; клик по отметке — открыть момент в повторе").small().color(MUTED));
        });
        let size = ui.available_size();
        let (resp, painter, cv) = radar::show(ui, radars, &meta, &mut st.radar, size);
        let (who, side, t_range, rounds) = (st.who, st.side, st.t, st.rounds);
        let in_filter = |p: Pid, round: u16, tick: i32| -> bool {
            if round < rounds[0] || round > rounds[1] {
                return false;
            }
            if let Some(s) = side
                && l.side(p, round) != Some(s) {
                    return false;
                }
            let Some(r) = m.round(round) else { return false };
            let secs = r.secs(tick);
            secs >= t_range[0] && secs <= t_range[1]
        };
        let mine = |p: Option<Pid>| match who {
            Who::Me => p == Some(focus),
            Who::All => p.is_some(),
        };

        // heatmap
        if st.heat {
            let key = format!("{focus}{who:?}{side:?}{t_range:?}{rounds:?}{}", st.radar.lower);
            if st.cache.as_ref().is_none_or(|c| c.0 != key) {
                let mut grid = vec![0u32; GRID * GRID];
                let tl = &m.timeline;
                for r in m.rounds.iter().filter(|r| r.num >= rounds[0] && r.num <= rounds[1]) {
                    let from = r.freeze_end + (t_range[0] * 64.0) as i32;
                    let to = (r.freeze_end + (t_range[1] * 64.0) as i32).min(r.end);
                    for p in 0..m.players.len() as Pid {
                        if !mine(Some(p)) || side.is_some_and(|s| r.sides.get(p as usize).copied().flatten() != Some(s)) {
                            continue;
                        }
                        let t = &tl.tracks[p as usize];
                        for f in tl.frame_range(from, to).step_by(4) {
                            if !t.alive(f) || !cv.on_level(t.z[f]) {
                                continue;
                            }
                            let (px, py) = meta.to_px(t.x[f], t.y[f]);
                            let (gx, gy) = ((px / RADAR_PX * GRID as f32) as isize, (py / RADAR_PX * GRID as f32) as isize);
                            if gx >= 0 && gy >= 0 && (gx as usize) < GRID && (gy as usize) < GRID {
                                grid[gy as usize * GRID + gx as usize] += 1;
                            }
                        }
                    }
                }
                let max = grid.iter().copied().max().unwrap_or(0);
                st.cache = Some((key, grid, max));
            }
            if let Some((_, grid, max)) = &st.cache {
                let lmax = ((*max).max(1) as f32).ln_1p();
                let cell = RADAR_PX / GRID as f32;
                for gy in 0..GRID {
                    for gx in 0..GRID {
                        let c = grid[gy * GRID + gx];
                        if c == 0 {
                            continue;
                        }
                        let v = (c as f32).ln_1p() / lmax;
                        let a = cv.px_to_screen(gx as f32 * cell, gy as f32 * cell);
                        let b = cv.px_to_screen((gx + 1) as f32 * cell, (gy + 1) as f32 * cell);
                        painter.rect_filled(egui::Rect::from_min_max(a, b), 0.0, heat_color(v));
                    }
                }
            }
        }

        let mut markers: Vec<Marker> = vec![];
        let first_kill_of_round = |round: u16| m.events.kills.iter().filter(|k| k.round == round && k.attacker.is_some_and(|a| a != k.victim)).min_by_key(|k| k.tick).map(|k| k.tick);
        for k in &m.events.kills {
            if k.attacker == Some(k.victim) {
                continue;
            }
            let opening = first_kill_of_round(k.round) == Some(k.tick);
            let (Some(av), Some(vv)) = (k.attacker_snap.as_ref(), k.victim_snap.as_ref()) else { continue };
            let label = format!(
                "р{} {} — {} → {} ({}{})",
                k.round,
                l.round_time(k.round, k.tick),
                k.attacker.map(|a| l.name(a)).unwrap_or("?"),
                l.name(k.victim),
                demolens_core::analysis::weapons::display(&k.weapon),
                if k.headshot { ", в голову" } else { "" }
            );
            let kill_mine = mine(k.attacker) && k.attacker.is_some_and(|a| in_filter(a, k.round, k.tick));
            let death_mine = mine(Some(k.victim)) && in_filter(k.victim, k.round, k.tick);
            let a = cv.world(av.pos);
            let v = cv.world(vv.pos);
            if st.kills && kill_mine && cv.on_level(av.pos.z) {
                painter.line_segment([a, v], Stroke::new(1.0_f32, GOOD.gamma_multiply(0.35)));
                painter.circle_filled(a, cv.dot(3.5), GOOD);
                painter.circle_stroke(a, cv.dot(3.5), Stroke::new(1.0_f32, Color32::BLACK));
                markers.push(Marker { pos: a, text: label.clone(), round: k.round, tick: k.tick });
            }
            if st.deaths && death_mine && cv.on_level(vv.pos.z) {
                painter.line_segment([a, v], Stroke::new(1.0_f32, BAD.gamma_multiply(0.35)));
                radar::cross(&painter, v, cv.dot(4.0), Stroke::new(2.2_f32, BAD));
                markers.push(Marker { pos: v, text: label.clone(), round: k.round, tick: k.tick });
            }
            if st.openings && opening && (kill_mine || death_mine) {
                let at = if kill_mine { a } else { v };
                painter.circle_stroke(at, cv.dot(8.0), Stroke::new(2.0_f32, WARN));
                markers.push(Marker { pos: at, text: format!("первая дуэль: {label}"), round: k.round, tick: k.tick });
            }
        }
        if st.nades {
            for g in &m.grenades {
                if !mine(g.thrower) || !g.thrower.is_some_and(|p| in_filter(p, g.round, g.start_tick)) {
                    continue;
                }
                let col = theme::grenade_color(g.kind);
                let pts: Vec<Pos2> = g.points.iter().map(|(_, p)| cv.world(*p)).collect();
                if pts.len() >= 2 {
                    painter.add(egui::Shape::line(pts.clone(), Stroke::new(1.2_f32, col.gamma_multiply(0.45))));
                }
                if let Some(end) = pts.last() {
                    painter.circle_filled(*end, cv.dot(3.0), col);
                    markers.push(Marker {
                        pos: *end,
                        text: format!("р{} {} — {} ({})", g.round, l.round_time(g.round, g.start_tick), g.kind.label_ru(), g.thrower.map(|p| l.name(p)).unwrap_or("?")),
                        round: g.round,
                        tick: g.start_tick,
                    });
                }
            }
        }
        // hover / click on markers
        if let Some(hp) = resp.hover_pos()
            && let Some(mk) = markers.iter().filter(|mk| mk.pos.distance(hp) < 9.0).min_by(|a, b| a.pos.distance(hp).total_cmp(&b.pos.distance(hp))) {
                painter.circle_stroke(mk.pos, 9.0, Stroke::new(1.5_f32, Color32::WHITE));
                let text = mk.text.clone();
                resp.clone().on_hover_ui_at_pointer(|ui| {
                    ui.label(text);
                    ui.label(RichText::new("клик — открыть в повторе").small().color(MUTED));
                });
                if resp.clicked() {
                    nav = Some(Nav::Replay { round: mk.round, tick: mk.tick });
                }
            }
        painter.text(
            cv.rect.left_bottom() + vec2(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            format!("{} · отметок: {}", theme::pretty_map(&meta.name), markers.len()),
            egui::FontId::proportional(12.0),
            Color32::from_gray(170),
        );
    });
    nav
}

/// What the heatmap colours mean.
fn heat_scale(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("мало").small().color(MUTED));
        let (rect, _) = ui.allocate_exact_size(vec2(110.0, 8.0), egui::Sense::hover());
        const STEPS: usize = 22;
        let w = rect.width() / STEPS as f32;
        for i in 0..STEPS {
            let at = rect.min + vec2(i as f32 * w, 0.0);
            ui.painter().rect_filled(egui::Rect::from_min_size(at, vec2(w, rect.height())), 0.0, heat_color(i as f32 / (STEPS - 1) as f32));
        }
        ui.label(RichText::new("много").small().color(MUTED));
    });
}

/// 0..1 → transparent blue → green → yellow → red.
pub fn heat_color(v: f32) -> Color32 {
    let v = v.clamp(0.0, 1.0);
    let (r, g, b) = if v < 0.33 {
        let t = v / 0.33;
        (0.1, 0.4 + 0.5 * t, 1.0 - 0.6 * t)
    } else if v < 0.66 {
        let t = (v - 0.33) / 0.33;
        (0.1 + 0.9 * t, 0.9, 0.4 - 0.4 * t)
    } else {
        let t = (v - 0.66) / 0.34;
        (1.0, 0.9 - 0.7 * t, 0.0)
    };
    let a = 0.25 + 0.55 * v;
    Color32::from_rgba_unmultiplied((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, (a * 255.0) as u8)
}
