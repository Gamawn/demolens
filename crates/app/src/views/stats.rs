//! Summary pages: movement, aim, grenades.

use super::{Loaded, Nav, marks_every, moment_button, value_marks};
use crate::radar::{self, RadarImages, RadarState};
use crate::theme::{self, BAD, GOOD, MUTED, WARN, compare_color};
use demolens_core::analysis::geom::{median, pct};
use demolens_core::analysis::movement::StopQuality;
use demolens_core::analysis::utility::{Throw, Utility, throws};
use demolens_core::analysis::{Ctx, PlayerReport, weapons};
use demolens_core::config::Config;
use demolens_core::demo::{GrenadeKind, Pid};
use demolens_core::export::rounds::Places;
use eframe::egui::{self, Color32, RichText, Stroke, vec2};
use egui_plot::{Bar, BarChart, Line, Plot, PlotPoints, Points, VLine};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct StatsState {
    util_radar: RadarState,
    util_kind: Option<GrenadeKind>,
    throws: Option<Throws>,
}

/// Every grenade of one player with the names of the places it flew from and to. Learning the names
/// walks all the tracks, so it is done once per match and player.
struct Throws {
    key: String,
    player: Pid,
    list: Vec<(Throw, String, String)>,
}

impl Throws {
    fn of(l: &Loaded, p: Pid) -> Throws {
        let c = Ctx::new(&l.m);
        let places = Places::learn(&l.m);
        let name = |s: Option<&str>| s.filter(|s| !s.is_empty()).unwrap_or("—").to_string();
        let list = throws(&c, p)
            .into_iter()
            .map(|t| {
                let from = c.frame(t.thrown).map(|f| l.m.string(c.track(p).place[f]));
                let to = places.at(&l.m, t.to);
                (t.clone(), name(from), name(to))
            })
            .collect();
        Throws { key: l.key.clone(), player: p, list }
    }
}

/// Median of a metric over the other players of the match.
fn others(l: &Loaded, me: Pid, f: impl Fn(&PlayerReport) -> Option<f32>) -> Option<f32> {
    let mut v: Vec<f32> = l.a.players.iter().filter(|r| r.pid != me).filter_map(f).collect();
    median(&mut v)
}

fn vs(o: Option<f32>, unit: &str, dec: usize) -> Option<String> {
    o.map(|v| format!("у остальных {v:.dec$}{unit}"))
}

fn small_plot(id: &str, h: f32) -> Plot<'_> {
    Plot::new(id.to_string()).height(h).allow_drag(false).allow_zoom(false).allow_scroll(false).allow_boxed_zoom(false)
}

// ------------------------------------------------------------------ movement

