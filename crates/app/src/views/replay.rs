//! 2D replay: players with view direction, HP, weapons, grenades, smokes and fire, bomb, kill feed,
//! a scrubber with markers, 0.25–8× speed.

use super::{Loaded, Nav};
use crate::radar::{self, RadarImages, RadarState};
use crate::theme::{self, BAD, GOOD, MUTED};
use demolens_core::analysis::weapons;
use demolens_core::demo::{Bomb, BombAction, GrenadeKind, Pid, Round, Side, UtilPhase, flag};
use eframe::egui::{self, Color32, Pos2, RichText, Sense, Stroke, vec2};

pub struct ReplayState {
    pub radar: RadarState,
    pub round: u16,
    pub tick: f64,
    pub playing: bool,
    pub speed: f32,
    pub names: bool,
}

impl Default for ReplayState {
    fn default() -> Self {
        ReplayState { radar: RadarState::default(), round: 1, tick: 0.0, playing: false, speed: 1.0, names: true }
    }
}

impl ReplayState {
    pub fn jump(&mut self, l: &Loaded, round: u16, tick: i32) {
        if let Some(r) = l.m.round(round) {
            self.round = round;
            self.tick = (tick - 3 * 64).max(r.freeze_end) as f64;
            self.playing = true;
        }
    }
    fn set_round(&mut self, r: &Round) {
        self.round = r.num;
        self.tick = r.freeze_end as f64;
    }
}

pub fn ui(ui: &mut egui::Ui, l: &Loaded, focus: Pid, st: &mut ReplayState, radars: &mut RadarImages) -> Option<Nav> {
    let m = &l.m;
    let Some(meta) = l.meta.clone() else {
        ui.label(format!("Для карты {} нет координат радара.", m.meta.map));
        return None;
    };
    let Some(r) = m.round(st.round).or(m.rounds.first()).cloned() else {
        ui.label("В демке нет раундов.");
        return None;
    };
    if st.round != r.num {
        st.set_round(&r);
    }
    let (start, end) = (r.freeze_end as f64, r.window_end as f64);
    st.tick = st.tick.clamp(start, end);
    // playback and keys
    if st.playing {
        let dt = ui.input(|i| i.stable_dt).min(0.1) as f64;
        st.tick += dt * 64.0 * st.speed as f64;
        if st.tick >= end {
            st.tick = end;
            st.playing = false;
        }
        ui.ctx().request_repaint();
    }
    if !ui.ctx().wants_keyboard_input() {
        ui.input(|i| {
            if i.key_pressed(egui::Key::Space) {
                st.playing = !st.playing;
            }
            if i.key_pressed(egui::Key::ArrowLeft) {
                st.tick = (st.tick - 5.0 * 64.0).max(start);
            }
            if i.key_pressed(egui::Key::ArrowRight) {
                st.tick = (st.tick + 5.0 * 64.0).min(end);
            }
        });
    }
    let now = st.tick as i32;
    let tl = &m.timeline;
    let range = tl.frame_range(r.freeze_end, r.window_end);
    if range.is_empty() {
        ui.label("Для этого раунда нет кадров.");
        return None;
    }
    let f = tl.frame_at(now).filter(|f| range.contains(f)).unwrap_or(range.start);

    let avail = ui.available_size();
    ui.horizontal_top(|ui| {
        let size = vec2((avail.x - 300.0).max(300.0), (avail.y - 84.0).max(300.0));
        let (_resp, painter, cv) = radar::show(ui, radars, &meta, &mut st.radar, size);
        draw_world(&painter, &cv, l, &r, f, now, focus, st.names);
        draw_hud(&painter, &cv, l, &r, now);
        if meta.lower_z.is_some() {
            let txt = if st.radar.lower { "нижний уровень" } else { "верхний уровень" };
            painter.text(cv.rect.right_bottom() - vec2(10.0, 10.0), egui::Align2::RIGHT_BOTTOM, txt, egui::FontId::proportional(12.0), MUTED);
        }
        ui.vertical(|ui| {
            ui.set_width(285.0);
            side_panel(ui, l, &r, f, now, focus);
        });
    });
    controls(ui, l, st, &r, focus);
    None
}

