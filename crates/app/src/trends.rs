//! Trends: one metric of the focus player across matches, with a moving average.

use crate::export::{self, How};
use crate::theme::{self, MUTED};
use crossbeam_channel::Receiver;
use demolens_core::analysis::PlayerReport;
use demolens_core::analysis::geom::pct;
use demolens_core::config::Paths;
use demolens_core::export::Picked;
use demolens_core::pipeline::Pipeline;
use demolens_core::store::{self, Stage};
use eframe::egui::{self, Color32, RichText};
use egui_plot::{Line, Plot, PlotPoints, Points};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const METRICS: [(&str, &str, bool); 15] = [
    ("Рейтинг", "", true),
    ("ADR", "", true),
    ("KAST", "%", true),
    ("Убийств в голову", "%", true),
    ("K/D", "", true),
    ("Прицел при появлении врага", "°", false),
    ("Реакция", " мс", false),
    ("Точных первых пуль", "%", true),
    ("Чистых контр-стрейфов", "%", true),
    ("Смертей без размена в одиночку", "%", false),
    ("Смертей со спины", "%", false),
    ("Ослепление врагов на флешку", " с", true),
    ("Пустых флешек", "%", false),
    ("Не брошено гранат на смерть", " $", false),
    ("Опенинги (убийства − смерти)", "", true),
];

fn value(i: usize, r: &PlayerReport) -> Option<f32> {
    let b = &r.basic;
    let d = r.movement.deaths.max(1) as usize;
    match i {
        0 => Some(b.rating),
        1 => Some(b.adr),
        2 => Some(b.kast),
        3 => Some(b.hs_pct),
        4 => Some(b.kills as f32 / b.deaths.max(1) as f32),
        5 => r.aim.xhair_median,
        6 => r.aim.reaction_median_ms,
        7 => (r.movement.first_shots >= 5).then_some(r.movement.accurate_first_pct),
        8 => (r.movement.stops >= 5).then(|| pct(r.movement.stops_good as usize, r.movement.stops as usize)),
        9 => (b.deaths > 0).then(|| pct(r.positioning.deaths_alone_untraded as usize, d)),
        10 => (b.deaths > 0).then(|| pct(r.positioning.deaths_from_behind as usize, d)),
        11 => (r.utility.flashes > 0).then(|| r.utility.enemy_blind_secs / r.utility.flashes as f32),
        12 => (r.utility.flashes > 0).then(|| r.utility.useless_flash_pct()),
        13 => (b.deaths > 0).then(|| r.utility.unused_value as f32 / d as f32),
        14 => Some(b.opening_kills as f32 - b.opening_deaths as f32),
        _ => None,
    }
}

#[derive(Clone)]
pub struct Row {
    pub key: String,
    pub time: i64,
    pub map: String,
    pub score: Option<(u16, u16)>,
    pub vals: Vec<Option<f32>>,
}

/// A multi-match export running in the background.
struct Export {
    how: How,
    nick: String,
    map: Option<String>,
    since: Option<i64>,
    total: usize,
    done: Arc<AtomicUsize>,
    /// The text, matches inside, matches that could not be read.
    rx: Receiver<Result<(String, usize, usize), String>>,
}

pub struct Trends {
    rows: Vec<Row>,
    rx: Option<Receiver<Vec<Row>>>,
    loaded_for: Option<usize>,
    metric: usize,
    map: Option<String>,
    export: Option<Export>,
    export_last: usize,
    /// Compare the matches from this moment on with the earlier ones.
    export_since: Option<i64>,
    note: Option<export::Note>,
}

/// The choice of "before and after": off, or from the start of one of the sittings (start, matches from there on).
/// It does not close the menu, so that the export can be started right after the choice.
fn since_menu(ui: &mut egui::Ui, sittings: &[(i64, usize)], since: &mut Option<i64>) {
    // another map or fewer matches: the chosen evening may be gone
    *since = since.filter(|s| sittings.iter().any(|x| x.0 == *s));
    let label = |(t, n): (i64, usize)| format!("с {} ({n} матч.)", fmt_time(t));
    let now = sittings.iter().copied().find(|x| Some(x.0) == *since).map(label).unwrap_or_else(|| "нет".into());
    ui.menu_button(format!("сравнить «до и после»: {now}"), |ui| {
        ui.selectable_value(since, None, "нет, все матчи вместе");
        if sittings.is_empty() {
            ui.label(RichText::new("сравнивать пока не с чем: нужны матчи хотя бы за два разных вечера").small().color(MUTED));
        }
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for x in sittings {
                ui.selectable_value(since, Some(x.0), label(*x));
            }
        });
    })
    .response
    .on_hover_text("матчи с выбранного вечера рядом с более ранними: видно, сдвинулись ли цели из прошлого разбора");
}