pub fn movement(ui: &mut egui::Ui, l: &Loaded, p: Pid, _st: &mut StatsState) -> Option<Nav> {
    let r = l.a.player(p)?;
    let mv = &r.movement;
    let mut nav = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("mv").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let acc = (mv.first_shots > 0).then_some(mv.accurate_first_pct);
            let o = others(l, p, |x| (x.movement.first_shots > 0).then_some(x.movement.accurate_first_pct));
            theme::stat(ui, "точных первых пуль", theme::opt(acc, "%", 0), compare_color(acc, o, true), vs(o, "%", 0))
                .on_hover_text("Только оружие, с которым надо останавливаться: винтовки, снайперские, ПП, пулемёты и Deagle. Пистолеты и дробовики не считаются.");
            let o = others(l, p, |x| x.movement.decel_ms_median);
            theme::stat(ui, "остановка (медиана)", theme::opt(mv.decel_ms_median, " мс", 0), compare_color(mv.decel_ms_median, o, false), vs(o, " мс", 0));
            let o = others(l, p, |x| x.movement.delay_ms_median);
            theme::stat(ui, "от остановки до выстрела", theme::opt(mv.delay_ms_median, " мс", 0), None, vs(o, " мс", 0));
            if l.a.has_inputs {
                let o = others(l, p, |x| x.movement.counter_key_pct);
                theme::stat(ui, "контр-стрейф клавишей", theme::opt(mv.counter_key_pct, "%", 0), compare_color(mv.counter_key_pct, o, true), vs(o, "%", 0));
            }
            theme::stat(ui, "выстрелов в прыжке", mv.air_shots.to_string(), (mv.air_shots >= 5).then_some(WARN), None);
            let pk = (mv.peeks > 0).then(|| pct(mv.peeks_won as usize, mv.peeks as usize));
            theme::stat(ui, "пики выиграно", format!("{} из {}", mv.peeks_won, mv.peeks), None, pk.map(|v| format!("{v:.0}% · скорость выхода {}", theme::opt(mv.peek_speed_median, " ед/с", 0))));
            theme::stat(ui, "держал угол — выиграно", format!("{} из {}", mv.holds_won, mv.holds), None, None);
        });
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            theme::card(ui, |ui| {
                ui.label(RichText::new("Остановки перед первым выстрелом").strong());
                let total = mv.stops.max(1) as f32;
                let parts = [
                    (StopQuality::Good, mv.stops_good, GOOD),
                    (StopQuality::Slow, mv.stops_slow, WARN),
                    (StopQuality::Late, mv.stops_late, theme::INFO),
                    (StopQuality::Moving, mv.stops_moving, BAD),
                ];
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), egui::Sense::hover());
                let mut x = rect.left();
                for (_, n, c) in parts {
                    let w = rect.width() * n as f32 / total;
                    ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(x, rect.top()), vec2(w, rect.height())), 0.0, c);
                    x += w;
                }
                for (q, n, c) in parts {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("■").color(c));
                        ui.label(format!("{} — {} ({:.0}%)", q.label_ru(), n, n as f32 / total * 100.0));
                    });
                }
                ui.label(RichText::new("чистый контр-стрейф: скорость гасится ≤110 мс и выстрел в течение 160 мс; медленная — дольше 110 мс; «ждал» — стоял больше 300 мс").small().color(MUTED));
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Как двигался (живым, в раундах)").strong());
                egui::Grid::new("mv_time").num_columns(2).show(ui, |ui| {
                    for (name, v) in [("бег", mv.time_run_pct), ("шаг (shift)", mv.time_walk_pct), ("присед", mv.time_crouch_pct), ("стоял", mv.time_still_pct)] {
                        ui.label(RichText::new(name).color(MUTED));
                        ui.add(egui::ProgressBar::new(v / 100.0).desired_width(220.0).text(format!("{v:.0}%")));
                        ui.end_row();
                    }
                });
                ui.label(RichText::new(format!("средняя скорость {:.0} ед/с · смертей в движении {} из {} · без оружия в руках {}", mv.avg_speed, mv.deaths_moving, mv.deaths, mv.deaths_without_gun)).small().color(MUTED));
            });
            let ui = &mut cols[1];
            theme::card(ui, |ui| {
                ui.label(RichText::new("Скорость в момент первой пули, % от максимальной для оружия").strong());
                let mut bins = [0u32; 21];
                for s in r.shots.iter().filter(|s| s.spray_idx == 1 && weapons::needs_stop(&s.weapon)) {
                    let max = weapons::info(&s.weapon).max_speed.max(1.0);
                    let v = (s.speed / max * 100.0).clamp(0.0, 100.0);
                    bins[(v / 5.0) as usize] += 1;
                }
                let bars: Vec<Bar> = bins
                    .iter()
                    .enumerate()
                    .map(|(i, &n)| Bar::new(i as f64 * 5.0 + 2.5, n as f64).width(4.5).fill(if i * 5 < 34 { GOOD } else { BAD }))
                    .collect();
                let plot = small_plot("mv_hist", 170.0).include_y(0.0).y_grid_spacer(value_marks).x_grid_spacer(marks_every(20.0)).x_axis_formatter(|m, _| format!("{:.0}%", m.value));
                plot.show(ui, |p| {
                    p.bar_chart(BarChart::new(bars).name("первых пуль"));
                    p.vline(VLine::new(34.0).color(WARN).width(2.0_f32).name("порог точности 34%"));
                });
                ui.label(RichText::new("высота — число первых пуль; зелёные — скорость, на которой первая пуля точная; красные — неточная; жёлтая линия — порог 34%").small().color(MUTED));
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("По оружию").strong());
                let mut by: BTreeMap<String, (u32, u32, u32, f32, bool)> = BTreeMap::new();
                for s in &r.shots {
                    let e = by.entry(weapons::display(&s.weapon)).or_default();
                    e.4 = weapons::needs_stop(&s.weapon);
                    e.0 += 1;
                    if s.hit {
                        e.1 += 1;
                    }
                    if s.spray_idx == 1 {
                        e.2 += 1;
                        if s.accurate {
                            e.3 += 1.0;
                        }
                    }
                }
                let mut rows: Vec<_> = by.into_iter().collect();
                rows.sort_by_key(|x| std::cmp::Reverse(x.1.0));
                egui::Grid::new("mv_w").num_columns(4).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
                    for h in ["оружие", "выстрелов", "попаданий", "точных 1-х пуль"] {
                        ui.label(RichText::new(h).small().color(MUTED));
                    }
                    ui.end_row();
                    for (w, (n, h, f, a, stop)) in rows.iter().take(8) {
                        ui.label(w);
                        ui.label(n.to_string());
                        ui.label(format!("{:.0}%", pct(*h as usize, *n as usize)));
                        let first = if *f > 0 { format!("{:.0}% из {f}", a / *f as f32 * 100.0) } else { "—".into() };
                        ui.label(if *stop { RichText::new(first) } else { RichText::new(format!("{first} *")).color(MUTED) });
                        ui.end_row();
                    }
                });
                if rows.iter().take(8).any(|r| !r.1.4) {
                    ui.label(RichText::new("* с этим оружием стреляют и на бегу: в общую долю точных первых пуль оно не входит").small().color(MUTED));
                }
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Первые пули на самой большой скорости, ед/с").strong());
                let mut worst: Vec<_> = r.shots.iter().filter(|s| s.spray_idx == 1 && !s.accurate && weapons::needs_stop(&s.weapon)).collect();
                worst.sort_by(|a, b| b.speed.total_cmp(&a.speed));
                ui.horizontal_wrapped(|ui| {
                    for s in worst.iter().take(12) {
                        if let Some(n) = moment_button(ui, l, s.round, s.tick, &format!("{} {:.0}", weapons::display(&s.weapon), s.speed)) {
                            nav = Some(n);
                        }
                    }
                });
            });
        });
    });
    nav
}

