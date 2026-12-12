//! Main window: navigation, match list, settings, log, drag-and-drop, screenshot mode.

use crate::Args;
use crate::radar::{Download, RadarImages};
use crate::theme::{self, ACCENT, BAD, GOOD, MUTED, WARN};
use crate::trends::{Trends, fmt_time};
use crate::views::{Loaded, MatchView, Tab};
use crossbeam_channel::Receiver;
use demolens_core::config::{Config, Paths};
use demolens_core::pipeline::{self, Job, Level, Pipeline};
use demolens_core::store::{Entry, Stage};
use eframe::egui::{self, Align, Color32, Layout, RichText};
use egui_extras::{Column, TableBuilder};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Matches,
    Match,
    Trends,
    Settings,
}

struct Loading {
    key: String,
    focus: Option<String>,
    rx: Receiver<Result<Loaded, String>>,
}

struct SettingsUi {
    loaded: bool,
    draft: Config,
    party: String,
    new_dir: String,
    check: Arc<Mutex<Option<Result<String, String>>>>,
    saved_at: Option<Instant>,
}

enum RowAction {
    Open(String, Option<String>),
    Room(String),
    Process(String),
    Reanalyze(String),
    Remove(String),
}

pub struct App {
    pipe: Pipeline,
    paths: Paths,
    page: Page,
    radars: RadarImages,
    current: Option<Loaded>,
    view: Option<MatchView>,
    loading: Option<Loading>,
    load_error: Option<String>,
    settings: SettingsUi,
    trends: Trends,
    link_text: String,
    path_text: String,
    log_open: bool,
    notice: Option<(String, Instant)>,
    shots: Option<Shots>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, paths: Paths, args: Args) -> Self {
        theme::setup(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let pipe = Pipeline::start(paths.clone(), Arc::new(move || ctx.request_repaint()));
        for p in &args.import {
            pipe.send(Job::Import(p.clone()));
        }
        let draft = pipe.shared.cfg();
        App {
            radars: RadarImages::new(paths.clone()),
            pipe,
            paths,
            page: Page::Matches,
            current: None,
            view: None,
            loading: None,
            load_error: None,
            settings: SettingsUi { loaded: false, party: String::new(), draft, new_dir: String::new(), check: Default::default(), saved_at: None },
            trends: Trends::default(),
            link_text: String::new(),
            path_text: String::new(),
            log_open: false,
            notice: None,
            shots: args.shots.map(Shots::new),
        }
    }

    fn notify(&mut self, s: impl Into<String>) {
        self.notice = Some((s.into(), Instant::now()));
    }

    fn open_match(&mut self, ctx: &egui::Context, key: &str, focus: Option<String>) {
        if self.current.as_ref().is_some_and(|c| c.key == key) {
            if let (Some(v), Some(l), Some(f)) = (self.view.as_mut(), self.current.as_ref(), focus.as_deref())
                && let Some(p) = l.m.pid_by_name(f) {
                    v.focus = p;
                }
            self.page = Page::Match;
            return;
        }
        if self.loading.as_ref().is_some_and(|l| l.key == key) {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let paths = self.paths.clone();
        let k = key.to_string();
        let ctx = ctx.clone();
        let time = self.pipe.shared.lib.read().unwrap().get(key).and_then(|e| e.played_at());
        std::thread::spawn(move || {
            let r = pipeline::load(&paths, &k).map(|(m, a)| Loaded::new(&paths, k.clone(), time, m, a)).map_err(|e| format!("{e:#}"));
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.loading = Some(Loading { key: key.to_string(), focus, rx });
        self.load_error = None;
        self.page = Page::Match;
    }

    fn poll_loading(&mut self) {
        let Some(ld) = &self.loading else { return };
        let Ok(r) = ld.rx.try_recv() else { return };
        let ld = self.loading.take().unwrap();
        match r {
            Ok(l) => {
                let cfg = self.pipe.shared.cfg();
                self.view = Some(MatchView::new(&l, ld.focus.as_deref(), &cfg));
                self.current = Some(l);
            }
            Err(e) => self.load_error = Some(e),
        }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        let mut n = 0;
        for p in dropped {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
            if demolens_core::demo::source::is_demo_name(&name) {
                self.pipe.send(Job::Import(p));
                n += 1;
            } else {
                self.notify(format!("{name}: это не демка CS2"));
            }
        }
        if n > 0 {
            self.notify(format!("добавлено демок: {n} — разбор пошёл"));
            self.page = Page::Matches;
        }
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop")));
            let r = ctx.screen_rect();
            p.rect_filled(r, 0.0, Color32::from_black_alpha(180));
            p.text(r.center(), egui::Align2::CENTER_CENTER, "Отпусти, чтобы разобрать демку (.dem, .dem.zst, .dem.gz)", egui::FontId::proportional(24.0), Color32::WHITE);
        }
    }

    // ------------------------------------------------------------------ top and bottom bars

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("◎ demolens").size(19.0).strong().color(ACCENT));
            ui.add_space(10.0);
            let mut nav = |ui: &mut egui::Ui, page: Page, label: String, enabled: bool| {
                let sel = self.page == page;
                let txt = RichText::new(label).size(15.5);
                if ui.add_enabled(enabled, egui::SelectableLabel::new(sel, if sel { txt.strong() } else { txt })).clicked() {
                    self.page = page;
                }
            };
            nav(ui, Page::Matches, "Матчи".into(), true);
            let title = match (&self.current, &self.loading) {
                (_, Some(_)) => "Матч: загрузка…".to_string(),
                (Some(l), None) => {
                    let s = l.m.score();
                    format!("Матч: {} {}:{}", theme::pretty_map(&l.m.meta.map), s[0], s[1])
                }
                _ => "Матч".into(),
            };
            let has = self.current.is_some() || self.loading.is_some();
            nav(ui, Page::Match, title, has);
            nav(ui, Page::Trends, "Тренды".into(), true);
            nav(ui, Page::Settings, "Настройки".into(), true);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("⟳ Проверить FACEIT").on_hover_text("поискать новые матчи сейчас").clicked() {
                    self.pipe.send(Job::Discover);
                }
                let lib = self.pipe.shared.lib.read().unwrap();
                if let Some(e) = lib.entries.iter().find(|e| e.stage == Stage::Processing) {
                    let (f, label) = e.progress.clone().unwrap_or((0.0, "разбор".into()));
                    ui.add(egui::ProgressBar::new(f).desired_width(170.0).text(format!("{} {:.0}%", label, f * 100.0)));
                    ui.spinner();
                }
                let queued = lib.entries.iter().filter(|e| e.stage == Stage::Ready).count();
                if queued > 0 {
                    ui.label(RichText::new(format!("в очереди {queued}")).color(MUTED));
                }
                drop(lib);
                if let Some((n, at)) = &self.notice
                    && at.elapsed() < Duration::from_secs(5) {
                        ui.label(RichText::new(n).color(WARN));
                    }
            });
        });
    }

    fn log_bar(&mut self, ui: &mut egui::Ui) {
        let lines: Vec<pipeline::LogLine> = {
            let l = self.pipe.shared.log.lock().unwrap();
            l.iter().rev().take(if self.log_open { 14 } else { 1 }).cloned().collect()
        };
        let color = |lv: Level| match lv {
            Level::Info => Color32::from_gray(190),
            Level::Ok => GOOD,
            Level::Warn => WARN,
            Level::Error => BAD,
        };
        ui.horizontal(|ui| {
            if ui.small_button(if self.log_open { "журнал ▾" } else { "журнал ▴" }).clicked() {
                self.log_open = !self.log_open;
            }
            if !self.log_open
                && let Some(l) = lines.first() {
                    ui.label(RichText::new(format!("{} {}", l.at.format("%H:%M:%S"), l.text)).small().color(color(l.level)));
                }
        });
        if self.log_open {
            for l in lines.iter().rev() {
                ui.label(RichText::new(format!("{} {}", l.at.format("%H:%M:%S"), l.text)).small().color(color(l.level)));
            }
        }
    }

    // ------------------------------------------------------------------ matches

    fn matches_page(&mut self, ui: &mut egui::Ui) {
        let cfg = self.pipe.shared.cfg();
        if cfg.api_key.is_empty() || cfg.nick.is_empty() {
            theme::card(ui, |ui| {
                ui.label(RichText::new("FACEIT не подключён").strong().color(WARN));
                ui.label("Укажи ник и API-ключ FACEIT в настройках — тогда новые матчи будут находиться сами. Без ключа можно перетащить файл демки в окно.");
                if ui.button("Открыть настройки").clicked() {
                    self.page = Page::Settings;
                }
            });
            ui.add_space(6.0);
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.link_text).hint_text("ссылка на комнату FACEIT или ID матча").desired_width(330.0));
            if ui.add_enabled(!self.link_text.trim().is_empty(), egui::Button::new("Добавить матч")).clicked() {
                let n = self.pipe.add_links(&self.link_text);
                self.notify(if n > 0 { format!("добавлено матчей: {n}") } else { "в тексте нет ID матча".into() });
                self.link_text.clear();
            }
            ui.add_space(16.0);
            ui.add(egui::TextEdit::singleline(&mut self.path_text).hint_text("путь к файлу .dem / .dem.zst").desired_width(330.0));
            if ui.add_enabled(!self.path_text.trim().is_empty(), egui::Button::new("Разобрать файл")).clicked() {
                let p = PathBuf::from(self.path_text.trim().trim_matches('"'));
                if p.exists() {
                    self.pipe.send(Job::Import(p));
                    self.path_text.clear();
                } else {
                    self.notify("файл не найден");
                }
            }
        });
        let hint = if cfg.downloads_usable() {
            "Демки скачиваются автоматически через Downloads API."
        } else {
            "Демку матча забирает браузер: «Комната» → «Смотреть демо» на FACEIT. Файл в папке загрузок подхватится сам. Можно и перетащить файл в окно."
        };
        ui.label(RichText::new(hint).small().color(MUTED));
        ui.add_space(4.0);

        let entries: Vec<Entry> = self.pipe.shared.lib.read().unwrap().entries.clone();
        if entries.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Матчей пока нет").size(20.0).color(MUTED));
                ui.label(RichText::new("Нажми «Проверить FACEIT» или перетащи сюда файл демки.").color(MUTED));
            });
            return;
        }
        let mut actions: Vec<RowAction> = vec![];
        let downloads = cfg.downloads_usable();
        TableBuilder::new(ui)
            .striped(true)
            .resizable(false)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::exact(100.0))
            .column(Column::exact(80.0))
            .column(Column::exact(55.0))
            .column(Column::exact(130.0))
            .column(Column::exact(80.0))
            .column(Column::exact(50.0))
            .column(Column::exact(55.0))
            .column(Column::remainder().at_least(240.0))
            .column(Column::exact(250.0))
            .header(22.0, |mut h| {
                for t in ["дата", "карта", "счёт", "игрок", "K / D / A", "ADR", "рейт.", "статус", ""] {
                    h.col(|ui| {
                        ui.label(RichText::new(t).small().color(MUTED));
                    });
                }
            })
            .body(|body| {
                body.rows(30.0, entries.len(), |mut row| {
                    let e = &entries[row.index()];
                    let focus = e.focus.clone().unwrap_or_else(|| cfg.nick.clone());
                    let line = e.summary.as_ref().and_then(|s| s.line(&focus));
                    let score = e.summary.as_ref().and_then(|s| s.score_for(&focus)).or_else(|| e.faceit.as_ref().and_then(|f| f.score_for(&focus)).map(|x| (x.0, x.1)));
                    row.col(|ui| {
                        ui.label(fmt_time(e.time()));
                    });
                    row.col(|ui| {
                        ui.label(RichText::new(e.map().map(theme::pretty_map).unwrap_or_else(|| "—".into())).strong());
                    });
                    row.col(|ui| {
                        if let Some((a, b)) = score {
                            ui.label(RichText::new(format!("{a}:{b}")).strong().color(if a > b { GOOD } else if a < b { BAD } else { MUTED }));
                        }
                    });
                    row.col(|ui| {
                        ui.label(RichText::new(&focus).color(if line.is_some() { Color32::from_gray(220) } else { MUTED }));
                    });
                    row.col(|ui| {
                        if let Some(l) = line {
                            ui.label(format!("{} / {} / {}", l.kills, l.deaths, l.assists));
                        }
                    });
                    row.col(|ui| {
                        if let Some(l) = line {
                            ui.label(format!("{:.0}", l.adr));
                        }
                    });
                    row.col(|ui| {
                        if let Some(l) = line {
                            ui.label(RichText::new(format!("{:.2}", l.rating)).strong().color(if l.rating >= 1.1 { GOOD } else if l.rating < 0.9 { BAD } else { Color32::from_gray(220) }));
                        }
                    });
                    row.col(|ui| status_cell(ui, e, downloads));
                    // from the right, and with the place kept for a missing button, so that the same
                    // button is in the same column in every row
                    row.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add_visible(!e.stage.busy(), egui::Button::new("✖").small()).on_hover_text("убрать из списка (файлы на диске остаются)").clicked() {
                                actions.push(RowAction::Remove(e.key.clone()));
                            }
                            if ui.add_visible(e.is_faceit(), egui::Button::new("Комната")).on_hover_text("открыть матч на FACEIT в браузере").clicked() {
                                actions.push(RowAction::Room(e.key.clone()));
                            }
                            match e.stage {
                                Stage::Done => {
                                    if ui.small_button("⟳").on_hover_text("пересчитать анализ без повторного разбора").clicked() {
                                        actions.push(RowAction::Reanalyze(e.key.clone()));
                                    }
                                    if ui.button(RichText::new("Открыть").strong()).clicked() {
                                        actions.push(RowAction::Open(e.key.clone(), e.focus.clone()));
                                    }
                                }
                                Stage::Ready | Stage::Failed
                                    if e.demo_path.is_some() && ui.button("Разобрать").clicked() => {
                                        actions.push(RowAction::Process(e.key.clone()));
                                    }
                                _ => {}
                            }
                        });
                    });
                });
            });
        let ctx = ui.ctx().clone();
        for a in actions {
            match a {
                RowAction::Open(k, f) => self.open_match(&ctx, &k, f),
                RowAction::Room(k) => pipeline::open_url(&cfg.room_url(&k)),
                RowAction::Process(k) => self.pipe.send(Job::Process(k)),
                RowAction::Reanalyze(k) => {
                    if self.current.as_ref().is_some_and(|c| c.key == k) {
                        self.current = None;
                        self.view = None;
                    }
                    self.pipe.send(Job::Reanalyze(k));
                }
                RowAction::Remove(k) => {
                    if self.current.as_ref().is_some_and(|c| c.key == k) {
                        self.current = None;
                        self.view = None;
                    }
                    self.pipe.remove(&k, false);
                }
            }
        }
    }

    // ------------------------------------------------------------------ settings

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        if !s.loaded {
            s.draft = self.pipe.shared.cfg();
            s.party = s.draft.party.join(", ");
            s.loaded = true;
        }
        // Pinned to the bottom right corner, so the buttons stay in view while the settings scroll.
        let frame = egui::Frame::new().inner_margin(egui::Margin { top: 10, ..Default::default() });
        egui::TopBottomPanel::bottom("settings_actions").frame(frame).show_inside(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // right to left: the last button comes first
                if ui.button("Отменить изменения").clicked() {
                    s.loaded = false;
                }
                if ui.button(RichText::new("Сохранить").strong()).clicked() {
                    s.draft.party = s.party.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                    self.pipe.save_config(s.draft.clone());
                    self.pipe.send(Job::Discover);
                    s.saved_at = Some(Instant::now());
                }
                if s.saved_at.is_some_and(|t| t.elapsed() < Duration::from_secs(4)) {
                    ui.colored_label(GOOD, "сохранено");
                }
            });
        });
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(820.0);
            ui.heading("Настройки");
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("FACEIT").strong());
                egui::Grid::new("set_faceit").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                    ui.label("Твой ник");
                    ui.add(egui::TextEdit::singleline(&mut s.draft.nick).desired_width(260.0));
                    ui.end_row();
                    ui.label("Друзья (через запятую)");
                    ui.add(egui::TextEdit::singleline(&mut s.party).desired_width(420.0).hint_text("если тебя нет в матче, в фокусе первый из них"));
                    ui.end_row();
                    ui.label("API-ключ (Data API)");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut s.draft.api_key).password(true).desired_width(330.0).hint_text("developers.faceit.com → API keys → Server side"));
                        if ui.button("Проверить").clicked() {
                            let key = s.draft.api_key.clone();
                            let nick = s.draft.nick.clone();
                            let out = s.check.clone();
                            *out.lock().unwrap() = None;
                            let ctx = ui.ctx().clone();
                            std::thread::spawn(move || {
                                let r = demolens_core::faceit::Client::new(&key).player_id(&nick).map(|(_, canon)| format!("ключ работает, игрок {canon} найден")).map_err(|e| e.to_string());
                                *out.lock().unwrap() = Some(r);
                                ctx.request_repaint();
                            });
                        }
                    });
                    ui.end_row();
                    if let Some(r) = s.check.lock().unwrap().clone() {
                        ui.label("");
                        match r {
                            Ok(t) => ui.colored_label(GOOD, t),
                            Err(e) => ui.colored_label(BAD, e),
                        };
                        ui.end_row();
                    }
                    ui.label("Токен Downloads API");
                    ui.add(egui::TextEdit::singleline(&mut s.draft.downloads_token).password(true).desired_width(330.0).hint_text("необязательно: тогда демки качаются сами"));
                    ui.end_row();
                    if s.draft.downloads_token_rejected.is_some() && s.draft.downloads_token_rejected.as_deref() == Some(s.draft.downloads_token.as_str()) && !s.draft.downloads_token.is_empty() {
                        ui.label("");
                        ui.colored_label(WARN, "FACEIT отклонил этот токен (нет доступа к Downloads API) — демки забираются через браузер");
                        ui.end_row();
                    }
                    ui.label("Проверять новые матчи");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut s.draft.poll_minutes).range(0..=240).suffix(" мин"));
                        ui.label(RichText::new("0 — только по кнопке").small().color(MUTED));
                    });
                    ui.end_row();
                    ui.label("Сколько последних матчей");
                    ui.add(egui::DragValue::new(&mut s.draft.history_limit).range(5..=100));
                    ui.end_row();
                    ui.label("Язык ссылок на сайт");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut s.draft.lang, "ru".to_string(), "ru");
                        ui.selectable_value(&mut s.draft.lang, "en".to_string(), "en");
                    });
                    ui.end_row();
                });
                ui.checkbox(&mut s.draft.auto_open_room, "Открывать комнату матча в браузере, как только нужна демка");
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Где искать скачанные демки").strong());
                let mut remove = None;
                for (i, d) in s.draft.watch_dirs.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(d.display().to_string());
                        if ui.small_button("✖").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(i) = remove {
                    s.draft.watch_dirs.remove(i);
                }
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut s.new_dir).hint_text("путь к папке").desired_width(420.0));
                    if ui.add_enabled(!s.new_dir.trim().is_empty(), egui::Button::new("Добавить")).clicked() {
                        s.draft.watch_dirs.push(PathBuf::from(s.new_dir.trim().trim_matches('"')));
                        s.new_dir.clear();
                    }
                });
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Разбор").strong());
                ui.checkbox(&mut s.draft.parse_inputs, "Читать нажатия клавиш и движения мыши (разбор дольше, но есть контр-стрейф и мышь)");
                ui.checkbox(&mut s.draft.delete_demo_after, "Удалять файл демки после разбора");
                ui.horizontal(|ui| {
                    ui.label("DPI мыши");
                    ui.add(egui::DragValue::new(&mut s.draft.mouse_dpi).range(0..=32000));
                    ui.label("чувствительность в игре");
                    ui.add(egui::DragValue::new(&mut s.draft.sensitivity).range(0.0..=20.0).speed(0.01));
                    ui.label(RichText::new("для см/360°; 0 — неизвестно").small().color(MUTED));
                });
            });
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.label(RichText::new("Данные").strong());
                ui.horizontal(|ui| {
                    ui.label(self.paths.root.display().to_string());
                    if ui.small_button("открыть папку").clicked() {
                        let _ = std::fs::create_dir_all(&self.paths.root);
                        let _ = std::process::Command::new("explorer").arg(&self.paths.root).spawn();
                    }
                });
                let st = self.radars.state.lock().unwrap().clone();
                ui.horizontal(|ui| {
                    ui.label(match &st {
                        Download::Done => "радары карт загружены".to_string(),
                        Download::Running => "радары загружаются…".to_string(),
                        Download::Idle => "радары ещё не загружены".to_string(),
                        Download::Failed(e) => format!("радары не загрузились: {e}"),
                    });
                    if !matches!(st, Download::Running) && ui.small_button("загрузить заново").clicked() {
                        self.radars.start_download(ui.ctx());
                    }
                });
                ui.label(RichText::new("Картинки радаров — из открытого набора awpy-data (GitHub), ~3 МБ, один раз.").small().color(MUTED));
            });
        });
    }

    // ------------------------------------------------------------------ screenshots (--shots <dir>)

    fn drive_shots(&mut self, ctx: &egui::Context) {
        let Some(mut sh) = self.shots.take() else { return };
        ctx.request_repaint();
        let shot = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if sh.pending {
            if let Some(img) = shot {
                let name = format!("{:02}_{}.png", sh.i + 1, sh.steps[sh.i].name());
                let _ = std::fs::create_dir_all(&sh.dir);
                let [w, h] = img.size;
                let _ = image::save_buffer(sh.dir.join(&name), img.as_raw(), w as u32, h as u32, image::ExtendedColorType::Rgba8);
                sh.pending = false;
                sh.i += 1;
                sh.frames = 0;
                sh.started = Instant::now();
            }
            self.shots = Some(sh);
            return;
        }
        if sh.i >= sh.steps.len() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            self.shots = Some(sh);
            return;
        }
        let step = sh.steps[sh.i];
        if matches!(step, Step::Open) && self.current.is_none() && self.loading.is_none() {
            // (re)try until a parsed match exists
            let nick = self.pipe.shared.cfg().nick;
            let lib = self.pipe.shared.lib.read().unwrap().entries.clone();
            let pick = lib.iter().filter(|e| e.stage == Stage::Done).max_by_key(|e| e.focus.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(&nick)));
            if let Some(e) = pick {
                self.open_match(ctx, &e.key.clone(), e.focus.clone());
            }
        }
        if sh.frames == 0 {
            match step {
                Step::Matches => self.page = Page::Matches,
                Step::Open => {}
                Step::Tab(t) => {
                    self.page = Page::Match;
                    if let (Some(v), Some(l)) = (self.view.as_mut(), self.current.as_ref()) {
                        v.tab = t;
                        if t == Tab::Replay
                            && let Some(r) = l.m.rounds.get(2) {
                                v.replay.jump(l, r.num, r.freeze_end + 28 * 64);
                                v.replay.tick = (r.freeze_end + 28 * 64) as f64;
                                v.replay.playing = false;
                            }
                    }
                }
                Step::Trends => self.page = Page::Trends,
                Step::Settings => self.page = Page::Settings,
            }
        }
        sh.frames += 1;
        let (empty, busy) = {
            let lib = self.pipe.shared.lib.read().unwrap();
            (lib.entries.is_empty(), lib.entries.iter().any(|e| matches!(e.stage, Stage::New | Stage::Ready | Stage::Processing)))
        };
        let radars_busy = matches!(*self.radars.state.lock().unwrap(), Download::Running);
        let ready = match step {
            Step::Matches => !empty && !busy && sh.started.elapsed() > Duration::from_secs(5),
            Step::Open => self.current.is_some() && self.loading.is_none(),
            Step::Tab(Tab::Map) | Step::Tab(Tab::Replay) | Step::Tab(Tab::Utility) => !radars_busy,
            Step::Tab(_) => true,
            Step::Trends => !self.trends.loading(),
            Step::Settings => true,
        };
        let timeout = sh.started.elapsed() > Duration::from_secs(300);
        if sh.frames > 25 && (ready || timeout) {
            if matches!(step, Step::Open) {
                // nothing to capture for the loading step itself
                sh.i += 1;
                sh.frames = 0;
                sh.started = Instant::now();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
                sh.pending = true;
            }
        }
        self.shots = Some(sh);
    }
}

