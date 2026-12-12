//! Overview: scoreboard, round strip, "what stands out", economy.

use super::{Loaded, Nav, marks_every, moment_button, value_marks};
use crate::theme::{self, CARD, GOOD, MUTED, BAD};
use demolens_core::analysis::economy::Buy;
use demolens_core::analysis::PlayerReport;
use demolens_core::demo::{Pid, Side, Team};
use demolens_core::report;
use eframe::egui::{self, Color32, RichText, Sense, Stroke, vec2};
use egui_plot::{Bar, BarChart, Line, Plot, PlotPoints};

pub fn ui(ui: &mut egui::Ui, l: &Loaded, focus: &mut Pid) -> Option<Nav> {
    let mut nav = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("overview").show(ui, |ui| {
        ui.columns(2, |cols| {
            for (i, t) in [Team::A, Team::B].into_iter().enumerate() {
                scoreboard(&mut cols[i], l, t, focus);
            }
        });
        ui.add_space(8.0);
        if let Some(n) = round_strip(ui, l, *focus) {
            nav = Some(n);
        }
        ui.add_space(8.0);
        let Some(r) = l.a.player(*focus) else { return };
        ui.columns(2, |cols| {
            if let Some(n) = insights(&mut cols[0], l, r) {
                nav = Some(n);
            }
            economy(&mut cols[1], l, r);
            cols[1].add_space(8.0);
            highlights(&mut cols[1], l, r);
        });
    });
    nav
}

fn scoreboard(ui: &mut egui::Ui, l: &Loaded, team: Team, focus: &mut Pid) {
    let m = &l.m;
    let sc = m.score();
    let idx = if team == Team::A { 0 } else { 1 };
    let won = sc[idx] > sc[1 - idx];
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(l.team_name(team)).size(17.0).strong());
            ui.label(RichText::new(sc[idx].to_string()).size(20.0).strong().color(if won { GOOD } else { BAD }));
            let first_side = m.rounds.first().and_then(|r| m.players.iter().position(|p| p.team == Some(team)).and_then(|p| r.sides.get(p).copied().flatten()));
            if let Some(s) = first_side {
                ui.label(RichText::new(format!("начали за {}", s.label())).small().color(theme::side_color(Some(s))));
            }
        });
        let mut rows: Vec<&PlayerReport> = l.a.players.iter().filter(|r| m.players[r.pid as usize].team == Some(team)).collect();
        rows.sort_by(|a, b| b.basic.rating.partial_cmp(&a.basic.rating).unwrap_or(std::cmp::Ordering::Equal));
        egui::Grid::new(format!("sb{idx}")).num_columns(10).spacing([14.0, 4.0]).striped(true).show(ui, |ui| {
            for h in ["игрок", "K", "D", "A", "±", "ADR", "HS%", "KAST", "опен.", "рейт."] {
                ui.label(RichText::new(h).small().color(MUTED));
            }
            ui.end_row();
            for r in rows {
                let b = &r.basic;
                let sel = *focus == r.pid;
                let name = RichText::new(&r.name);
                if ui.selectable_label(sel, if sel { name.strong() } else { name }).on_hover_text("показать этого игрока").clicked() {
                    *focus = r.pid;
                }
                ui.label(b.kills.to_string());
                ui.label(b.deaths.to_string());
                ui.label(b.assists.to_string());
                let diff = b.kills as i32 - b.deaths as i32;
                ui.colored_label(if diff > 0 { GOOD } else if diff < 0 { BAD } else { MUTED }, format!("{diff:+}"));
                ui.label(format!("{:.0}", b.adr));
                ui.label(format!("{:.0}", b.hs_pct));
                ui.label(format!("{:.0}%", b.kast));
                ui.label(format!("{}–{}", b.opening_kills, b.opening_deaths));
                let rc = if b.rating >= 1.15 { GOOD } else if b.rating < 0.85 { BAD } else { Color32::from_gray(230) };
                ui.label(RichText::new(format!("{:.2}", b.rating)).strong().color(rc));
                ui.end_row();
            }
        });
    });
}