// ------------------------------------------------------------------ aim

pub fn aim(ui: &mut egui::Ui, l: &Loaded, p: Pid, _st: &mut StatsState, cfg: &Config) -> Option<Nav> {
    let r = l.a.player(p)?;
    let a = &r.aim;
    let mut nav = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("aim").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let o = others(l, p, |x| x.aim.xhair_median);
            theme::stat(ui, "прицел при появлении врага", theme::opt(a.xhair_median, "°", 1), compare_color(a.xhair_median, o, false), vs(o, "°", 1));
            let o = others(l, p, |x| x.aim.xhair_good_pct);
            theme::stat(ui, "прицел ≤5° от головы", theme::opt(a.xhair_good_pct, "%", 0), compare_color(a.xhair_good_pct, o, true), vs(o, "%", 0));
            let o = others(l, p, |x| x.aim.reaction_median_ms);
            theme::stat(ui, "реакция", theme::opt(a.reaction_median_ms, " мс", 0), compare_color(a.reaction_median_ms, o, false), vs(o, " мс", 0));
            let o = others(l, p, |x| x.aim.ttk_median_ms);
            theme::stat(ui, "до убийства", theme::opt(a.ttk_median_ms, " мс", 0), compare_color(a.ttk_median_ms, o, false), vs(o, " мс", 0));
            let o = others(l, p, |x| x.aim.saw_first_pct);
            theme::stat(
                ui,
                "заметил врага первым",
                theme::opt(a.saw_first_pct, "%", 0),
                compare_color(a.saw_first_pct, o, true),
                Some(format!(
                    "из {} дуэлей без ничьей{}",
                    a.saw_first_decided,
                    a.won_when_saw_first_pct.map(|w| format!(" · тогда выиграл {w:.0}%")).unwrap_or_default()
                )),
            )
            .on_hover_text("Заметил — враг виден и не дальше 30° от прицела. Ничья — заметили друг друга с разницей меньше 60 мс.");
            let hs = (a.hits_total > 0).then(|| pct(a.head_hits as usize, a.hits_total as usize));
            let o = others(l, p, |x| (x.aim.hits_total > 0).then(|| pct(x.aim.head_hits as usize, x.aim.hits_total as usize)));
            theme::stat(ui, "попаданий в голову", theme::opt(hs, "%", 0), compare_color(hs, o, true), vs(o, "%", 0));
            let o = others(l, p, |x| x.aim.spray_err_median);
            theme::stat(ui, "ошибка в спрее (с отдачей)", theme::opt(a.spray_err_median, "°", 1), compare_color(a.spray_err_median, o, false), vs(o, "°", 1));
        });
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            theme::card(ui, |ui| {
                ui.label(RichText::new("Где был прицел, когда враг появился (0 — голова; ниже нуля — прицел ниже головы)").strong());
                let pts: Vec<[f64; 2]> = l.a.duels_of(p).filter_map(|d| Some([d.xhair_yaw? as f64, -(d.xhair_pitch? as f64)])).filter(|v| v[0].abs() < 60.0 && v[1].abs() < 40.0).collect();
                let circle: Vec<[f64; 2]> = (0..=64).map(|i| {
                    let t = i as f64 / 64.0 * std::f64::consts::TAU;
                    [5.0 * t.cos(), 5.0 * t.sin()]
                }).collect();
                small_plot("xh", 300.0).data_aspect(1.0).include_x(-20.0).include_x(20.0).include_y(-15.0).include_y(15.0).show(ui, |pl| {
                    pl.line(Line::new(PlotPoints::from(circle)).color(GOOD).name("5°"));
                    pl.points(Points::new(PlotPoints::from(pts)).radius(3.5_f32).color(theme::ACCENT).name("дуэли"));
                });
                ui.label(RichText::new("точка — одна дуэль, зелёный круг — 5° вокруг головы; по X — влево/вправо, по Y — выше/ниже").small().color(MUTED));
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Время реакции (от появления врага до первого выстрела), мс").strong());
                let mut bins = [0u32; 24];
                for d in l.a.duels_of(p) {
                    if let Some(rt) = d.reaction_ms.filter(|&x| (80.0..1200.0).contains(&x)) {
                        bins[(rt / 50.0) as usize] += 1;
                    }
                }
                let bars: Vec<Bar> = bins.iter().enumerate().map(|(i, &n)| Bar::new(i as f64 * 50.0 + 25.0, n as f64).width(45.0)).collect();
                small_plot("rt", 160.0).include_y(0.0).y_grid_spacer(value_marks).x_grid_spacer(marks_every(200.0)).show(ui, |pl| {
                    pl.bar_chart(BarChart::new(bars).color(theme::ACCENT).name("дуэлей"));
                    if let Some(o) = others(l, p, |x| x.aim.reaction_median_ms) {
                        pl.vline(VLine::new(o as f64).color(WARN).width(2.0_f32).name("медиана остальных"));
                    }
                });
                ui.label(RichText::new("столбец — число дуэлей; жёлтая линия — медиана остальных игроков матча").small().color(MUTED));
            });
            let ui = &mut cols[1];
            theme::card(ui, |ui| {
                ui.label(RichText::new("Попадания по номеру пули в очереди").strong());
                let labels = ["1-я", "2–4", "5–9", "10+"];
                let mine: Vec<Bar> = a.by_bullet.iter().enumerate().map(|(i, b)| Bar::new(i as f64 - 0.18, b.acc() as f64).width(0.34).name(format!("{} ({} выстр.)", labels[i], b.shots))).collect();
                let oth: Vec<Bar> = (0..4)
                    .map(|i| {
                        let v = others(l, p, |x| (x.aim.by_bullet[i].shots >= 5).then(|| x.aim.by_bullet[i].acc())).unwrap_or(0.0);
                        Bar::new(i as f64 + 0.18, v as f64).width(0.34).name(labels[i])
                    })
                    .collect();
                let plot = small_plot("bul", 170.0)
                    .include_y(0.0)
                    .y_grid_spacer(value_marks)
                    .y_axis_formatter(|m, _| format!("{:.0}%", m.value))
                    .x_grid_spacer(marks_every(1.0))
                    .x_axis_formatter(move |m, _| if m.value < 0.0 { String::new() } else { labels.get(m.value as usize).map(|s| s.to_string()).unwrap_or_default() });
                plot.show(ui, |pl| {
                    pl.bar_chart(BarChart::new(mine).color(theme::ACCENT).name("ты, %"));
                    pl.bar_chart(BarChart::new(oth).color(Color32::from_gray(120)).name("остальные, %"));
                });
                ui.label(RichText::new("бирюзовые — ты, серые — остальные (% попаданий); внизу — какая по счёту пуля в очереди").small().color(MUTED));
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Куда попадал").strong());
                egui::Grid::new("aim_hit").num_columns(2).show(ui, |ui| {
                    for (g, n) in &a.hitgroups {
                        ui.label(RichText::new(g).color(MUTED));
                        ui.add(egui::ProgressBar::new(*n as f32 / a.hits_total.max(1) as f32).desired_width(200.0).text(n.to_string()));
                        ui.end_row();
                    }
                });
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Прочее").strong());
                egui::Grid::new("aim_misc").num_columns(2).spacing([14.0, 3.0]).show(ui, |ui| {
                    let mut row = |k: &str, v: String| {
                        ui.label(RichText::new(k).color(MUTED));
                        ui.label(v);
                        ui.end_row();
                    };
                    row("флик: пиковая скорость", theme::opt(a.flick_peak_median, "°/с", 0));
                    row("коррекций прицела до выстрела", theme::opt(a.corrections_mean, "", 1));
                    row("ошибка в момент выстрела", theme::opt(a.err_at_shot_median, "°", 1));
                    row("ослеплён за матч", format!("{:.0} с, смертей ослеплённым {}", a.blind_secs, a.deaths_flashed));
                    if a.awp_shots > 0 {
                        row("AWP", format!("{} выстр., {} попаданий", a.awp_shots, a.awp_hits));
                        row("AWP: без прицела / в движении", format!("{} / {}", a.awp_noscope, a.awp_moving));
                        row("AWP: прицел → выстрел", theme::opt(a.awp_scope_to_shot_ms, " мс", 0));
                    }
                    match &a.sens {
                        Some(s) => {
                            let cm = (cfg.mouse_dpi > 0).then(|| demolens_core::analysis::aim::cm360(s.deg_per_count, cfg.mouse_dpi)).flatten();
                            row("чувствительность (оценка)", format!("≈ {:.2} · разброс {:.0}% · экспериментально", s.sensitivity, s.spread * 100.0));
                            row("см/360°", cm.map(|c| format!("{c:.0} (по {} тикам)", s.samples)).unwrap_or_else(|| "укажи DPI в настройках".into()));
                        }
                        None => row("чувствительность", "нет данных мыши".into()),
                    }
                });
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Худший прицел при появлении врага").strong());
                let mut v: Vec<(usize, _)> = l.a.duels.iter().enumerate().filter(|(_, d)| d.player == p && d.xhair.is_some()).collect();
                v.sort_by(|a, b| b.1.xhair.unwrap_or(0.0).total_cmp(&a.1.xhair.unwrap_or(0.0)));
                ui.horizontal_wrapped(|ui| {
                    for (i, d) in v.iter().take(10) {
                        let txt = format!("р{} {} {} — {:.0}°", d.round, l.round_time(d.round, d.contact_tick), l.name(d.enemy), d.xhair.unwrap_or(0.0));
                        if ui.add(egui::Button::new(RichText::new(txt).small()).small()).on_hover_text("открыть дуэль").clicked() {
                            nav = Some(Nav::Duel(*i));
                        }
                    }
                });
            });
        });
    });
    nav
}

