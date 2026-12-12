//! Plain-text match report for one player: printed by the CLI and copied by the GUI's
//! "Сводка для чата" button.

use crate::analysis::{Analysis, PlayerReport};
use crate::demo::{MatchData, Pid, Side};
use std::fmt::Write;

fn opt(v: Option<f32>, unit: &str) -> String {
    v.map(|x| format!("{x:.0}{unit}")).unwrap_or_else(|| "—".into())
}

fn opt1(v: Option<f32>, unit: &str) -> String {
    v.map(|x| format!("{x:.1}{unit}")).unwrap_or_else(|| "—".into())
}

pub fn scoreboard(m: &MatchData, a: &Analysis) -> String {
    let mut s = String::new();
    let sc = m.score();
    let names = |i: usize| m.meta.team_names[i].clone().unwrap_or_else(|| if i == 0 { "A".into() } else { "B".into() });
    let _ = writeln!(s, "{} — {} {}:{} {} ({} раундов)", m.meta.map, names(0), sc[0], sc[1], names(1), m.rounds.len());
    let _ = writeln!(s, "{:<18} {:>3} {:>3} {:>3} {:>6} {:>5} {:>5} {:>6}", "игрок", "K", "D", "A", "ADR", "HS%", "KAST", "рейт");
    for team in [crate::demo::Team::A, crate::demo::Team::B] {
        let mut rows: Vec<&PlayerReport> = a.players.iter().filter(|r| m.players[r.pid as usize].team == Some(team)).collect();
        rows.sort_by(|x, y| y.basic.rating.partial_cmp(&x.basic.rating).unwrap());
        for r in rows {
            let b = &r.basic;
            let _ = writeln!(
                s,
                "{:<18} {:>3} {:>3} {:>3} {:>6.1} {:>4.0}% {:>4.0}% {:>6.2}",
                r.name.chars().take(18).collect::<String>(),
                b.kills,
                b.deaths,
                b.assists,
                b.adr,
                b.hs_pct,
                b.kast,
                b.rating
            );
        }
        let _ = writeln!(s);
    }
    s
}

