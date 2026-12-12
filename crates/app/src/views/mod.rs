//! Screens of one match. `MatchView` holds per-tab state; tabs return a `Nav` to jump elsewhere
//! (e.g. "show this moment in the replay").

pub mod duels;
pub mod map;
pub mod overview;
pub mod replay;
pub mod stats;

use crate::export;
use crate::radar::RadarImages;
use crate::theme::{self, MUTED};
use demolens_core::analysis::Analysis;
use demolens_core::config::{Config, Paths};
use demolens_core::demo::{MatchData, Pid, Side, Team};
use demolens_core::export as core_export;
use demolens_core::maps::MapMeta;
use eframe::egui::{self, RichText};
use egui_plot::{GridInput, GridMark};
use std::sync::Arc;

pub struct Loaded {
    pub key: String,
    /// When the match was played, if known.
    pub time: Option<i64>,
    pub m: Arc<MatchData>,
    pub a: Arc<Analysis>,
    pub meta: Option<MapMeta>,
}

impl Loaded {
    pub fn new(paths: &Paths, key: String, time: Option<i64>, m: MatchData, a: Analysis) -> Self {
        let meta = MapMeta::get(paths, &m.meta.map);
        Loaded { key, time, m: Arc::new(m), a: Arc::new(a), meta }
    }
    pub fn team_name(&self, t: Team) -> String {
        let i = if t == Team::A { 0 } else { 1 };
        self.m.meta.team_names[i].clone().unwrap_or_else(|| if t == Team::A { "Команда A".into() } else { "Команда B".into() })
    }
    pub fn name(&self, p: Pid) -> &str {
        self.m.players.get(p as usize).map(|x| x.name.as_str()).unwrap_or("?")
    }
    pub fn side(&self, p: Pid, round: u16) -> Option<Side> {
        self.m.side_of(p, round)
    }
    /// Seconds into the round of `tick`, as m:ss.
    pub fn round_time(&self, round: u16, tick: i32) -> String {
        self.m.round(round).map(|r| theme::mmss(r.secs(tick))).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Map,
    Replay,
    Duels,
    Movement,
    Aim,
    Utility,
}

impl Tab {
    pub const ALL: [Tab; 7] = [Tab::Overview, Tab::Map, Tab::Replay, Tab::Duels, Tab::Movement, Tab::Aim, Tab::Utility];
    pub fn label(self) -> &'static str {
        match self {
            Tab::Overview => "Обзор",
            Tab::Map => "Карта",
            Tab::Replay => "Повтор",
            Tab::Duels => "Дуэли",
            Tab::Movement => "Мувмент",
            Tab::Aim => "Аим",
            Tab::Utility => "Гранаты",
        }
    }
}

pub enum Nav {
    Replay { round: u16, tick: i32 },
    Duel(usize),
}

pub struct MatchView {
    pub tab: Tab,
    pub focus: Pid,
    pub map: map::MapState,
    pub replay: replay::ReplayState,
    pub duels: duels::DuelsState,
    pub stats: stats::StatsState,
    note: Option<export::Note>,
}

