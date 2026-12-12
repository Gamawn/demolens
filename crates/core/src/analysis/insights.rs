//! "What stands out": rules over the metrics, each compared with absolute thresholds and with the
//! other players of the same match. Every finding links to concrete moments to watch in the replay.

use super::PlayerReport;
use super::duels::{Duel, Outcome};
use super::geom::{median, pct};
use super::movement::StopQuality;
use super::{Ctx, weapons};
use crate::demo::model::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    Bad,
    Warn,
    Info,
    Good,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Area {
    Aim,
    Movement,
    Positioning,
    Utility,
    Economy,
    Duels,
}

impl Area {
    pub fn label_ru(self) -> &'static str {
        match self {
            Area::Aim => "аим",
            Area::Movement => "мувмент",
            Area::Positioning => "позиция",
            Area::Utility => "гранаты",
            Area::Economy => "экономика",
            Area::Duels => "дуэли",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Moment {
    pub round: u16,
    pub tick: i32,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Insight {
    pub severity: Severity,
    pub area: Area,
    pub title: String,
    pub detail: String,
    pub moments: Vec<Moment>,
}

/// Median of a metric over the other players of the match.
fn others(all: &[PlayerReport], me: Pid, f: impl Fn(&PlayerReport) -> Option<f32>) -> Option<f32> {
    let mut v: Vec<f32> = all.iter().filter(|r| r.pid != me).filter_map(&f).collect();
    median(&mut v)
}

fn moment(c: &Ctx, tick: i32, label: impl Into<String>) -> Option<Moment> {
    let r = c.m.round_of_tick(tick)?;
    Some(Moment { round: r.num, tick, label: label.into() })
}

pub fn compute(c: &Ctx, me: &PlayerReport, all: &[PlayerReport], duels: &[Duel]) -> Vec<Insight> {
    let p = me.pid;
    let mut out: Vec<Insight> = vec![];
    let mut add = |severity, area, title: String, detail: String, moments: Vec<Moment>| {
        out.push(Insight { severity, area, title, detail, moments });
    };
    let mv = &me.movement;
    let aim = &me.aim;
    let pos = &me.positioning;
    let ut = &me.utility;
    let b = &me.basic;
    let my_duels: Vec<&Duel> = duels.iter().filter(|d| d.player == p).collect();

    // ---------------- movement
    if mv.first_shots >= 10 {
        let moving = pct(mv.first_shots_moving as usize, mv.first_shots as usize);
        let oth = others(all, p, |r| (r.movement.first_shots >= 10).then(|| pct(r.movement.first_shots_moving as usize, r.movement.first_shots as usize)));
        let cmp = oth.map(|o| format!(" (у остальных в матче — {o:.0}%)")).unwrap_or_default();
        let ms: Vec<Moment> = {
            let mut v: Vec<_> = me.shots.iter().filter(|s| s.spray_idx == 1 && !s.accurate && !s.airborne && weapons::needs_stop(&s.weapon)).collect();
            v.sort_by(|a, b| b.speed.total_cmp(&a.speed));
            v.into_iter().take(8).filter_map(|s| moment(c, s.tick, format!("{} на скорости {:.0}", s.weapon, s.speed))).collect()
        };
        // stand out against the match too, not only against an absolute bar
        let worse = |k: f32| oth.is_none_or(|o| moving >= o * k);
        if moving >= 25.0 && worse(1.3) {
            add(
                Severity::Bad,
                Area::Movement,
                format!("Стреляешь в движении: {moving:.0}% первых пуль"),
                format!("Первая пуля из винтовки, ПП или Deagle летит с неточной скорости (выше 34% от максимальной для оружия){cmp}. Остановись перед выстрелом — контр-стрейф."),
                ms,
            );
        } else if moving >= 15.0 && worse(1.15) {
            add(Severity::Warn, Area::Movement, format!("{moving:.0}% первых пуль — в движении"), format!("Заметная доля неточных первых выстрелов{cmp}."), ms);
        } else if mv.first_shots >= 15 && (moving <= 8.0 || oth.is_some_and(|o| moving <= o * 0.6)) {
            add(Severity::Good, Area::Movement, format!("Стреляешь с места: только {moving:.0}% первых пуль в движении"), format!("Хорошая дисциплина остановки{cmp}."), vec![]);
        }
    }
    if mv.stops >= 8 {
        let slow = pct(mv.stops_slow as usize, mv.stops as usize);
        if slow >= 40.0 {
            let key = mv.counter_key_pct.map(|k| format!(" Противоположную клавишу при остановке нажимаешь в {k:.0}% случаев.")).unwrap_or_default();
            let ms: Vec<Moment> = me
                .shots
                .iter()
                .filter(|s| s.stop.as_ref().is_some_and(|st| st.quality() == StopQuality::Slow))
                .take(8)
                .filter_map(|s| moment(c, s.tick, format!("остановка {:.0} мс", s.stop.as_ref().and_then(|x| x.decel_ms).unwrap_or(0.0))))
                .collect();
            add(
                Severity::Warn,
                Area::Movement,
                format!("Медленная остановка: медиана {:.0} мс", mv.decel_ms_median.unwrap_or(0.0)),
                format!("В {slow:.0}% остановок перед выстрелом скорость гасится дольше 110 мс — похоже на отпускание клавиши вместо контр-стрейфа (чистый контр-стрейф ≈ 60–100 мс).{key}"),
                ms,
            );
        } else if pct(mv.stops_good as usize, mv.stops as usize) >= 60.0 {
            add(
                Severity::Good,
                Area::Movement,
                format!("Чистый контр-стрейф в {:.0}% остановок", pct(mv.stops_good as usize, mv.stops as usize)),
                format!("Медиана остановки {:.0} мс.", mv.decel_ms_median.unwrap_or(0.0)),
                vec![],
            );
        }
    }
    if mv.air_shots >= 5 {
        let ms: Vec<Moment> = me.shots.iter().filter(|s| s.airborne).take(8).filter_map(|s| moment(c, s.tick, format!("{} в прыжке", s.weapon))).collect();
        add(Severity::Warn, Area::Movement, format!("{} выстрелов в прыжке", mv.air_shots), "В воздухе точность почти нулевая (кроме SSG-08 в верхней точке).".into(), ms);
    }
    // damage exchanged and both walked away is not a lost peek: only duels with a death count
    let lost: Vec<&&Duel> = my_duels.iter().filter(|d| d.role == super::duels::Role::Peeker && d.outcome == Outcome::Lost).collect();
    let peeks_lost = lost.len();
    let peeks_decided = mv.peeks_won as usize + peeks_lost;
    if peeks_decided >= 6 && pct(mv.peeks_won as usize, peeks_decided) < 40.0 {
        add(
            Severity::Warn,
            Area::Duels,
            format!("Пики проигрываешь: {peeks_lost} из {peeks_decided}"),
            format!(
                "Когда выходишь на стоящего противника, выигрываешь только {:.0}% (без ничьих). Медианная скорость выхода {:.0} ед/с. Из проигранных без флешки команды за 3 с до выхода — {}, без живого тиммейта ближе 900 единиц — {}.",
                pct(mv.peeks_won as usize, peeks_decided),
                mv.peek_speed_median.unwrap_or(0.0),
                lost.iter().filter(|d| d.team_flash.is_none()).count(),
                lost.iter().filter(|d| !d.mate_near()).count()
            ),
            lost.iter().take(8).filter_map(|d| moment(c, d.contact_tick, "проигранный пик")).collect(),
        );
    }

    // ---------------- aim
    if let Some(x) = aim.xhair_median.filter(|_| aim.duels_with_contact >= 8) {
        let oth = others(all, p, |r| r.aim.xhair_median.filter(|_| r.aim.duels_with_contact >= 8));
        let worst: Vec<Moment> = {
            let mut v: Vec<&&Duel> = my_duels.iter().filter(|d| d.xhair.is_some()).collect();
            v.sort_by(|a, b| b.xhair.partial_cmp(&a.xhair).unwrap());
            v.iter().take(8).filter_map(|d| moment(c, d.contact_tick, format!("прицел в {:.0}° от головы", d.xhair.unwrap_or(0.0)))).collect()
        };
        match oth {
            Some(o) if x >= o * 1.4 && x >= 8.0 => add(
                Severity::Bad,
                Area::Aim,
                format!("Прицел далеко от места появления врага: {x:.1}°"),
                format!("Медианный угол между прицелом и головой противника в момент, когда он появился: {x:.1}° против {o:.1}° у остальных. Держи прицел на уровне головы там, откуда выйдут."),
                worst,
            ),
            Some(o) if x <= o * 0.75 && x <= 7.0 => add(
                Severity::Good,
                Area::Aim,
                format!("Хороший crosshair placement: {x:.1}°"),
                format!("Лучше, чем у остальных в матче ({o:.1}°)."),
                vec![],
            ),
            _ => {}
        }
        if let Some(pm) = aim.xhair_pitch_median {
            if pm > 3.0 {
                add(
                    Severity::Warn,
                    Area::Aim,
                    format!("Прицел ниже головы: в среднем на {pm:.1}°"),
                    "В момент появления врага прицел чаще смотрит в тело или пол. Поднимай прицел на уровень головы.".into(),
                    {
                        let mut v: Vec<(f32, i32)> = my_duels.iter().filter_map(|d| Some((d.xhair_pitch?, d.contact_tick))).collect();
                        v.sort_by(|a, b| b.0.total_cmp(&a.0));
                        v.into_iter().take(8).filter_map(|(x, t)| moment(c, t, format!("прицел ниже головы на {x:.0}°"))).collect()
                    },
                );
            } else if pm < -3.0 {
                add(Severity::Info, Area::Aim, format!("Прицел выше головы на {:.1}°", -pm), "Прицел чаще оказывается над головой противника.".into(), vec![]);
            }
        }
    }
    if let Some(rt) = aim.reaction_median_ms
        && let Some(o) = others(all, p, |r| r.aim.reaction_median_ms) {
            if rt >= o + 60.0 {
                let aimed = matches!((aim.xhair_median, others(all, p, |r| r.aim.xhair_median)), (Some(x), Some(ox)) if x <= ox);
                let why = if aimed {
                    "Прицел в момент появления врага стоит не хуже, чем у других, так что дело не в нём."
                } else {
                    "Часто это следствие плохого прицела: приходится долго доводить."
                };
                add(
                    Severity::Warn,
                    Area::Aim,
                    format!("Медленная реакция: {rt:.0} мс до первого выстрела"),
                    format!("У остальных в матче — {o:.0} мс. {why}"),
                    {
                        // the same window as in `aim`: slower than that is not a reaction
                        let mut v: Vec<(f32, i32)> =
                            my_duels.iter().filter(|d| d.contact_from_spotting).filter_map(|d| Some((d.reaction_ms.filter(|r| (80.0..=1500.0).contains(r))?, d.contact_tick))).collect();
                        v.sort_by(|a, b| b.0.total_cmp(&a.0));
                        v.into_iter().take(8).filter_map(|(x, t)| moment(c, t, format!("реакция {x:.0} мс"))).collect()
                    },
                );
            } else if rt <= o - 40.0 {
                add(Severity::Good, Area::Aim, format!("Быстрая реакция: {rt:.0} мс"), format!("У остальных — {o:.0} мс."), vec![]);
            }
        }
    if let (Some(sf), Some(w)) = (aim.saw_first_pct, aim.won_when_saw_first_pct) {
        let n_first = my_duels.iter().filter(|d| d.saw_first == Some(true) && d.outcome != Outcome::Draw).count();
        if n_first >= 6 && w < 50.0 {
            add(
                Severity::Bad,
                Area::Duels,
                format!("Видишь первым, но проигрываешь: {w:.0}% побед"),
                format!("В {sf:.0}% дуэлей ты замечаешь врага раньше, но превращаешь это в победу только в {w:.0}% случаев."),
                my_duels.iter().filter(|d| d.saw_first == Some(true) && d.outcome == Outcome::Lost).take(8).filter_map(|d| moment(c, d.contact_tick, "увидел первым — проиграл")).collect(),
            );
        }
    }
    let spray = |r: &PlayerReport| {
        let s = r.aim.by_bullet[2].shots + r.aim.by_bullet[3].shots;
        (s >= 30).then(|| pct((r.aim.by_bullet[2].hits + r.aim.by_bullet[3].hits) as usize, s as usize))
    };
    if let (Some(mine), Some(o)) = (spray(me), others(all, p, spray))
        && mine < o * 0.7 {
            add(
                Severity::Warn,
                Area::Aim,
                format!("Спрей разваливается: {mine:.0}% попаданий с 5-й пули"),
                format!("У остальных — {o:.0}%. Тренируй контроль отдачи или стреляй короче (тапы/бёрсты)."),
                vec![],
            );
        }
    if let (Some(e), Some(o)) = (aim.spray_err_median.filter(|_| aim.spray_samples >= 20), others(all, p, |r| r.aim.spray_err_median.filter(|_| r.aim.spray_samples >= 20)))
        && e > o * 1.4 {
            add(Severity::Warn, Area::Aim, format!("Отдачу компенсируешь хуже других: {e:.1}°"), format!("Ошибка с учётом отдачи во время спрея {e:.1}° против {o:.1}°."), vec![]);
        }
    if aim.deaths_flashed >= 3 {
        add(Severity::Info, Area::Utility, format!("{} смертей ослеплённым", aim.deaths_flashed), "Отворачивайся от флешек или уходи с линии после ослепления.".into(),
            pos.deaths.iter().filter(|d| super::duels::blinded_at(c, p, d.tick) > 0.3).take(8).filter_map(|d| moment(c, d.tick, format!("убит ослеплённым, {}", d.place))).collect());
    }

    // ---------------- positioning
    let deaths = me.movement.deaths as usize;
    if deaths >= 8 {
        let alone = pct(pos.deaths_alone_untraded as usize, deaths);
        if alone >= 40.0 {
            add(
                Severity::Bad,
                Area::Positioning,
                format!("Умираешь один: {alone:.0}% смертей без размена"),
                format!("Ближайший живой тиммейт дальше 900 единиц и никто не разменял. Медианное расстояние до тиммейта при смерти — {:.0}.", pos.teammate_dist_median.unwrap_or(0.0)),
                pos.deaths.iter().filter(|d| !d.traded && d.teammate_dist.is_none_or(|x| x > 900.0)).take(8).filter_map(|d| moment(c, d.tick, format!("смерть на {}", d.place))).collect(),
            );
        }
        let behind = pct(pos.deaths_from_behind as usize, deaths);
        if behind >= 25.0 {
            add(
                Severity::Warn,
                Area::Positioning,
                format!("{behind:.0}% смертей — со спины или сбоку"),
                "В момент смерти смотрел больше чем на 75° в сторону от убийцы. Проверяй фланги и не стой спиной к открытым проходам.".into(),
                pos.deaths.iter().filter(|d| d.from_behind).take(8).filter_map(|d| moment(c, d.tick, format!("убит со спины, {}", d.place))).collect(),
            );
        }
        let first = pct(b.first_death_rounds as usize, b.rounds as usize);
        if first >= 30.0 {
            add(
                Severity::Info,
                Area::Positioning,
                format!("Первым в команде умираешь в {first:.0}% раундов"),
                format!("Опенинги: {} убийств / {} смертей.", b.opening_kills, b.opening_deaths),
                pos.deaths.iter().filter(|d| d.first_of_team).take(8).filter_map(|d| moment(c, d.tick, format!("умер первым, {}", d.place))).collect(),
            );
        }
    }
    if let Some(pr) = pos.ct_predictability
        && pr >= 75.0
            && let Some(s) = pos.ct_setups.first() {
                add(
                    Severity::Warn,
                    Area::Positioning,
                    format!("Предсказуем за CT: {} в {pr:.0}% раундов", s.place),
                    "На 20-й секунде CT-раунда ты почти всегда на одной позиции — соперник это читает.".into(),
                    vec![],
                );
            }
    let od = b.opening_kills as i32 - b.opening_deaths as i32;
    if od <= -3 {
        add(Severity::Warn, Area::Duels, format!("Опенинги в минус: {}–{}", b.opening_kills, b.opening_deaths), "Первая дуэль раунда чаще проигрывается.".into(),
            c.m.rounds.iter().filter_map(|r| c.m.kills_of(r).next()).filter(|k| k.victim == p).take(8).filter_map(|k| moment(c, k.tick, "первая смерть раунда")).collect());
    } else if od >= 3 {
        add(Severity::Good, Area::Duels, format!("Опенинги в плюс: {}–{}", b.opening_kills, b.opening_deaths), "Хорошо открываешь раунды.".into(), vec![]);
    }

    // ---------------- utility
    if ut.flashes >= 4 {
        let useless = ut.useless_flash_pct();
        if useless >= 60.0 {
            add(
                Severity::Warn,
                Area::Utility,
                format!("{useless:.0}% флешек никого не ослепили"),
                format!("Из {} флешек врагов ослепило {} раз; в среднем {:.1} с ослепления врага на флешку.", ut.flashes, ut.enemies_flashed, ut.enemy_blind_secs / ut.flashes as f32),
                ut.flashes_detail.iter().filter(|f| f.enemy_secs < 0.7).take(8).filter_map(|f| moment(c, f.tick, "пустая флешка")).collect(),
            );
        }
        if ut.team_blind_secs > ut.enemy_blind_secs && ut.team_blind_secs > 4.0 {
            add(
                Severity::Bad,
                Area::Utility,
                format!("Флешишь своих больше, чем врагов: {:.0} с против {:.0} с", ut.team_blind_secs, ut.enemy_blind_secs),
                "Предупреждай о флешках и бросай их так, чтобы взрывались за спиной у тиммейтов.".into(),
                ut.flashes_detail.iter().filter(|f| f.team_secs > 1.0).take(8).filter_map(|f| moment(c, f.tick, format!("ослепил своих на {:.1} с", f.team_secs))).collect(),
            );
        }
    }
    if deaths >= 6 {
        let avg = ut.unused_value as f32 / deaths as f32;
        if avg >= 350.0 {
            add(
                Severity::Warn,
                Area::Utility,
                format!("Умираешь с гранатами: ${avg:.0} на смерть"),
                format!("Всего не брошено {} гранат на ${}. Используй их до дуэли.", ut.unused_at_death, ut.unused_value),
                {
                    let price = |k: &Kill| k.victim_inventory.iter().filter(|i| weapons::is_grenade_item(i)).map(|i| weapons::info(i).price as u32).sum::<u32>();
                    let mut v: Vec<(u32, i32)> = c.m.rounds.iter().flat_map(|r| c.m.kills_of(r)).filter(|k| k.victim == p).map(|k| (price(k), k.tick)).filter(|x| x.0 > 0).collect();
                    v.sort_by_key(|x| std::cmp::Reverse(x.0));
                    v.into_iter().take(8).filter_map(|(x, t)| moment(c, t, format!("осталось гранат на ${x}"))).collect()
                },
            );
        }
    }
    if me.economy.desync >= 3 {
        add(
            Severity::Warn,
            Area::Economy,
            format!("Закуп не совпадает с командой в {} раундах", me.economy.desync),
            "Фулл-бай, когда команда экономит, или эко, когда все закупились.".into(),
            me.economy.rounds.iter().filter(|r| (r.buy == super::economy::Buy::Full && r.team_buy == super::economy::Buy::Eco) || (r.buy == super::economy::Buy::Eco && r.team_buy == super::economy::Buy::Full)).filter_map(|r| c.m.round(r.round).map(|rr| Moment { round: r.round, tick: rr.freeze_end, label: format!("{} при командном {}", r.buy.label_ru(), r.team_buy.label_ru()) })).collect(),
        );
    }
    out.sort_by_key(|i| i.severity);
    out
}