impl Default for Trends {
    fn default() -> Self {
        Trends { rows: vec![], rx: None, loaded_for: None, metric: 0, map: None, export: None, export_last: 20, export_since: None, note: None }
    }
}

impl Trends {
    pub fn loading(&self) -> bool {
        self.rx.is_some()
    }

    fn picked(&self, pipe: &Pipeline) -> Option<Picked> {
        let cfg = pipe.shared.cfg();
        demolens_core::export::pick(&pipe.shared.lib.read().unwrap(), &cfg, None, self.map.as_deref(), Some(self.export_last))
    }

    fn start_export(&mut self, ctx: &egui::Context, pipe: &Pipeline, paths: &Paths, how: How) {
        let Some(picked) = self.picked(pipe) else {
            self.note = Some(export::Note::new(false, "Нет разобранных матчей для выгрузки"));
            return;
        };
        let since = self.export_since;
        let (tx, rx) = crossbeam_channel::bounded(1);
        let done = Arc::new(AtomicUsize::new(0));
        self.note = None;
        self.export = Some(Export { how, nick: picked.nick.clone(), map: self.map.clone(), since, total: picked.matches.len(), done: done.clone(), rx });
        let (paths, ctx) = (paths.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = demolens_core::export::series_from_library(&paths, &picked, since, &|i| {
                done.store(i, Ordering::Relaxed);
                ctx.request_repaint();
            });
            let _ = tx.send(r.map(|(text, n, failed)| (text, n, failed.len())).map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        });
    }