#[allow(clippy::too_many_arguments)]
fn draw_world(p: &egui::Painter, cv: &radar::Canvas, l: &Loaded, r: &Round, f: usize, now: i32, focus: Pid, names: bool) {
    let m = &l.m;
    let tl = &m.timeline;
    // smokes and fire
    for u in m.events.utility.iter().filter(|u| u.round == r.num && u.phase == UtilPhase::Detonate && u.tick <= now) {
        let expire = m
            .events
            .utility
            .iter()
            .find(|e| e.phase == UtilPhase::Expire && e.kind == u.kind && e.tick >= u.tick && e.entity_id.is_some() && e.entity_id == u.entity_id)
            .map(|e| e.tick);
        let at = cv.world(u.pos);
        let age = (now - u.tick) as f32 / 64.0;
        match u.kind {
            GrenadeKind::Smoke => {
                let until = expire.unwrap_or(u.tick + 20 * 64);
                if now <= until {
                    let grow = (age / 0.8).clamp(0.2, 1.0);
                    let left = (until - now) as f32 / 64.0;
                    let a = (left / 1.5).clamp(0.0, 1.0);
                    p.circle_filled(at, cv.units(144.0) * grow, Color32::from_rgba_unmultiplied(190, 190, 195, (150.0 * a) as u8));
                    p.circle_stroke(at, cv.units(144.0) * grow, Stroke::new(1.0_f32, Color32::from_gray(230).gamma_multiply(a)));
                    if left < 30.0 {
                        p.text(at, egui::Align2::CENTER_CENTER, format!("{left:.0}"), egui::FontId::proportional(11.0), Color32::from_gray(60));
                    }
                }
            }
            GrenadeKind::Molotov => {
                let until = expire.unwrap_or(u.tick + 7 * 64);
                if now <= until {
                    p.circle_filled(at, cv.units(115.0), Color32::from_rgba_unmultiplied(255, 120, 30, 90));
                    p.circle_stroke(at, cv.units(115.0), Stroke::new(1.0_f32, Color32::from_rgb(255, 150, 40)));
                }
            }
            GrenadeKind::Flash if age < 0.35 => {
                let a = 1.0 - age / 0.35;
                p.circle_filled(at, cv.units(220.0) * (0.4 + age), Color32::from_rgba_unmultiplied(255, 255, 230, (160.0 * a) as u8));
            }
            GrenadeKind::He if age < 0.4 => {
                let a = 1.0 - age / 0.4;
                p.circle_stroke(at, cv.units(350.0) * (0.3 + age * 1.5), Stroke::new(3.0_f32, Color32::from_rgba_unmultiplied(255, 90, 50, (220.0 * a) as u8)));
            }
            _ => {}
        }
    }
    // grenades in flight
    for g in m.grenades.iter().filter(|g| g.round == r.num && g.start_tick <= now && now <= g.end_tick) {
        let col = theme::grenade_color(g.kind);
        let pts: Vec<Pos2> = g.points.iter().filter(|(t, _)| *t <= now).map(|(_, v)| cv.world(*v)).collect();
        if pts.len() >= 2 {
            p.add(egui::Shape::line(pts.clone(), Stroke::new(1.2_f32, col.gamma_multiply(0.6))));
        }
        if let Some(last) = pts.last() {
            p.circle_filled(*last, cv.dot(3.0), col);
        }
    }
    // bomb
    let level = |z: f32| if cv.on_level(z) { 1.0 } else { 0.35 };
    let bomb = m.bomb_at(r, now);
    match bomb {
        Some(Bomb::Dropped(v)) => {
            // a ring that spreads once a second: a bomb nobody carries is easy to miss
            let k = now.rem_euclid(64) as f32 / 64.0;
            p.circle_stroke(cv.world(v), cv.dot(8.0 + 12.0 * k), Stroke::new(2.0_f32, theme::WARN.gamma_multiply((1.0 - k) * level(v.z))));
            bomb_badge(p, cv, cv.world(v), BOMB_COL, level(v.z));
        }
        Some(Bomb::Planted(v)) => {
            let col = if (now / 16) % 2 == 0 { BAD } else { Color32::from_rgb(120, 30, 30) };
            bomb_badge(p, cv, cv.world(v), col, level(v.z));
        }
        Some(Bomb::Defused(v)) => bomb_badge(p, cv, cv.world(v), Color32::from_rgb(40, 130, 60), level(v.z)),
        Some(Bomb::Exploded(v)) => {
            bomb_badge(p, cv, cv.world(v), Color32::from_rgb(255, 60, 30), level(v.z));
            let since = m.events.bomb.iter().find(|b| b.round == r.num && b.action == BombAction::Exploded).map(|b| now - b.tick);
            if let Some(t) = since.filter(|t| *t < 64) {
                let a = 1.0 - t as f32 / 64.0;
                p.circle_stroke(cv.world(v), cv.units(500.0) * (1.0 - a * 0.6), Stroke::new(3.0_f32, Color32::from_rgb(255, 80, 30).gamma_multiply(a)));
            }
        }
        Some(Bomb::Carried(_)) | None => {} // with the player, below
    }
    // shots: short tracers
    for s in m.events.shots.iter().filter(|s| s.round == r.num && s.tick <= now && now - s.tick <= 4) {
        if !weapons::info(&s.weapon).class.is_gun() {
            continue;
        }
        let t = &tl.tracks[s.shooter as usize];
        if !t.pos(f).is_valid() || !t.yaw[f].is_finite() {
            continue;
        }
        let a = cv.world(t.pos(f));
        p.line_segment([a, a + radar::dir(t.yaw[f]) * cv.dot(46.0)], Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(255, 230, 120, 200)));
    }
    // players
    let mut order: Vec<Pid> = (0..m.players.len() as Pid).collect();
    order.sort_by_key(|&q| q == focus); // focus drawn last (on top)
    // name labels of players standing together would overlap: lift a label until it is free
    let mut placed: Vec<egui::Rect> = vec![];
    let mut label = |p: &egui::Painter, anchor: egui::Pos2, text: &str, size: f32, color: Color32| {
        let g = p.layout_no_wrap(text.to_string(), egui::FontId::proportional(size), color);
        let mut rect = egui::Rect::from_min_size(anchor - vec2(g.size().x / 2.0, g.size().y), g.size());
        for _ in 0..8 {
            if !placed.iter().any(|o| o.intersects(rect)) {
                break;
            }
            rect = rect.translate(vec2(0.0, -g.size().y));
        }
        placed.push(rect);
        p.galley(rect.min, g, color);
    };
    // weapons go last, where there is room: (player, anchor, text, fade), and the players' circles
    let mut guns: Vec<(Pid, egui::Pos2, String, f32)> = vec![];
    let mut bodies: Vec<(Pid, egui::Rect)> = vec![];
    for q in order {
        let t = &tl.tracks[q as usize];
        let side = r.sides.get(q as usize).copied().flatten();
        if side.is_none() {
            continue;
        }
        let col = theme::side_color(side);
        let death = m.kills_of(r).find(|k| k.victim == q && k.tick <= now);
        if let Some(d) = death {
            if let Some(vs) = &d.victim_snap
                && cv.on_level(vs.pos.z) {
                    radar::cross(p, cv.world(vs.pos), cv.dot(4.5), Stroke::new(2.0_f32, col.gamma_multiply(0.6)));
                    if names {
                        label(p, cv.world(vs.pos) + vec2(0.0, -cv.dot(9.0)), &m.players[q as usize].name, 10.5, col.gamma_multiply(0.5));
                    }
                }
            continue;
        }
        if !t.has(f, flag::PRESENT) || !t.alive(f) {
            continue;
        }
        let pos = t.pos(f);
        if !pos.is_valid() {
            continue;
        }
        let at = cv.world(pos);
        let fade = level(pos.z);
        let rad = cv.dot(6.5);
        let yaw = t.yaw[f];
        if q == focus && yaw.is_finite() {
            // field of view wedge
            let mut pts = vec![at];
            for i in 0..=12 {
                let a = yaw - 45.0 + 90.0 * i as f32 / 12.0;
                pts.push(at + radar::dir(a) * cv.dot(70.0));
            }
            p.add(egui::Shape::convex_polygon(pts, Color32::from_rgba_unmultiplied(255, 255, 255, 18), Stroke::NONE));
        }
        if yaw.is_finite() {
            p.line_segment([at, at + radar::dir(yaw) * (rad + cv.dot(10.0))], Stroke::new(2.0_f32, col.gamma_multiply(fade)));
        }
        let flashed = t.flash[f] > 0.3;
        p.circle_filled(at, rad, if flashed { Color32::from_rgb(250, 250, 250) } else { col.gamma_multiply(fade) });
        p.circle_stroke(at, rad, Stroke::new(if q == focus { 2.5 } else { 1.0_f32 }, if q == focus { Color32::WHITE } else { Color32::BLACK }));
        if t.has(f, flag::DEFUSING) {
            p.circle_stroke(at, rad + 4.0, Stroke::new(1.5_f32, GOOD));
        }
        if bomb == Some(Bomb::Carried(q)) {
            bomb_badge(p, cv, at + vec2(rad + cv.dot(9.0), 0.0), BOMB_COL, fade);
        }
        // HP bar
        let hp = t.health[f] as f32 / 100.0;
        let bar = egui::Rect::from_min_size(at + vec2(-10.0, rad + 3.0), vec2(20.0, 3.0));
        p.rect_filled(bar, 0.0, Color32::from_gray(40));
        p.rect_filled(egui::Rect::from_min_size(bar.min, vec2(20.0 * hp.clamp(0.0, 1.0), 3.0)), 0.0, if hp > 0.5 { GOOD } else if hp > 0.2 { theme::WARN } else { BAD });
        if names {
            label(p, at + vec2(0.0, -rad - 3.0), &m.players[q as usize].name, 11.0, col.gamma_multiply(fade));
            let w = m.string(t.weapon[f]);
            if !w.is_empty() {
                guns.push((q, bar.center_bottom() + vec2(0.0, 2.0), weapons::display(w), fade));
            }
            bodies.push((q, egui::Rect::from_center_size(at, vec2(rad, rad) * 2.0)));
        }
    }
    // a weapon that does not fit is left out, moved away it would look like another player's; the
    // panel on the right has them all. The focused player comes first.
    for (q, anchor, text, fade) in guns.into_iter().rev() {
        let g = p.layout_no_wrap(text, egui::FontId::proportional(10.0), Color32::from_gray(170).gamma_multiply(fade));
        let rect = egui::Rect::from_min_size(anchor - vec2(g.size().x / 2.0, 0.0), g.size());
        if placed.iter().any(|o| o.intersects(rect)) || bodies.iter().any(|(b, o)| *b != q && o.intersects(rect)) {
            continue;
        }
        placed.push(rect);
        p.galley(rect.min, g, Color32::WHITE);
    }
}

