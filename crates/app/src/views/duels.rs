//! Duels: list of the player's fights and a 64 Hz inspector for one of them.

use super::{Loaded, Nav};
use crate::radar::{self, RadarImages, RadarState};
use crate::theme::{self, BAD, GOOD, MUTED, WARN};
use demolens_core::analysis::duels::{Duel, Outcome};
use demolens_core::analysis::geom::angle_to;
use demolens_core::analysis::{Ctx, weapons};
use demolens_core::demo::{Pid, button, flag};
use eframe::egui::{self, Color32, RichText, Stroke, vec2};
use egui_plot::{HLine, Line, LineStyle, Plot, PlotPoints, PlotTransform, VLine};

/// The moment the enemy appeared, on the plots and the key strip.
const SEEN_COL: Color32 = Color32::from_gray(235);

#[derive(Default)]
pub struct DuelsState {
    pub selected: Option<usize>,
    pub only: Option<Outcome>,
    radar: RadarState,
    fitted: Option<usize>,
}

impl DuelsState {
    pub fn select(&mut self, _l: &Loaded, i: usize) {
        self.selected = Some(i);
        self.fitted = None;
    }
}

fn outcome_label(o: Outcome) -> RichText {
    match o {
        Outcome::Won => RichText::new("выиграл").color(GOOD),
        Outcome::Lost => RichText::new("проиграл").color(BAD),
        Outcome::Draw => RichText::new("разошлись").color(MUTED),
    }
}

pub fn ui(ui: &mut egui::Ui, l: &Loaded, focus: Pid, st: &mut DuelsState, radars: &mut RadarImages) -> Option<Nav> {
    let mut nav = None;
    let list: Vec<(usize, &Duel)> = l.a.duels.iter().enumerate().filter(|(_, d)| d.player == focus).filter(|(_, d)| st.only.is_none_or(|o| d.outcome == o)).collect();
    if st.selected.is_some_and(|i| l.a.duels.get(i).is_none_or(|d| d.player != focus)) {
        st.selected = None;
    }
    if st.selected.is_none() {
        st.selected = list.first().map(|x| x.0);
        st.fitted = None;
    }
    let avail = ui.available_size();
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Дуэли {} — {}", l.name(focus), list.len())).strong());
                ui.selectable_value(&mut st.only, None, "все");
                ui.selectable_value(&mut st.only, Some(Outcome::Won), "выигранные");
                ui.selectable_value(&mut st.only, Some(Outcome::Lost), "проигранные");
            });
            egui::ScrollArea::vertical().id_salt("duel_list").max_height(avail.y - 40.0).auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("duels").num_columns(8).striped(true).spacing([10.0, 3.0]).show(ui, |ui| {
                    for h in ["раунд", "против", "итог", "прицел", "реакция", "первым", "роль", "оружие"] {
                        ui.label(RichText::new(h).small().color(MUTED));
                    }
                    ui.end_row();
                    for (i, d) in &list {
                        let sel = st.selected == Some(*i);
                        if ui.selectable_label(sel, format!("р{} {}", d.round, l.round_time(d.round, d.contact_tick))).clicked() {
                            st.selected = Some(*i);
                            st.fitted = None;
                        }
                        ui.label(l.name(d.enemy));
                        ui.label(outcome_label(d.outcome));
                        ui.label(xhair_text(d.xhair));
                        ui.label(reaction_text(d.reaction_ms)).on_hover_text(REACTION_HINT);
                        ui.label(match d.saw_first {
                            Some(true) => RichText::new("ты").color(GOOD),
                            Some(false) => RichText::new("он").color(BAD),
                            None => RichText::new("вместе").color(MUTED),
                        });
                        ui.label(RichText::new(d.role.label_ru()).small());
                        ui.label(RichText::new(weapons::display(&d.weapon)).small().color(MUTED));
                        ui.end_row();
                    }
                });
            });
        });
        ui.separator();
        ui.vertical(|ui| {
            if let Some(d) = st.selected.and_then(|i| l.a.duels.get(i)) {
                if let Some(n) = inspector(ui, l, d, st, radars) {
                    nav = Some(n);
                }
            } else {
                ui.label(RichText::new("Нет дуэлей.").color(MUTED));
            }
        });
    });
    nav
}

const REACTION_HINT: &str = "От появления врага до первого выстрела. «Заранее» — меньше 80 мс: так быстро не реагируют, выстрел был начат до появления врага. В медиану реакции такие дуэли не входят.";