// ------------------------------------------------------------------ utility

/// Grenades of one kind, a row each: when, from where to where, and what came of it.
fn throws_table(ui: &mut egui::Ui, l: &Loaded, u: &Utility, kind: GrenadeKind, list: &[(Throw, String, String)]) -> Option<Nav> {
    let (title, heads): (&str, &[&str]) = match kind {
        GrenadeKind::Smoke => ("Смоки", &["", "откуда", "куда"]),
        GrenadeKind::Flash => ("Флешки", &["", "куда", "врагов", "врагам, с", "своим, с", "убийство"]),
        GrenadeKind::He => ("HE", &["", "куда", "врагов", "урон", "своим", "убийство"]),
        GrenadeKind::Molotov => ("Молотовы", &["", "куда", "горел, с", "врагов", "урон", "своим", "убийство"]),
        GrenadeKind::Decoy => ("Декои", &["", "откуда", "куда"]),
    };
    let rows: Vec<_> = list.iter().filter(|t| t.0.kind == kind).collect();
    let mut nav = None;
    let plain = Color32::from_gray(220);
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).strong().color(theme::grenade_color(kind)));
            ui.label(RichText::new(if rows.is_empty() { "не бросал".to_string() } else { rows.len().to_string() }).color(MUTED));
        });
        if rows.is_empty() {
            return;
        }
        egui::Grid::new(("throws", title)).num_columns(heads.len()).striped(true).spacing([10.0, 2.0]).show(ui, |ui| {
            for h in heads {
                ui.label(RichText::new(*h).small().color(MUTED));
            }
            ui.end_row();
            for (t, from, to) in rows {
                // the replay opens on the throw, so the flight is seen too
                if let Some(n) = moment_button(ui, l, t.round, t.thrown, "") {
                    nav = Some(n);
                }
                let killed = |ui: &mut egui::Ui, yes: bool| ui.label(if yes { RichText::new("да").color(GOOD) } else { RichText::new("—").color(MUTED) });
                match kind {
                    GrenadeKind::Smoke | GrenadeKind::Decoy => {
                        ui.label(RichText::new(from).color(MUTED));
                        ui.label(to);
                    }
                    GrenadeKind::Flash => {
                        ui.label(to);
                        if let Some(f) = u.flashes_detail.iter().find(|f| f.tick == t.tick) {
                            ui.label(f.enemies.to_string());
                            ui.label(RichText::new(format!("{:.1}", f.enemy_secs)).color(if f.enemy_secs >= 2.0 { GOOD } else if f.enemy_secs < 0.7 { BAD } else { plain }));
                            ui.label(RichText::new(format!("{:.1}", f.team_secs)).color(if f.team_secs > 1.0 { BAD } else { MUTED }));
                            killed(ui, f.led_to_kill);
                        }
                    }
                    GrenadeKind::He | GrenadeKind::Molotov => {
                        ui.label(to);
                        if kind == GrenadeKind::Molotov {
                            ui.label(RichText::new(theme::opt(t.secs, "", 1)).color(MUTED));
                        }
                        ui.label(t.enemies.to_string());
                        ui.label(RichText::new(t.damage.to_string()).color(if t.damage >= 30 { GOOD } else if t.damage == 0 { MUTED } else { plain }));
                        ui.label(RichText::new(t.team_damage.to_string()).color(if t.team_damage > 0 { BAD } else { MUTED }));
                        killed(ui, t.kills > 0);
                    }
                }
                ui.end_row();
            }
        });
        if kind == GrenadeKind::Flash {
            ui.label(RichText::new("врагов — ослеплённых на 1 с и дольше; врагам, своим — сумма по всем, включая более короткие").small().color(MUTED));
        }
    });
    nav
}