fn round_strip(ui: &mut egui::Ui, l: &Loaded, focus: Pid) -> Option<Nav> {
    let m = &l.m;
    let mut nav = None;
    let eco = l.a.player(focus).map(|r| &r.economy.rounds);
    theme::card(ui, |ui| {
        ui.label(RichText::new("Раунды").strong());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for r in &m.rounds {
                if r.num == 13 || (r.num > 24 && (r.num - 25) % 3 == 0) {
                    ui.add_space(10.0);
                }
                let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 46.0), Sense::click());
                let p = ui.painter();
                let my_side = r.sides.get(focus as usize).copied().flatten();
                let won = r.winner.is_some() && r.winner == my_side;
                let top = egui::Rect::from_min_size(rect.min, vec2(rect.width(), 20.0));
                p.rect_filled(rect, 3.0, CARD.gamma_multiply(1.4));
                p.rect_filled(top, 3.0, theme::side_color(r.winner).gamma_multiply(0.85));
                p.text(top.center(), egui::Align2::CENTER_CENTER, r.num.to_string(), egui::FontId::proportional(12.0), Color32::BLACK);
                if my_side.is_some() {
                    p.rect_stroke(rect, 3.0, Stroke::new(if won { 2.0 } else { 1.0_f32 }, if won { GOOD } else { Color32::from_gray(60) }), egui::StrokeKind::Inside);
                }
                let kills = m.events.kills.iter().filter(|k| k.round == r.num && k.attacker == Some(focus) && k.victim != focus).count();
                let death = m.kills_of(r).find(|k| k.victim == focus);
                for i in 0..kills.min(5) {
                    p.circle_filled(rect.left_top() + vec2(5.0 + i as f32 * 5.0, 27.0), 2.0, GOOD);
                }
                if death.is_some() {
                    crate::radar::cross(p, rect.left_top() + vec2(24.0, 27.0), 2.5, Stroke::new(1.5_f32, BAD));
                }
                let buy = eco.and_then(|e| e.iter().find(|x| x.round == r.num));
                if let Some(b) = buy {
                    let letter = match b.buy {
                        Buy::Pistol => "П",
                        Buy::Eco => "Э",
                        Buy::Force => "Ф",
                        Buy::Full => "$",
                    };
                    p.text(rect.center_bottom() - vec2(0.0, 8.0), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(11.0), MUTED);
                }
                let resp = resp.on_hover_ui(|ui| {
                    let ws = r.winner.map(|s| s.label()).unwrap_or("?");
                    ui.label(RichText::new(format!("Раунд {} — победа {ws}", r.num)).strong());
                    ui.label(format!("причина: {}", r.reason_ru()));
                    ui.label(format!("счёт после раунда {}:{}", r.score_after[0], r.score_after[1]));
                    if let Some(s) = my_side {
                        ui.label(format!("{} играл за {}", l.name(focus), s.label()));
                    }
                    ui.label(format!("убийств: {kills}"));
                    if let Some(d) = death {
                        ui.label(format!("умер на {} от {}", theme::mmss(r.secs(d.tick)), d.attacker.map(|a| l.name(a)).unwrap_or("мира")));
                    }
                    if let Some(b) = buy {
                        ui.label(format!("закуп: {} (${}), команда: {}", b.buy.label_ru(), b.equip, b.team_buy.label_ru()));
                    }
                    ui.label(RichText::new("клик — открыть в повторе").small().color(MUTED));
                });
                if resp.clicked() {
                    nav = Some(Nav::Replay { round: r.num, tick: r.freeze_end });
                }
            }
        });
        ui.label(RichText::new("цвет — кто выиграл раунд (T оранжевый, CT синий); рамка — твоя команда выиграла; точки — убийства, крест — смерть; П/Э/Ф/$ — закуп").small().color(MUTED));
    });
    nav
}

fn insights(ui: &mut egui::Ui, l: &Loaded, r: &PlayerReport) -> Option<Nav> {
    let mut nav = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Что бросается в глаза — {}", r.name)).size(16.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("📋 Сводка для чата").on_hover_text("скопировать текстовый отчёт по игроку в буфер обмена").clicked() {
                let text = format!("{}\n{}", report::scoreboard(&l.m, &l.a), report::player(&l.m, &l.a, r.pid));
                ui.ctx().copy_text(text);
            }
        });
    });
    if r.insights.is_empty() {
        let text = "Явных проблем и сильных сторон в этом матче не нашлось. Отличия по отдельным метрикам — на вкладках «Мувмент», «Аим» и «Гранаты».";
        theme::left_aligned(ui, |ui| ui.label(RichText::new(text).color(MUTED)));
    }
    for i in &r.insights {
        let col = theme::severity_color(i.severity);
        egui::Frame::new().fill(CARD).corner_radius(6.0).inner_margin(egui::Margin { left: 12, right: 10, top: 8, bottom: 8 }).stroke(Stroke::new(1.0_f32, col.gamma_multiply(0.5))).show(ui, |ui| theme::left_aligned(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(theme::severity_mark(i.severity)).color(col).size(16.0));
                ui.label(RichText::new(i.area.label_ru()).small().color(MUTED));
                ui.label(RichText::new(&i.title).strong().color(col));
            });
            ui.label(&i.detail);
            if !i.moments.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for mo in i.moments.iter().take(8) {
                        if let Some(n) = moment_button(ui, l, mo.round, mo.tick, &mo.label) {
                            nav = Some(n);
                        }
                    }
                });
            }
        }));
        ui.add_space(4.0);
    }
    nav
}