impl MatchView {
    pub fn new(l: &Loaded, focus: Option<&str>, cfg: &Config) -> Self {
        let focus = focus.and_then(|n| l.m.pid_by_name(n)).or_else(|| l.m.pid_by_name(&cfg.nick)).unwrap_or(0);
        let mut replay = replay::ReplayState::default();
        if let Some(r) = l.m.rounds.first() {
            replay.round = r.num;
            replay.tick = r.freeze_end as f64;
        }
        MatchView { tab: Tab::Overview, focus, map: map::MapState::new(l), replay, duels: Default::default(), stats: Default::default(), note: None }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, l: &Loaded, radars: &mut RadarImages, paths: &Paths, cfg: &Config) {
        self.header(ui, l, paths);
        if let Some(n) = &self.note {
            n.show(ui);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for t in Tab::ALL {
                let sel = self.tab == t;
                let txt = RichText::new(t.label()).size(15.5);
                if ui.selectable_label(sel, if sel { txt.strong() } else { txt }).clicked() {
                    self.tab = t;
                }
            }
        });
        ui.separator();
        let nav = match self.tab {
            Tab::Overview => overview::ui(ui, l, &mut self.focus),
            Tab::Map => map::ui(ui, l, self.focus, &mut self.map, radars),
            Tab::Replay => replay::ui(ui, l, self.focus, &mut self.replay, radars),
            Tab::Duels => duels::ui(ui, l, self.focus, &mut self.duels, radars),
            Tab::Movement => stats::movement(ui, l, self.focus, &mut self.stats),
            Tab::Aim => stats::aim(ui, l, self.focus, &mut self.stats, cfg),
            Tab::Utility => stats::utility(ui, l, self.focus, &mut self.stats, radars),
        };
        match nav {
            Some(Nav::Replay { round, tick }) => {
                self.replay.jump(l, round, tick);
                self.tab = Tab::Replay;
            }
            Some(Nav::Duel(i)) => {
                self.duels.select(l, i);
                self.tab = Tab::Duels;
            }
            None => {}
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, l: &Loaded, paths: &Paths) {
        let m = &l.m;
        let sc = m.score();
        ui.horizontal(|ui| {
            ui.heading(RichText::new(theme::pretty_map(&m.meta.map)).strong());
            ui.add_space(12.0);
            let my_team = m.players.get(self.focus as usize).and_then(|p| p.team);
            for (i, t) in [Team::A, Team::B].into_iter().enumerate() {
                let won = sc[i] > sc[1 - i];
                let mine = my_team == Some(t);
                let name = l.team_name(t);
                let txt = RichText::new(format!("{name} {}", sc[i])).size(18.0);
                ui.label(if mine { txt.strong().color(if won { theme::GOOD } else { theme::BAD }) } else { txt.color(egui::Color32::from_gray(200)) });
                if i == 0 {
                    ui.label(RichText::new(":").size(18.0));
                }
            }
            ui.label(RichText::new(format!("· {} раундов", m.rounds.len())).color(MUTED));
            if !m.timeline.has_inputs {
                ui.label(RichText::new("· без данных о клавишах и мыши").color(MUTED));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut players: Vec<(Pid, &str, Option<Team>)> = m.players.iter().enumerate().map(|(i, p)| (i as Pid, p.name.as_str(), p.team)).collect();
                players.sort_by_key(|p| (p.2 != my_team, p.1.to_lowercase()));
                egui::ComboBox::from_id_salt("focus").width(180.0).selected_text(RichText::new(l.name(self.focus)).strong()).show_ui(ui, |ui| {
                    for (p, name, team) in players {
                        let c = if team == my_team { theme::GOOD } else { theme::MUTED };
                        ui.selectable_value(&mut self.focus, p, RichText::new(name).color(c));
                    }
                });
                ui.label(RichText::new("игрок:").color(MUTED));
                ui.add_space(8.0);
                let menu = ui.menu_button("Для нейросети ⏷", |ui| export::choices(ui, &format!("JSON: весь матч глазами {} и задание найти слабые стороны", l.name(self.focus))));
                menu.response.on_hover_text("выгрузить матч так, чтобы нейросеть нашла слабые стороны выбранного игрока");
                if let Some(how) = menu.inner.flatten() {
                    self.note = Some(match core_export::match_text(m, &l.a, self.focus, l.time) {
                        Ok(text) => export::deliver(ui.ctx(), paths, how, &core_export::match_file_name(m, l.name(self.focus), l.time), text),
                        Err(e) => export::Note::new(false, format!("Выгрузка не получилась: {e:#}")),
                    });
                }
            });
        });
    }
}

/// Axis marks every `step`, each with a label. The default marks of egui_plot are powers of ten, so
/// on a small plot often only the zero gets a label.
pub fn marks_every(step: f64) -> impl Fn(GridInput) -> Vec<GridMark> {
    move |g| {
        let (first, last) = ((g.bounds.0 / step).ceil(), (g.bounds.1 / step).floor());
        if !(0.0..200.0).contains(&(last - first)) {
            return vec![];
        }
        (first as i64..=last as i64).map(|i| GridMark { value: i as f64 * step, step_size: step }).collect()
    }
}

/// Three or four round marks from zero to the top of the value axis; whole numbers only.
pub fn value_marks(g: GridInput) -> Vec<GridMark> {
    marks_every(round_step(g.bounds.1))(g)
}

fn round_step(top: f64) -> f64 {
    let raw = (top / 4.0).max(1.0);
    let p = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0].into_iter().map(|k| k * p).find(|s| *s >= raw).unwrap_or(10.0 * p)
}

/// "▶ р5 0:43 label" button that jumps to the replay.
pub fn moment_button(ui: &mut egui::Ui, l: &Loaded, round: u16, tick: i32, label: &str) -> Option<Nav> {
    let txt = format!("▶ р{} {} {}", round, l.round_time(round, tick), label);
    ui.add(egui::Button::new(RichText::new(txt).small()).small()).on_hover_text("показать в повторе").clicked().then_some(Nav::Replay { round, tick })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_plots_get_labelled_marks() {
        let at = |lo: f64, hi: f64| value_marks(GridInput { bounds: (lo, hi), base_step_size: 1.0 }).iter().map(|m| m.value).collect::<Vec<_>>();
        assert_eq!(at(-0.4, 9.4), [0.0, 5.0]);
        assert_eq!(at(-0.1, 3.2), [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(at(-300.0, 6800.0), [0.0, 2000.0, 4000.0, 6000.0]);
        // a plot without data yet
        assert!(at(f64::INFINITY, f64::NEG_INFINITY).is_empty());
        assert!(at(f64::NAN, f64::NAN).is_empty());
    }
}