pub fn utility(ui: &mut egui::Ui, l: &Loaded, p: Pid, st: &mut StatsState, radars: &mut RadarImages) -> Option<Nav> {
    let r = l.a.player(p)?;
    let u = &r.utility;
    let mut nav = None;
    // decoys are rare: they take up space only for a player who threw one
    let mut kinds = vec![GrenadeKind::Smoke, GrenadeKind::Flash, GrenadeKind::He, GrenadeKind::Molotov];
    if u.decoys > 0 {
        kinds.push(GrenadeKind::Decoy);
    }
    if st.util_kind.is_some_and(|k| !kinds.contains(&k)) {
        st.util_kind = None;
    }
    ui.horizontal_wrapped(|ui| {
        let decoys = if u.decoys > 0 { format!(" · декои {}", u.decoys) } else { String::new() };
        theme::stat(ui, "брошено", format!("{}", u.smokes + u.flashes + u.hes + u.molotovs + u.decoys), None, Some(format!("смоки {} · флешки {} · HE {} · молотовы {}{decoys}", u.smokes, u.flashes, u.hes, u.molotovs)));
        let o = others(l, p, |x| Some(x.utility.per_round));
        theme::stat(ui, "за раунд", format!("{:.1}", u.per_round), compare_color(Some(u.per_round), o, true), vs(o, "", 1));
        let per = (u.flashes > 0).then(|| u.enemy_blind_secs / u.flashes as f32);
        let o = others(l, p, |x| (x.utility.flashes > 0).then(|| x.utility.enemy_blind_secs / x.utility.flashes as f32));
        theme::stat(ui, "ослепление врагов на флешку", theme::opt(per, " с", 1), compare_color(per, o, true), vs(o, " с", 1));
        theme::stat(ui, "ослепил своих", format!("{:.0} с", u.team_blind_secs), (u.team_blind_secs > u.enemy_blind_secs && u.team_blind_secs > 3.0).then_some(BAD), Some(format!("себя {:.0} с", u.self_blind_secs)));
        theme::stat(ui, "пустых флешек", format!("{} из {}", u.useless_flashes, u.flashes), None, Some(format!("флешка → убийство: {}", u.flash_kills)))
            .on_hover_text("Пустая — все враги вместе ослеплены меньше чем на 0.7 с.");
        theme::stat(ui, "урон гранатами", format!("{}", u.he_damage + u.fire_damage), None, Some(format!("HE {} · огонь {} · по своим {}", u.he_damage, u.fire_damage, u.team_util_damage)));
        theme::stat(ui, "не брошено при смерти", format!("${}", u.unused_value), (u.unused_value as f32 / r.movement.deaths.max(1) as f32 >= 350.0).then_some(WARN), Some(format!("{} гранат", u.unused_at_death)));
    });
    ui.add_space(6.0);
    let avail = ui.available_size();
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(430.0);
            theme::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Показать:").strong());
                    ui.selectable_value(&mut st.util_kind, None, "все");
                    for &k in &kinds {
                        ui.selectable_value(&mut st.util_kind, Some(k), RichText::new(k.label_ru()).color(theme::grenade_color(k)));
                    }
                });
            });
            ui.add_space(4.0);
            if st.throws.as_ref().is_none_or(|t| t.player != p || t.key != l.key) {
                st.throws = Some(Throws::of(l, p));
            }
            let list = st.throws.as_ref().map(|t| t.list.as_slice()).unwrap_or_default();
            let shown = |k: GrenadeKind| st.util_kind.is_none_or(|x| x == k);
            egui::ScrollArea::vertical().id_salt("util_list").max_height(avail.y - 60.0).show(ui, |ui| {
                for k in kinds.iter().copied().filter(|&k| shown(k)) {
                    if let Some(n) = throws_table(ui, l, u, k, list) {
                        nav = Some(n);
                    }
                    ui.add_space(4.0);
                }
                theme::card(ui, |ui| {
                    ui.label(RichText::new("Повторяющиеся раскидки (откуда → куда)").strong());
                    let lineups: Vec<_> = u.lineups.iter().filter(|ln| ln.kind.is_some_and(shown)).collect();
                    if lineups.is_empty() {
                        ui.label(RichText::new("одинаковых бросков не нашлось").color(MUTED));
                    }
                    for ln in lineups {
                        let k = ln.kind.map(|k| k.label_ru()).unwrap_or("?");
                        let rounds: Vec<String> = ln.rounds.iter().map(|r| r.to_string()).collect();
                        ui.label(format!("{k} ×{} — раунды {}", ln.count, rounds.join(", ")));
                    }
                });
            });
        });
        if let Some(meta) = l.meta.clone() {
            let size = ui.available_size();
            let (_resp, painter, cv) = radar::show(ui, radars, &meta, &mut st.util_radar, size);
            for g in l.m.grenades.iter().filter(|g| g.thrower == Some(p) && st.util_kind.is_none_or(|k| g.kind == k)) {
                let col = theme::grenade_color(g.kind);
                let pts: Vec<_> = g.points.iter().map(|(_, v)| cv.world(*v)).collect();
                if pts.len() >= 2 {
                    painter.add(egui::Shape::line(pts.clone(), Stroke::new(1.3_f32, col.gamma_multiply(0.5))));
                    painter.circle_filled(pts[0], cv.dot(2.0), col.gamma_multiply(0.6));
                }
                if let Some(end) = pts.last() {
                    painter.circle_filled(*end, cv.dot(4.0), col);
                    painter.circle_stroke(*end, cv.dot(4.0), Stroke::new(1.0_f32, Color32::BLACK));
                }
            }
            for ln in &u.lineups {
                if st.util_kind.is_some_and(|k| ln.kind != Some(k)) {
                    continue;
                }
                let a = cv.world(ln.from);
                let b = cv.world(ln.to);
                painter.circle_stroke(b, cv.dot(9.0), Stroke::new(1.5_f32, Color32::WHITE));
                painter.text(b + vec2(10.0, -10.0), egui::Align2::LEFT_BOTTOM, format!("×{}", ln.count), egui::FontId::proportional(12.0), Color32::WHITE);
                painter.circle_stroke(a, cv.dot(4.0), Stroke::new(1.0_f32, Color32::WHITE));
            }
        }
    });
    nav
}