    fn reload(&mut self, ctx: &egui::Context, pipe: &Pipeline, paths: &Paths) {
        let cfg = pipe.shared.cfg();
        // (key, focus nick, time, map, score)
        type Todo = (String, String, i64, String, Option<(u16, u16)>);
        let todo: Vec<Todo> = pipe
            .shared
            .lib
            .read()
            .unwrap()
            .entries
            .iter()
            .filter(|e| e.stage == Stage::Done)
            .filter_map(|e| {
                let focus = e.focus.clone().unwrap_or_else(|| cfg.nick.clone());
                let s = e.summary.as_ref()?;
                Some((e.key.clone(), focus.clone(), e.time(), s.map.clone(), s.score_for(&focus)))
            })
            .collect();
        self.loaded_for = Some(todo.len());
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.rx = Some(rx);
        let paths = paths.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut rows = vec![];
            for (key, focus, time, map, score) in todo {
                let dir = paths.match_dir(&key);
                let a = match store::load_analysis(&dir) {
                    Ok(a) => a,
                    Err(_) => match demolens_core::pipeline::load(&paths, &key) {
                        Ok((_, a)) => a,
                        Err(_) => continue,
                    },
                };
                let low = focus.to_lowercase();
                let Some(r) = a.players.iter().find(|r| r.name.to_lowercase() == low) else { continue };
                rows.push(Row { key, time, map, score, vals: (0..METRICS.len()).map(|i| value(i, r)).collect() });
            }
            rows.sort_by_key(|r| r.time);
            let _ = tx.send(rows);
            ctx.request_repaint();
        });
    }

    /// Returns a match key to open.
    pub fn ui(&mut self, ui: &mut egui::Ui, pipe: &Pipeline, paths: &Paths) -> Option<String> {
        let done = pipe.shared.lib.read().unwrap().entries.iter().filter(|e| e.stage == Stage::Done).count();
        if self.rx.is_none() && self.loaded_for != Some(done) {
            self.reload(ui.ctx(), pipe, paths);
        }
        if let Some(rx) = &self.rx
            && let Ok(rows) = rx.try_recv() {
                self.rows = rows;
                self.rx = None;
            }
        let mut open = None;
        let cfg = pipe.shared.cfg();
        ui.horizontal(|ui| {
            ui.heading(format!("Тренды — {}", if cfg.nick.is_empty() { "игрок в фокусе" } else { cfg.nick.as_str() }));
            ui.add_space(16.0);
            egui::ComboBox::from_id_salt("metric").width(280.0).selected_text(METRICS[self.metric].0).show_ui(ui, |ui| {
                for (i, m) in METRICS.iter().enumerate() {
                    ui.selectable_value(&mut self.metric, i, m.0);
                }
            });
            let mut maps: Vec<String> = self.rows.iter().map(|r| r.map.clone()).collect();
            maps.sort();
            maps.dedup();
            egui::ComboBox::from_id_salt("tmap").width(130.0).selected_text(self.map.as_deref().map(theme::pretty_map).unwrap_or_else(|| "все карты".into())).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.map, None, "все карты");
                for m in maps {
                    let label = theme::pretty_map(&m);
                    ui.selectable_value(&mut self.map, Some(m), label);
                }
            });
            if ui.button("⟳ пересчитать").clicked() {
                self.reload(ui.ctx(), pipe, paths);
            }
            let busy = self.export.is_some();
            let menu = ui.add_enabled_ui(!busy, |ui| {
                ui.menu_button("Для нейросети ⏷", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("последних матчей:");
                        ui.add(egui::DragValue::new(&mut self.export_last).range(1..=100));
                    });
                    let sittings = self.picked(pipe).map(|p| p.sittings()).unwrap_or_default();
                    since_menu(ui, &sittings, &mut self.export_since);
                    let map = self.map.as_deref().map(theme::pretty_map).unwrap_or_else(|| "все карты".into());
                    export::choices(ui, &format!("JSON: сводка по матчам ({map}) и задание найти слабые стороны"))
                })
            });
            menu.response.on_hover_text("выгрузить сводку по нескольким матчам, чтобы нейросеть нашла слабые стороны, которые повторяются");
            if let Some(how) = menu.inner.inner.flatten() {
                self.start_export(ui.ctx(), pipe, paths, how);
            }
            if let Some(x) = &self.export {
                ui.label(RichText::new(format!("собираю матч {} из {}", (x.done.load(Ordering::Relaxed) + 1).min(x.total), x.total)).color(MUTED));
            }
            if self.rx.is_some() || busy {
                ui.spinner();
            }
        });
        if let Some(x) = &self.export
            && let Ok(r) = x.rx.try_recv() {
                self.note = Some(match r {
                    Ok((text, n, failed)) => {
                        let mut note = export::deliver(ui.ctx(), paths, x.how, &demolens_core::export::series_file_name(&x.nick, x.map.as_deref(), n, x.since), text);
                        if failed > 0 {
                            note.text += &format!(". Не прочитано матчей: {failed}");
                        }
                        note
                    }
                    Err(e) => export::Note::new(false, format!("Выгрузка не получилась: {e}")),
                });
                self.export = None;
            }
        if let Some(n) = &self.note {
            n.show(ui);
        }
        let rows: Vec<&Row> = self.rows.iter().filter(|r| self.map.as_ref().is_none_or(|m| &r.map == m)).collect();
        if rows.is_empty() {
            ui.add_space(20.0);
            ui.label(RichText::new("Пока нет разобранных матчей. Тренды появятся, когда разберётся хотя бы один.").color(MUTED));
            return None;
        }
        let (name, unit, higher) = METRICS[self.metric];
        let pts: Vec<[f64; 2]> = rows.iter().enumerate().filter_map(|(i, r)| r.vals[self.metric].map(|v| [i as f64, v as f64])).collect();
        let mut avg = vec![];
        for i in 0..pts.len() {
            let w = &pts[i.saturating_sub(4)..=i];
            avg.push([pts[i][0], w.iter().map(|p| p[1]).sum::<f64>() / w.len() as f64]);
        }
        // last 5 vs before
        if pts.len() >= 6 {
            let n = pts.len();
            let recent = pts[n - 5..].iter().map(|p| p[1]).sum::<f64>() / 5.0;
            let before = pts[..n - 5].iter().map(|p| p[1]).sum::<f64>() / (n - 5) as f64;
            let better = if higher { recent > before } else { recent < before };
            let col = if (recent - before).abs() < before.abs() * 0.03 { Color32::from_gray(200) } else if better { theme::GOOD } else { theme::BAD };
            ui.label(RichText::new(format!("последние 5 матчей: {recent:.2}{unit}, раньше: {before:.2}{unit}")).color(col));
        }
        // the legend is above the plot: inside, it covers points in whatever corner it is
        ui.horizontal(|ui| {
            ui.label(RichText::new("●").color(theme::ACCENT));
            ui.label(RichText::new(name).small().color(MUTED));
            ui.label(RichText::new("—").strong().color(theme::WARN));
            ui.label(RichText::new("среднее за 5 матчей").small().color(MUTED));
        });
        let labels: Vec<String> = rows.iter().map(|r| format!("{} {}", fmt_time(r.time), theme::pretty_map(&r.map))).collect();
        let days: Vec<String> = rows.iter().map(|r| fmt_time(r.time)).collect();
        let vals: Vec<Option<f32>> = rows.iter().map(|r| r.vals[self.metric]).collect();
        Plot::new("trend")
            .height((ui.available_height() * 0.55).max(220.0))
            .allow_scroll(false)
            .x_axis_formatter(move |m, _| {
                let i = m.value.round();
                if (m.value - i).abs() > 1e-6 || i < 0.0 { String::new() } else { days.get(i as usize).cloned().unwrap_or_default() }
            })
            .label_formatter(move |_n, v| {
                // the nearest match and its value, not the cursor's y
                let i = v.x.round().max(0.0) as usize;
                match (labels.get(i), vals.get(i).copied().flatten()) {
                    (Some(l), Some(val)) => format!("{l}\n{val:.2}{unit}"),
                    _ => String::new(),
                }
            })
            .show(ui, |p| {
                p.line(Line::new(PlotPoints::from(pts.clone())).color(Color32::from_gray(110)).width(1.0_f32));
                p.points(Points::new(PlotPoints::from(pts.clone())).radius(4.0_f32).color(theme::ACCENT).name(name));
                p.line(Line::new(PlotPoints::from(avg)).color(theme::WARN).width(2.0_f32).name("среднее за 5 матчей"));
            });
        // rating and ADR are always shown: a third column only for another metric
        let extra = self.metric > 1;
        egui::ScrollArea::vertical().id_salt("trows").auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("trend_rows").num_columns(if extra { 6 } else { 5 }).striped(true).spacing([18.0, 3.0]).show(ui, |ui| {
                for h in ["дата", "карта", "счёт", "рейтинг", "ADR", name].into_iter().take(if extra { 6 } else { 5 }) {
                    ui.label(RichText::new(h).small().color(MUTED));
                }
                ui.end_row();
                for r in rows.iter().rev() {
                    if ui.link(fmt_time(r.time)).on_hover_text("открыть матч").clicked() {
                        open = Some(r.key.clone());
                    }
                    ui.label(theme::pretty_map(&r.map));
                    ui.label(r.score.map(|(a, b)| RichText::new(format!("{a}:{b}")).color(if a > b { theme::GOOD } else { theme::BAD })).unwrap_or_else(|| RichText::new("—")));
                    ui.label(theme::opt(r.vals[0], "", 2));
                    ui.label(theme::opt(r.vals[1], "", 0));
                    if extra {
                        ui.label(theme::opt(r.vals[self.metric], unit, 2));
                    }
                    ui.end_row();
                }
            });
        });
        open
    }
}