/// The same lower bound as the reaction median in the analysis.
fn reaction_text(ms: Option<f32>) -> String {
    match ms {
        Some(v) if v < 80.0 => "заранее".into(),
        _ => theme::opt(ms, " мс", 0),
    }
}

fn xhair_text(x: Option<f32>) -> RichText {
    match x {
        Some(v) => RichText::new(format!("{v:.1}°")).color(if v <= 5.0 {
            GOOD
        } else if v <= 15.0 {
            Color32::from_gray(220)
        } else {
            BAD
        }),
        None => RichText::new("—").color(MUTED),
    }
}

fn inspector(ui: &mut egui::Ui, l: &Loaded, d: &Duel, st: &mut DuelsState, radars: &mut RadarImages) -> Option<Nav> {
    let m = &l.m;
    let c = Ctx::new(m);
    let tl = &m.timeline;
    let mut nav = None;
    let from = d.contact_tick - 32;
    let to = d.end_tick + 24;
    let range = tl.frame_range(from, to);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Раунд {}, {} — против {}", d.round, l.round_time(d.round, d.contact_tick), l.name(d.enemy))).size(16.0).strong());
        ui.label(outcome_label(d.outcome).size(16.0));
        if ui.button("▶ открыть в повторе").clicked() {
            nav = Some(Nav::Replay { round: d.round, tick: d.contact_tick });
        }
    });
    ui.label(
        RichText::new(format!(
            "{} против {} · дистанция {:.0} ед. · HP {} против {}{}",
            weapons::display(&d.weapon),
            weapons::display(&d.enemy_weapon),
            d.distance,
            d.hp_at_contact,
            d.enemy_hp_at_contact,
            if d.flashed { " · ты был ослеплён" } else { "" }
        ))
        .color(MUTED),
    );
    let mut support = vec![match d.mate {
        Some((q, dist)) => format!("ближайший тиммейт {} в {dist:.0} ед.", l.name(q)),
        None => "живых тиммейтов не было".into(),
    }];
    if let Some(f) = d.team_flash {
        let by = if f.by == d.player { "своя флешка".to_string() } else { format!("флешка {}", l.name(f.by)) };
        support.push(format!("{by} за {:.1} с до встречи", f.secs_before));
    }
    if d.enemy_blind_secs > 0.5 {
        support.push(format!("враг ослеплён ещё на {:.1} с", d.enemy_blind_secs));
    }
    ui.label(RichText::new(support.join(" · ")).color(MUTED));
    ui.horizontal_wrapped(|ui| {
        theme::stat(ui, "прицел до головы", theme::opt(d.xhair, "°", 1), None, Some(format!("гориз. {} · верт. {}", theme::opt(d.xhair_yaw, "°", 1), theme::opt(d.xhair_pitch, "°", 1))));
        theme::stat(ui, "реакция", reaction_text(d.reaction_ms), None, Some(format!("до урона {}", theme::opt(d.ttd_ms, " мс", 0)))).on_hover_text(REACTION_HINT);
        theme::stat(ui, "флик", theme::opt(d.flick_deg, "°", 1), None, Some(format!("пик {} · коррекций {}", theme::opt(d.flick_peak, "°/с", 0), d.corrections)));
        theme::stat(ui, "выстрелы", format!("{} / {}", d.hits, d.shots), None, Some(format!("в голову {} · урон {}", d.head_hits, d.damage)));
        let acc = d.first_shot_accurate.map(|a| if a { "точный" } else { "в движении" }).unwrap_or("—");
        theme::stat(ui, "скорость", format!("{:.0} ед/с", d.speed_at_contact), None, Some(format!("{} · 1-я пуля: {acc}", d.role.label_ru())));
    });

    // series
    let p = d.player;
    let e = d.enemy;
    let tp = c.track(p);
    let te = c.track(e);
    let ms = |f: usize| ((tl.ticks[f] - d.contact_tick) as f64) * 1000.0 / 64.0;
    let mut err = vec![];
    let mut spd = vec![];
    let mut espd = vec![];
    let mut mdx = vec![];
    for f in range.clone() {
        if !c.alive(p, f) {
            continue;
        }
        let (yaw, pitch) = c.view(p, f);
        if c.alive(e, f) {
            let a = angle_to(yaw, pitch, c.eye(p, f), c.head(e, f));
            if a.is_finite() {
                err.push([ms(f), a as f64]);
            }
        }
        spd.push([ms(f), tl.speed2d(p, f) as f64]);
        if c.alive(e, f) {
            espd.push([ms(f), tl.speed2d(e, f) as f64]);
        }
        if tp.has_inputs() {
            mdx.push([ms(f), tp.mouse_dx[f] as f64]);
        }
    }
    let shots: Vec<f64> = m.events.shots.iter().filter(|s| s.shooter == p && s.tick >= from && s.tick <= to && weapons::info(&s.weapon).class.is_gun()).map(|s| (s.tick - d.contact_tick) as f64 * 1000.0 / 64.0).collect();
    let hits: Vec<(f64, bool)> = m.events.hurts.iter().filter(|h| h.attacker == Some(p) && h.victim == e && h.tick >= from && h.tick <= to).map(|h| ((h.tick - d.contact_tick) as f64 * 1000.0 / 64.0, h.hitgroup == demolens_core::demo::HitGroup::Head)).collect();
    let got_hit: Vec<f64> = m.events.hurts.iter().filter(|h| h.attacker == Some(e) && h.victim == p && h.tick >= from && h.tick <= to).map(|h| (h.tick - d.contact_tick) as f64 * 1000.0 / 64.0).collect();
    let scoped = range.clone().any(|f| tp.has(f, flag::SCOPED));
    let thr = weapons::accurate_speed(&d.weapon, scoped) as f64;
    let x_max = (to - d.contact_tick) as f64 * 1000.0 / 64.0;

    let marks = |pui: &mut egui_plot::PlotUi| {
        // solid and bright: a grey dashed line is lost on the plot's own zero line
        pui.vline(VLine::new(0.0).color(SEEN_COL).width(1.5_f32).name("враг появился"));
        for s in &shots {
            pui.vline(VLine::new(*s).color(Color32::from_rgba_unmultiplied(255, 225, 120, 110)).width(1.0_f32));
        }
        for (h, head) in &hits {
            pui.vline(VLine::new(*h).color(if *head { Color32::from_rgb(255, 80, 200) } else { GOOD }).width(2.0_f32));
        }
        for h in &got_hit {
            pui.vline(VLine::new(*h).color(BAD).width(2.0_f32).style(LineStyle::dotted_dense()));
        }
    };
    let plot = |id: &str, h: f32| {
        Plot::new(id.to_string())
            .height(h)
            .allow_drag(false)
            .allow_zoom(false)
            .allow_scroll(false)
            .allow_boxed_zoom(false)
            .include_x(-500.0)
            .include_x(x_max)
            .include_y(0.0)
            // wider than any label here, so that the plots and the key strip share one time axis
            .y_axis_min_width(64.0)
            .x_axis_formatter(|x, _| format!("{:.0} мс", x.value))
    };
    // no legends on these small plots (they cover the data): the captions name the colours
    // plots fill the view; the key strip and the mini radar are below, in the same scroll
    let radar_h = 260.0;
    let n_plots = if mdx.is_empty() { 2.0 } else { 3.0 };
    let ph = ((ui.available_height() - 90.0) / n_plots - 40.0).clamp(100.0, 200.0);
    egui::ScrollArea::vertical().id_salt("duel_inspector").auto_shrink([false, false]).show(ui, |ui| {
    ui.label(RichText::new("Угол между прицелом и головой врага, °. Белая линия — враг появился, жёлтые — твои выстрелы, зелёные — попадания, розовые — в голову, красный пунктир — попали в тебя").small().color(MUTED));
    plot("d_err", ph).show(ui, |pui| {
        pui.line(Line::new(PlotPoints::from(err)).color(theme::ACCENT).width(2.0_f32).name("ошибка прицела"));
        pui.hline(HLine::new(5.0).color(Color32::from_gray(90)).style(LineStyle::dashed_dense()));
        marks(pui);
    });
    ui.label(
        RichText::new(format!("Скорость, ед/с: цветная — ты, серая — {}, жёлтый пунктир — ниже него первая пуля точная", l.name(e)))
            .small()
            .color(MUTED),
    );
    plot("d_speed", ph).show(ui, |pui| {
        pui.line(Line::new(PlotPoints::from(spd)).color(theme::side_color(l.side(p, d.round))).width(2.0_f32).name("ты"));
        pui.line(Line::new(PlotPoints::from(espd)).color(Color32::from_gray(150)).width(1.0_f32).name(l.name(e).to_string()));
        pui.hline(HLine::new(thr).color(WARN).style(LineStyle::dashed_loose()).name("точно ниже"));
        marks(pui);
    });
    if !mdx.is_empty() {
        ui.label(RichText::new("Мышь по горизонтали, отсчётов за тик (плюс — вправо)").small().color(MUTED));
        let mouse = plot("d_mouse", ph).show(ui, |pui| {
            pui.line(Line::new(PlotPoints::from(mdx)).color(Color32::from_rgb(180, 150, 255)).width(1.5_f32).name("mouse dx"));
            marks(pui);
        });
        keys_strip(ui, l, d, range.clone(), &mouse.transform);
    }
    // mini radar with both paths
    if let Some(meta) = l.meta.clone() {
        if st.fitted != st.selected {
            let pts: Vec<_> = range.clone().flat_map(|f| [tp.pos(f), te.pos(f)]).collect();
            st.radar.fit(&meta, &pts);
            if let Some(f0) = c.frame(d.contact_tick) {
                st.radar.lower = meta.is_lower(tp.z[f0]);
            }
            st.fitted = st.selected;
        }
        ui.add_space(4.0);
        ui.label(RichText::new("Пути за дуэль: точка — где стоял в момент появления врага, линия от неё — куда смотрел").small().color(MUTED));
        let h = ui.available_height().clamp(radar_h, 420.0);
        let (_r, painter, cv) = radar::show(ui, radars, &meta, &mut st.radar, vec2(ui.available_width(), h));
        for (q, col) in [(e, Color32::from_gray(170)), (p, theme::side_color(l.side(p, d.round)))] {
            let t = c.track(q);
            let pts: Vec<_> = range.clone().filter(|&f| t.alive(f) && t.pos(f).is_valid()).map(|f| cv.world(t.pos(f))).collect();
            if pts.len() >= 2 {
                painter.add(egui::Shape::line(pts.clone(), Stroke::new(2.0_f32, col)));
            }
            if let Some(f0) = c.frame(d.contact_tick)
                && t.pos(f0).is_valid() {
                    let at = cv.world(t.pos(f0));
                    painter.circle_filled(at, 5.0, col);
                    if t.yaw[f0].is_finite() {
                        painter.line_segment([at, at + radar::dir(t.yaw[f0]) * 26.0], Stroke::new(2.0_f32, col));
                    }
                }
        }
    }
    });
    nav
}