fn status_cell(ui: &mut egui::Ui, e: &Entry, downloads: bool) {
    match e.stage {
        Stage::Processing | Stage::Downloading => {
            let (f, label) = e.progress.clone().unwrap_or((0.0, e.stage.label_ru().into()));
            let text = if e.stage == Stage::Downloading { format!("качается {label}") } else { format!("{label} {:.0}%", f * 100.0) };
            ui.add(egui::ProgressBar::new(f).desired_width(220.0).text(text));
        }
        Stage::Failed => {
            ui.colored_label(BAD, "ошибка разбора").on_hover_text(e.error.clone().unwrap_or_default());
        }
        Stage::NeedDemo => {
            let days = e.demo_expires_in_days();
            let left = days.map(|d| format!(" · на FACEIT ещё {} дн.", d.max(0))).unwrap_or_default();
            let col = if days.is_some_and(|d| d <= 5) { BAD } else { WARN };
            let what = if downloads { "ждёт загрузки" } else { "ждёт демку" };
            ui.colored_label(col, format!("{what}{left}")).on_hover_text("открой комнату и нажми «Смотреть демо» — файл подхватится из папки загрузок");
        }
        Stage::NoDemo => {
            ui.colored_label(MUTED, "демки нет на FACEIT");
        }
        Stage::New => {
            ui.spinner();
            ui.colored_label(MUTED, "узнаю детали матча");
        }
        Stage::Ready => {
            ui.colored_label(Color32::from_gray(200), "в очереди на разбор");
        }
        Stage::Done => {
            let s = e.summary.as_ref();
            let extra = s.map(|s| if s.has_inputs { "" } else { " · без клавиш/мыши" }).unwrap_or("");
            ui.colored_label(GOOD, format!("готово{extra}"));
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Step {
    Matches,
    Open,
    Tab(Tab),
    Trends,
    Settings,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Step::Matches => "matches",
            Step::Open => "open",
            Step::Tab(Tab::Overview) => "overview",
            Step::Tab(Tab::Map) => "map",
            Step::Tab(Tab::Replay) => "replay",
            Step::Tab(Tab::Duels) => "duels",
            Step::Tab(Tab::Movement) => "movement",
            Step::Tab(Tab::Aim) => "aim",
            Step::Tab(Tab::Utility) => "utility",
            Step::Trends => "trends",
            Step::Settings => "settings",
        }
    }
}

struct Shots {
    dir: PathBuf,
    steps: Vec<Step>,
    i: usize,
    frames: u32,
    pending: bool,
    started: Instant,
}

impl Shots {
    fn new(dir: PathBuf) -> Self {
        let mut steps = vec![Step::Matches, Step::Open];
        steps.extend(Tab::ALL.iter().map(|t| Step::Tab(*t)));
        steps.extend([Step::Trends, Step::Settings]);
        Shots { dir, steps, i: 0, frames: 0, pending: false, started: Instant::now() }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_drops(ctx);
        self.poll_loading();
        if self.shots.is_some() {
            self.drive_shots(ctx);
        }
        let busy = self.pipe.shared.lib.read().unwrap().entries.iter().any(|e| e.stage.busy() || e.stage == Stage::New);
        if busy {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        egui::TopBottomPanel::top("top").frame(egui::Frame::new().fill(Color32::from_rgb(20, 22, 25)).inner_margin(egui::Margin::symmetric(12, 8))).show(ctx, |ui| self.top_bar(ui));
        egui::TopBottomPanel::bottom("log").frame(egui::Frame::new().fill(Color32::from_rgb(20, 22, 25)).inner_margin(egui::Margin::symmetric(12, 4))).show(ctx, |ui| self.log_bar(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::PANEL).inner_margin(12.0)).show(ctx, |ui| match self.page {
            Page::Matches => self.matches_page(ui),
            Page::Match => {
                if self.loading.is_some() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                        ui.label("загружаю матч…");
                    });
                } else if let Some(e) = &self.load_error {
                    ui.colored_label(BAD, format!("Матч не открылся: {e}"));
                } else if let (Some(l), Some(v)) = (&self.current, &mut self.view) {
                    let cfg = self.pipe.shared.cfg();
                    v.ui(ui, l, &mut self.radars, &self.paths, &cfg);
                } else {
                    ui.label(RichText::new("Выбери матч в списке.").color(MUTED));
                }
            }
            Page::Trends => {
                if let Some(k) = self.trends.ui(ui, &self.pipe, &self.paths) {
                    let focus = self.pipe.shared.lib.read().unwrap().get(&k).and_then(|e| e.focus.clone());
                    let ctx = ui.ctx().clone();
                    self.open_match(&ctx, &k, focus);
                }
            }
            Page::Settings => self.settings_page(ui),
        });
    }
}