pub fn fmt_time(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local).format("%d.%m %H:%M").to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, Shape};

    /// The export menu without a window: every call is one frame.
    struct Menu {
        ctx: egui::Context,
        since: Option<i64>,
        texts: Vec<(String, Pos2)>,
    }

    impl Menu {
        fn frame(&mut self, events: Vec<Event>, sittings: &[(i64, usize)]) {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1200.0, 800.0))), events, ..Default::default() };
            let since = &mut self.since;
            let out = self.ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.menu_button("меню", |ui| {
                        since_menu(ui, sittings, since);
                        let _ = ui.button("сохранить");
                    });
                });
            });
            fn collect(s: &Shape, to: &mut Vec<(String, Pos2)>) {
                match s {
                    Shape::Text(t) => to.push((t.galley.text().to_owned(), t.visual_bounding_rect().center())),
                    Shape::Vec(v) => v.iter().for_each(|s| collect(s, to)),
                    _ => {}
                }
            }
            self.texts.clear();
            out.shapes.iter().for_each(|s| collect(&s.shape, &mut self.texts));
        }

        fn at(&self, text: &str) -> Option<Pos2> {
            self.texts.iter().find(|t| t.0.contains(text)).map(|t| t.1)
        }

        fn click(&mut self, text: &str, sittings: &[(i64, usize)]) {
            let pos = self.at(text).unwrap_or_else(|| panic!("no '{text}' in {:?}", self.texts));
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            for events in [vec![Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![], vec![]] {
                self.frame(events, sittings);
            }
        }
    }

    #[test]
    fn an_evening_can_be_chosen_and_exported_at_once() {
        let evenings = [(1_796_900_000, 4), (1_796_800_000, 9)];
        let mut m = Menu { ctx: egui::Context::default(), since: None, texts: vec![] };
        m.frame(vec![], &evenings);
        m.click("меню", &evenings);
        m.click("до и после»: нет", &evenings);
        m.click("(4 матч.)", &evenings);
        assert_eq!(m.since, Some(1_796_900_000));
        assert!(m.at(&format!("до и после»: с {}", fmt_time(1_796_900_000))).is_some(), "the choice is not shown: {:?}", m.texts);
        assert!(m.at("сохранить").is_some(), "the menu closed after the choice");

        m.click("(9 матч.)", &evenings);
        assert_eq!(m.since, Some(1_796_800_000));
        // the chosen evening is gone from the list, e.g. another map was picked
        m.frame(vec![], &evenings[..1]);
        assert_eq!(m.since, None);
        m.click("все матчи вместе", &evenings);
        assert_eq!(m.since, None);
    }
}