/// Pressed movement keys as bars over the time axis of the plot above (`axis`).
fn keys_strip(ui: &mut egui::Ui, l: &Loaded, d: &Duel, range: std::ops::Range<usize>, axis: &PlotTransform) {
    let m = &l.m;
    let t = &m.timeline.tracks[d.player as usize];
    let rows = [("A", button::LEFT), ("D", button::RIGHT), ("W", button::FORWARD), ("S", button::BACK), ("присед", button::DUCK)];
    const ROW: f32 = 14.0;
    ui.label(RichText::new("Клавиши движения").small().color(MUTED));
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), rows.len() as f32 * ROW + 4.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let x_of = |ms: f64| axis.position_from_point_x(ms).clamp(axis.frame().left(), axis.frame().right());
    for (i, (name, bit)) in rows.iter().enumerate() {
        let y = rect.top() + 2.0 + i as f32 * ROW;
        p.text(egui::pos2(rect.left(), y + ROW / 2.0 - 1.0), egui::Align2::LEFT_CENTER, *name, egui::FontId::proportional(11.0), MUTED);
        // the demo goes on recording buttons after the death: stop there, like the plots
        for f in range.clone().filter(|&f| t.alive(f)) {
            if t.buttons.get(f).is_some_and(|b| b & bit != 0) {
                let ms = (m.timeline.ticks[f] - d.contact_tick) as f64 * 1000.0 / 64.0;
                let bar = egui::Rect::from_x_y_ranges(x_of(ms)..=x_of(ms + 1000.0 / 64.0), y + 2.0..=y + ROW - 3.0);
                p.rect_filled(bar, 0.0, theme::ACCENT.gamma_multiply(0.8));
            }
        }
    }
    let x0 = x_of(0.0);
    p.line_segment([egui::pos2(x0, rect.top()), egui::pos2(x0, rect.bottom())], Stroke::new(1.5_f32, SEEN_COL));
}