pub fn player(m: &MatchData, a: &Analysis, p: Pid) -> String {
    let Some(r) = a.player(p) else { return String::new() };
    let mut s = String::new();
    let b = &r.basic;
    let mv = &r.movement;
    let aim = &r.aim;
    let pos = &r.positioning;
    let ut = &r.utility;
    let _ = writeln!(s, "== {} — {} ==", r.name, m.meta.map);
    let side = |i: usize| &b.sides[i];
    let _ = writeln!(
        s,
        "K/D/A {}/{}/{} | ADR {:.1} | HS {:.0}% | KAST {:.0}% | рейтинг {:.2} | опенинги {}–{} | размены {} / разменян {}",
        b.kills, b.deaths, b.assists, b.adr, b.hs_pct, b.kast, b.rating, b.opening_kills, b.opening_deaths, b.trade_kills, b.traded_deaths
    );
    let _ = writeln!(
        s,
        "за T: {} раундов, {}–{} | за CT: {} раундов, {}–{} | мультикиллы 2k {} 3k {} 4k {} 5k {} | клатчи {}/{}",
        side(0).rounds,
        side(0).kills,
        side(0).deaths,
        side(1).rounds,
        side(1).kills,
        side(1).deaths,
        b.multi[2],
        b.multi[3],
        b.multi[4],
        b.multi[5],
        b.clutches.iter().filter(|c| c.won).count(),
        b.clutches.len()
    );
    let _ = writeln!(s, "\n[аим]");
    let _ = writeln!(
        s,
        "дуэлей {} (выиграно {}) | прицел при появлении врага: {} (гориз. {}, верт. {}{}) | ≤5°: {}",
        aim.duels,
        aim.duels_won,
        opt1(aim.xhair_median, "°"),
        opt1(aim.xhair_yaw_median, "°"),
        opt1(aim.xhair_pitch_median.map(f32::abs), "°"),
        aim.xhair_pitch_median.map(|p| if p > 0.0 { " ниже" } else { " выше" }).unwrap_or(""),
        opt(aim.xhair_good_pct, "%")
    );
    let _ = writeln!(
        s,
        "реакция {} | до урона {} | до убийства {} | пик скорости флика {} | коррекций {} | увидел первым {} (из них выиграл {})",
        opt(aim.reaction_median_ms, " мс"),
        opt(aim.ttd_median_ms, " мс"),
        opt(aim.ttk_median_ms, " мс"),
        opt(aim.flick_peak_median, "°/с"),
        opt1(aim.corrections_mean, ""),
        opt(aim.saw_first_pct, "%"),
        opt(aim.won_when_saw_first_pct, "%")
    );
    let bb = &aim.by_bullet;
    let _ = writeln!(
        s,
        "точность по пулям: 1-я {:.0}% ({}), 2–4 {:.0}% ({}), 5–9 {:.0}% ({}), 10+ {:.0}% ({}) | в голову {}/{} попаданий | ошибка в спрее {}",
        bb[0].acc(),
        bb[0].shots,
        bb[1].acc(),
        bb[1].shots,
        bb[2].acc(),
        bb[2].shots,
        bb[3].acc(),
        bb[3].shots,
        aim.head_hits,
        aim.hits_total,
        opt1(aim.spray_err_median, "°")
    );
    if aim.awp_shots > 0 {
        let _ = writeln!(
            s,
            "AWP: {} выстрелов, {} попаданий, без прицела {}, в движении {}, прицел→выстрел {}",
            aim.awp_shots,
            aim.awp_hits,
            aim.awp_noscope,
            aim.awp_moving,
            opt(aim.awp_scope_to_shot_ms, " мс")
        );
    }
    if let Some(sn) = &aim.sens {
        let _ = writeln!(s, "чувствительность ≈ {:.2} (по {} тикам, разброс {:.0}%)", sn.sensitivity, sn.samples, sn.spread * 100.0);
    }
    let _ = writeln!(s, "ослеплён всего {:.0} с, смертей ослеплённым {}", aim.blind_secs, aim.deaths_flashed);

    let _ = writeln!(s, "\n[мувмент]");
    let _ = writeln!(
        s,
        "первых пуль {} — точных {:.0}%, в движении {}, в прыжке {} | остановок {}: чистых {}, медленных {}, долгих {}, в движении {} | остановка {} → выстрел через {}{}",
        mv.first_shots,
        mv.accurate_first_pct,
        mv.first_shots_moving,
        mv.first_shots_air,
        mv.stops,
        mv.stops_good,
        mv.stops_slow,
        mv.stops_late,
        mv.stops_moving,
        opt(mv.decel_ms_median, " мс"),
        opt(mv.delay_ms_median, " мс"),
        mv.counter_key_pct.map(|k| format!(" | противоположная клавиша {k:.0}%")).unwrap_or_default()
    );
    let _ = writeln!(
        s,
        "время: бег {:.0}%, шаг {:.0}%, присед {:.0}%, стоя {:.0}% | пиков {} (выиграно {}), скорость выхода {} | держал {} (выиграно {})",
        mv.time_run_pct,
        mv.time_walk_pct,
        mv.time_crouch_pct,
        mv.time_still_pct,
        mv.peeks,
        mv.peeks_won,
        opt(mv.peek_speed_median, ""),
        mv.holds,
        mv.holds_won
    );

    let _ = writeln!(s, "\n[позиция]");
    let _ = writeln!(
        s,
        "смертей одному без размена {} из {} | со спины {} | первым в команде {} раз | до тиммейта при смерти {} | живёт в среднем {:.0} с",
        pos.deaths_alone_untraded,
        b.deaths,
        pos.deaths_from_behind,
        b.first_death_rounds,
        opt(pos.teammate_dist_median, ""),
        pos.avg_alive_secs
    );
    let top = |v: &[crate::analysis::positioning::Setup]| v.iter().take(4).map(|x| format!("{} {}", x.place, x.rounds)).collect::<Vec<_>>().join(", ");
    let _ = writeln!(s, "CT на 20 с: {} | T на 30 с: {}", top(&pos.ct_setups), top(&pos.t_setups));
    let places: Vec<String> = pos.places.iter().take(6).map(|p| format!("{} {}{:.0}с", p.place, p.side.map(|s| if s == Side::T { "T " } else { "CT " }).unwrap_or(""), p.secs)).collect();
    let _ = writeln!(s, "больше всего времени: {}", places.join(", "));

    let _ = writeln!(s, "\n[гранаты]");
    let _ = writeln!(
        s,
        "смоки {} флешки {} HE {} молотовы {} ({:.1} за раунд) | ослеплено врагов {} ({:.0} с), своих {:.0} с, пустых флешек {} | урон HE {} огнём {} | не брошено при смерти {} (${})",
        ut.smokes,
        ut.flashes,
        ut.hes,
        ut.molotovs,
        ut.per_round,
        ut.enemies_flashed,
        ut.enemy_blind_secs,
        ut.team_blind_secs,
        ut.useless_flashes,
        ut.he_damage,
        ut.fire_damage,
        ut.unused_at_death,
        ut.unused_value
    );
    let _ = writeln!(s, "\n[экономика] рассинхрон закупа с командой: {} раундов", r.economy.desync);

    if !r.insights.is_empty() {
        let _ = writeln!(s, "\n[что бросается в глаза]");
        for i in &r.insights {
            let mark = match i.severity {
                crate::analysis::insights::Severity::Bad => "✗",
                crate::analysis::insights::Severity::Warn => "!",
                crate::analysis::insights::Severity::Info => "·",
                crate::analysis::insights::Severity::Good => "✓",
            };
            let ms: Vec<String> = i.moments.iter().take(4).map(|m| format!("р{} {}", m.round, m.label)).collect();
            let _ = writeln!(s, "{mark} [{}] {} — {}{}", i.area.label_ru(), i.title, i.detail, if ms.is_empty() { String::new() } else { format!(" ({})", ms.join("; ")) });
        }
    }
    s
}