const BOMB_COL: Color32 = Color32::from_rgb(196, 40, 48);

/// The bomb on the map: a small plate with "C4".
fn bomb_badge(p: &egui::Painter, cv: &radar::Canvas, at: Pos2, col: Color32, fade: f32) {
    let rect = egui::Rect::from_center_size(at, vec2(cv.dot(15.0), cv.dot(10.5)));
    p.rect_filled(rect.expand(1.0), 3.0, Color32::BLACK.gamma_multiply(fade));
    p.rect_filled(rect, 2.0, col.gamma_multiply(fade));
    p.text(at, egui::Align2::CENTER_CENTER, "C4", egui::FontId::proportional(cv.dot(9.0)), Color32::WHITE.gamma_multiply(fade));
}

/// The bomb in words: the mark on the map can be outside the zoomed-in view or on the other level.
fn bomb_text(l: &Loaded, bomb: Bomb) -> (String, Color32) {
    match bomb {
        Bomb::Carried(q) => (format!("Бомба у {}", l.name(q)), theme::T_COL),
        Bomb::Dropped(_) => ("Бомба лежит на земле".into(), theme::WARN),
        Bomb::Planted(_) => ("Бомба заложена".into(), BAD),
        Bomb::Defused(_) => ("Бомба обезврежена".into(), GOOD),
        Bomb::Exploded(_) => ("Бомба взорвалась".into(), BAD),
    }
}