fn economy(ui: &mut egui::Ui, _l: &Loaded, r: &PlayerReport) {
    theme::card(ui, |ui| {
        ui.label(RichText::new("Экономика: стоимость снаряжения в начале раунда").strong());
        let e = &r.economy;
        let bars: Vec<Bar> = e
            .rounds
            .iter()
            .map(|x| {
                let c = match x.buy {
                    Buy::Pistol => Color32::from_gray(170),
                    Buy::Eco => Color32::from_rgb(120, 120, 140),
                    Buy::Force => theme::WARN,
                    Buy::Full => theme::side_color(Some(x.side)),
                };
                Bar::new(x.round as f64, x.equip as f64).width(0.7).fill(c).name(format!("р{} {}", x.round, x.buy.label_ru()))
            })
            .collect();
        let team: Vec<[f64; 2]> = e.rounds.iter().map(|x| [x.round as f64, x.team_equip as f64]).collect();
        let plot = Plot::new("eco")
            .height(150.0)
            .allow_drag(false)
            .allow_zoom(false)
            .allow_scroll(false)
            .allow_boxed_zoom(false)
            .include_y(0.0)
            .y_grid_spacer(value_marks)
            .y_axis_formatter(|m, _| format!("${:.0}", m.value))
            .x_grid_spacer(marks_every(5.0))
            .x_axis_formatter(|m, _| if m.value < 1.0 { String::new() } else { format!("р{:.0}", m.value) });
        plot.show(ui, |p| {
            p.bar_chart(BarChart::new(bars).name("ты"));
            p.line(Line::new(PlotPoints::from(team)).color(Color32::from_gray(200)).width(1.5_f32).name("среднее команды"));
        });
        let won_full = e.rounds.iter().filter(|x| x.buy == Buy::Full).count();
        ui.label(
            RichText::new(format!(
                "столбцы — твоя экипировка (серые — пистолетка и эко, жёлтые — форс, цвет стороны — фулл-бай), линия — среднее команды\nфулл-баев {won_full}, расхождений с командой {}{}",
                e.desync,
                e.avg_money_left_full.map(|v| format!(", в среднем остаётся ${v:.0} после фулл-бая")).unwrap_or_default()
            ))
            .small()
            .color(MUTED),
        );
    });
}

fn highlights(ui: &mut egui::Ui, _l: &Loaded, r: &PlayerReport) {
    let b = &r.basic;
    theme::card(ui, |ui| {
        ui.label(RichText::new("Коротко").strong());
        egui::Grid::new("hl").num_columns(2).spacing([16.0, 3.0]).show(ui, |ui| {
            let row = |ui: &mut egui::Ui, k: &str, v: String| {
                ui.label(RichText::new(k).color(MUTED));
                ui.label(v);
                ui.end_row();
            };
            for (i, s) in [Side::T, Side::CT].into_iter().enumerate() {
                let x = &b.sides[i];
                row(ui, &format!("за {}", s.label()), format!("{} раундов, {}–{}, урон {}", x.rounds, x.kills, x.deaths, x.damage));
            }
            row(ui, "мультикиллы", format!("2к {} · 3к {} · 4к {} · эйс {}", b.multi[2], b.multi[3], b.multi[4], b.multi[5]));
            let cw = b.clutches.iter().filter(|c| c.won).count();
            row(ui, "клатчи", format!("{cw} из {}", b.clutches.len()));
            row(ui, "размены", format!("разменял {} · разменяли тебя {}", b.trade_kills, b.traded_deaths));
            row(ui, "флеш-ассисты", b.flash_assists.to_string());
            let top: Vec<String> = b.weapons.iter().take(4).map(|w| format!("{} {}", demolens_core::analysis::weapons::display(&w.weapon), w.kills)).collect();
            row(ui, "оружие (убийства)", top.join(", "));
        });
    });
}