fn draw_hud(p: &egui::Painter, cv: &radar::Canvas, l: &Loaded, r: &Round, now: i32) {
    let m = &l.m;
    let before = m.rounds.iter().take_while(|x| x.num < r.num).last().map(|x| x.score_after).unwrap_or([0, 0]);
    let secs = r.secs(now);
    let phase = if now > r.end { " · раунд окончен" } else { "" };
    let txt = format!("Раунд {} · {} · счёт {}:{}{phase}", r.num, theme::mmss(secs), before[0], before[1]);
    let pos = cv.rect.left_top() + vec2(10.0, 10.0);
    let galley = p.layout_no_wrap(txt, egui::FontId::proportional(15.0), Color32::WHITE);
    p.rect_filled(egui::Rect::from_min_size(pos - vec2(6.0, 4.0), galley.size() + vec2(12.0, 8.0)), 4.0, Color32::from_black_alpha(170));
    let below = pos + vec2(0.0, galley.size().y + 12.0);
    p.galley(pos, galley, Color32::WHITE);
    if let Some(b) = m.bomb_at(r, now) {
        let (txt, col) = bomb_text(l, b);
        let galley = p.layout_no_wrap(txt, egui::FontId::proportional(13.0), col);
        p.rect_filled(egui::Rect::from_min_size(below - vec2(6.0, 4.0), galley.size() + vec2(12.0, 8.0)), 4.0, Color32::from_black_alpha(170));
        p.galley(below, galley, col);
    }
    // kill feed
    let feed: Vec<_> = m.events.kills.iter().filter(|k| k.round == r.num && k.tick <= now && now - k.tick <= 7 * 64).collect();
    let mut y = cv.rect.top() + 10.0;
    for k in feed.iter().rev().take(6).rev() {
        let att = k.attacker.map(|a| (l.name(a).to_string(), theme::side_color(r.sides.get(a as usize).copied().flatten()))).unwrap_or(("мир".into(), MUTED));
        let vic = (l.name(k.victim).to_string(), theme::side_color(r.sides.get(k.victim as usize).copied().flatten()));
        let mid = format!("  {}{}  ", weapons::display(&k.weapon), if k.headshot { " ⌖" } else { "" });
        let font = egui::FontId::proportional(13.0);
        let g1 = p.layout_no_wrap(att.0, font.clone(), att.1);
        let g2 = p.layout_no_wrap(mid, font.clone(), Color32::from_gray(210));
        let g3 = p.layout_no_wrap(vic.0, font, vic.1);
        let w = g1.size().x + g2.size().x + g3.size().x;
        let x0 = cv.rect.right() - 10.0 - w;
        p.rect_filled(egui::Rect::from_min_size(egui::pos2(x0 - 6.0, y - 3.0), vec2(w + 12.0, 22.0)), 4.0, Color32::from_black_alpha(170));
        let (s1, s2) = (g1.size().x, g2.size().x);
        p.galley(egui::pos2(x0, y), g1, Color32::WHITE);
        p.galley(egui::pos2(x0 + s1, y), g2, Color32::WHITE);
        p.galley(egui::pos2(x0 + s1 + s2, y), g3, Color32::WHITE);
        y += 25.0;
    }
}

fn side_panel(ui: &mut egui::Ui, l: &Loaded, r: &Round, f: usize, now: i32, focus: Pid) {
    let m = &l.m;
    let tl = &m.timeline;
    for side in [Side::CT, Side::T] {
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(side.label()).strong().color(theme::side_color(Some(side))));
            let players: Vec<Pid> = (0..m.players.len() as Pid).filter(|&q| r.sides.get(q as usize).copied().flatten() == Some(side)).collect();
            egui::Grid::new(format!("rp{side:?}")).num_columns(4).spacing([8.0, 2.0]).show(ui, |ui| {
                for q in players {
                    let t = &tl.tracks[q as usize];
                    let dead = m.kills_of(r).any(|k| k.victim == q && k.tick <= now);
                    let kills = m.events.kills.iter().filter(|k| k.round == r.num && k.attacker == Some(q) && k.tick <= now && k.victim != q).count();
                    let name = RichText::new(&m.players[q as usize].name);
                    let name = if q == focus { name.strong() } else { name };
                    ui.label(if dead { name.color(Color32::from_gray(90)).strikethrough() } else { name });
                    if dead {
                        ui.label("");
                        ui.label("");
                    } else {
                        let hp = t.health[f];
                        ui.label(RichText::new(format!("{hp}")).color(if hp > 50 { GOOD } else if hp > 20 { theme::WARN } else { BAD }));
                        ui.label(RichText::new(weapons::display(m.string(t.weapon[f]))).small().color(MUTED));
                    }
                    ui.label(RichText::new(if kills > 0 { "●".repeat(kills) } else { String::new() }).color(GOOD).small());
                    ui.end_row();
                }
            });
        });
        ui.add_space(4.0);
    }
    let money: Vec<String> = [Side::CT, Side::T]
        .iter()
        .map(|&s| {
            let sum: u32 = (0..m.players.len()).filter(|&q| r.sides.get(q).copied().flatten() == Some(s)).map(|q| r.equip.get(q).copied().unwrap_or(0) as u32).sum();
            format!("{} ${sum}", s.label())
        })
        .collect();
    ui.label(RichText::new(format!("снаряжение на старте: {}", money.join(" · "))).small().color(MUTED));
    ui.label(RichText::new("пробел — пауза, ←/→ — 5 секунд").small().color(MUTED));
    ui.add_space(4.0);
    ui.label(RichText::new("Метки на шкале времени").small().color(MUTED));
    let marks = [
        (GOOD, format!("убийство {}", l.name(focus))),
        (BAD, format!("смерть {}", l.name(focus))),
        (theme::T_COL, "погиб другой игрок T".into()),
        (theme::CT_COL, "погиб другой игрок CT".into()),
    ];
    for (col, text) in marks {
        mark_row(ui, vec2(2.0, 12.0), col, &text);
    }
    mark_row(ui, vec2(6.0, 6.0), BAD, "бомба заложена");
}

/// A line of the scrubber's legend: the mark as it is drawn there, and what it means.
fn mark_row(ui: &mut egui::Ui, size: egui::Vec2, col: Color32, text: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(8.0, 12.0), Sense::hover());
        ui.painter().rect_filled(egui::Rect::from_center_size(rect.center(), size), 0.0, col);
        ui.label(RichText::new(text).small().color(MUTED));
    });
}

fn controls(ui: &mut egui::Ui, l: &Loaded, st: &mut ReplayState, r: &Round, focus: Pid) {
    let m = &l.m;
    ui.horizontal(|ui| {
        let idx = m.rounds.iter().position(|x| x.num == r.num).unwrap_or(0);
        if ui.add_enabled(idx > 0, egui::Button::new("⏮")).on_hover_text("предыдущий раунд").clicked() {
            st.set_round(&m.rounds[idx - 1]);
        }
        if ui.button("⏪ 5 с").clicked() {
            st.tick = (st.tick - 320.0).max(r.freeze_end as f64);
        }
        let play = if st.playing { "⏸ пауза" } else { "▶ играть" };
        if ui.add(egui::Button::new(RichText::new(play).strong()).min_size(vec2(90.0, 0.0))).clicked() {
            if !st.playing && st.tick >= r.window_end as f64 {
                st.tick = r.freeze_end as f64;
            }
            st.playing = !st.playing;
        }
        if ui.button("5 с ⏩").clicked() {
            st.tick = (st.tick + 320.0).min(r.window_end as f64);
        }
        if ui.add_enabled(idx + 1 < m.rounds.len(), egui::Button::new("⏭")).on_hover_text("следующий раунд").clicked() {
            st.set_round(&m.rounds[idx + 1]);
        }
        ui.separator();
        egui::ComboBox::from_id_salt("rp_round").width(110.0).selected_text(format!("раунд {}", r.num)).show_ui(ui, |ui| {
            for x in &m.rounds {
                let won = x.winner.map(|s| s.label()).unwrap_or("?");
                if ui.selectable_label(x.num == r.num, format!("раунд {} — {won}", x.num)).clicked() {
                    st.set_round(x);
                }
            }
        });
        ui.separator();
        for s in [0.25f32, 0.5, 1.0, 2.0, 4.0, 8.0] {
            ui.selectable_value(&mut st.speed, s, format!("{s}×"));
        }
        ui.separator();
        ui.checkbox(&mut st.names, "имена и оружие").on_hover_text("оружие под игроком не показывается, если подписи налезли бы друг на друга; всё оружие есть в списке справа");
    });
    // scrubber with markers
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click_and_drag());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, theme::CARD);
    let (a, b) = (r.freeze_end as f32, r.window_end as f32);
    let x_of = |t: i32| rect.left() + 8.0 + (t as f32 - a) / (b - a).max(1.0) * (rect.width() - 16.0);
    let end_x = x_of(r.end);
    p.line_segment([egui::pos2(end_x, rect.top() + 4.0), egui::pos2(end_x, rect.bottom() - 4.0)], Stroke::new(1.0_f32, Color32::from_gray(120)));
    for k in m.kills_of(r) {
        let x = x_of(k.tick);
        let vs = r.sides.get(k.victim as usize).copied().flatten();
        let (col, h) = if k.attacker == Some(focus) && k.victim != focus {
            (GOOD, 14.0)
        } else if k.victim == focus {
            (BAD, 14.0)
        } else {
            (theme::side_color(vs).gamma_multiply(0.8), 9.0)
        };
        p.line_segment([egui::pos2(x, rect.center().y - h / 2.0), egui::pos2(x, rect.center().y + h / 2.0)], Stroke::new(2.0_f32, col));
    }
    for bm in m.events.bomb.iter().filter(|x| x.round == r.num && x.action == BombAction::Planted) {
        let x = x_of(bm.tick);
        p.rect_filled(egui::Rect::from_center_size(egui::pos2(x, rect.top() + 6.0), vec2(6.0, 6.0)), 1.0, BAD);
    }
    let cx = x_of(st.tick as i32);
    p.line_segment([egui::pos2(cx, rect.top() + 2.0), egui::pos2(cx, rect.bottom() - 2.0)], Stroke::new(2.0_f32, Color32::WHITE));
    p.text(rect.left_bottom() + vec2(10.0, -3.0), egui::Align2::LEFT_BOTTOM, "0:00", egui::FontId::proportional(10.0), MUTED);
    p.text(egui::pos2(end_x - 4.0, rect.bottom() - 3.0), egui::Align2::RIGHT_BOTTOM, format!("конец раунда {}", theme::mmss(r.secs(r.end))), egui::FontId::proportional(10.0), MUTED);
    if let Some(pos) = resp.interact_pointer_pos()
        && (resp.clicked() || resp.dragged()) {
            let frac = ((pos.x - rect.left() - 8.0) / (rect.width() - 16.0)).clamp(0.0, 1.0);
            st.tick = a as f64 + frac as f64 * (b - a) as f64;
        }
    if let Some(hp) = resp.hover_pos() {
        let frac = ((hp.x - rect.left() - 8.0) / (rect.width() - 16.0)).clamp(0.0, 1.0);
        let t = a + frac * (b - a);
        // what the marks under the pointer are
        let mut text = theme::mmss(r.secs(t as i32));
        for k in m.kills_of(r).filter(|k| (x_of(k.tick) - hp.x).abs() <= 4.0) {
            let by = k.attacker.map(|a| l.name(a)).unwrap_or("мир");
            text += &format!("\n{} — {by} → {}", theme::mmss(r.secs(k.tick)), l.name(k.victim));
        }
        for b in m.events.bomb.iter().filter(|x| x.round == r.num && x.action == BombAction::Planted && (x_of(x.tick) - hp.x).abs() <= 4.0) {
            text += &format!("\n{} — бомба заложена", theme::mmss(r.secs(b.tick)));
        }
        resp.on_hover_text_at_pointer(text);
    }
}
