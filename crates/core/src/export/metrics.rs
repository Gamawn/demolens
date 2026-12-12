//! Metrics for the LLM export. Every metric is kept as raw counts or samples, so several matches pool
//! exactly (a median over all duels, not a median of medians), and every value goes out with the amount
//! of data behind it: a model must be able to tell a habit from three unlucky duels.

use super::json::{Obj, num};
use super::noise::{self, ENOUGH, Verdict};
use super::rounds::Facts;
use crate::analysis::duels::{Duel, Outcome, Role};
use crate::analysis::geom::median;
use crate::analysis::{Analysis, PlayerReport};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Better {
    High,
    Low,
    /// A style, not a quality: no verdict.
    Neutral,
}

pub struct Def {
    pub key: &'static str,
    pub area: &'static str,
    pub unit: &'static str,
    pub better: Better,
    pub what: &'static str,
    /// What `n` counts.
    pub of: &'static str,
}

const fn d(key: &'static str, area: &'static str, unit: &'static str, better: Better, of: &'static str, what: &'static str) -> Def {
    Def { key, area, unit, better, what, of }
}

use Better::{High, Low, Neutral};

const IMPACT: &str = "вклад в раунды";
const AIM: &str = "аим";
const MOVE: &str = "мувмент";
const POS: &str = "позиция";
const UTIL: &str = "гранаты";
const ECO: &str = "экономика";

pub const DEFS: &[Def] = &[
    d("rating", IMPACT, "", High, "раунды", "рейтинг HLTV 1.0, 1.00 — средний уровень"),
    d("adr", IMPACT, "", High, "раунды", "средний урон за раунд"),
    d("kast", IMPACT, "%", High, "раунды", "раунды, где убил, ассистировал, выжил или был разменян"),
    d("kills_per_round", IMPACT, "", High, "раунды", "убийств за раунд"),
    d("deaths_per_round", IMPACT, "", Low, "раунды", "смертей за раунд"),
    d("multikill_rounds", IMPACT, "%", High, "раунды", "раунды с 2+ убийствами"),
    d("zero_impact_rounds", IMPACT, "%", Low, "раунды", "раунды, где умер, не сделав ни убийства, ни ассиста, и не был разменян"),
    d("opening_duels_won", IMPACT, "%", High, "первые дуэли раунда с участием игрока", "доля выигранных первых дуэлей раунда"),
    d("opening_involvement", IMPACT, "%", Neutral, "раунды", "как часто участвует в первой дуэли раунда"),
    d("died_first_of_team", IMPACT, "%", Low, "раунды", "раунды, где умер первым в своей команде"),
    d("trade_kills_per_round", IMPACT, "", High, "раунды", "размены за погибших тиммейтов (в течение 5 с) за раунд"),
    d("deaths_traded", IMPACT, "%", High, "смерти", "смерти, за которые тиммейты разменяли в течение 5 с"),
    d("clutches_won", IMPACT, "%", High, "клатчи (остался один против 1+)", "выигранные клатчи"),
    d("duels_won", AIM, "%", High, "решённые дуэли", "выигранные перестрелки (без ничьих)"),
    d("crosshair_error", AIM, "°", Low, "дуэли", "медианный угол между прицелом и головой врага в момент его появления"),
    d("crosshair_vertical", AIM, "°", Neutral, "дуэли", "вертикальная ошибка прицела при появлении врага: плюс — прицел ниже головы, минус — выше"),
    d("reaction", AIM, " мс", Low, "дуэли", "медиана от появления врага до первого выстрела"),
    d("time_to_damage", AIM, " мс", Low, "дуэли", "медиана от появления врага до первого урона по нему"),
    d("saw_enemy_first", AIM, "%", High, "дуэли", "дуэли, где заметил врага раньше, чем он тебя"),
    d("won_when_saw_first", AIM, "%", High, "решённые дуэли, где увидел первым", "победы в дуэлях, где увидел врага первым"),
    d("won_when_seen_first", AIM, "%", High, "решённые дуэли, где первым увидел враг", "победы в дуэлях, где враг увидел первым"),
    d("hit_rate_bullet_1", AIM, "%", High, "выстрелы", "попадания первой пулей"),
    d("hit_rate_bullets_2_4", AIM, "%", High, "выстрелы", "попадания пулями 2–4 очереди"),
    d("hit_rate_bullets_5_9", AIM, "%", High, "выстрелы", "попадания пулями 5–9 очереди"),
    d("hit_rate_bullets_10plus", AIM, "%", High, "выстрелы", "попадания пулями с 10-й"),
    d("headshot_hits", AIM, "%", High, "попадания", "доля попаданий в голову"),
    d("deaths_while_flashed", AIM, "%", Low, "смерти", "смерти ослеплённым"),
    d("first_bullet_accurate", MOVE, "%", High, "первые пули из винтовок, ПП, снайперок и Deagle", "первая пуля выпущена с места (скорость ниже 34% от максимальной)"),
    d("clean_counter_strafe", MOVE, "%", High, "остановки перед выстрелом", "чистый контр-стрейф: остановился быстро и сразу выстрелил"),
    d("stop_time", MOVE, " мс", Low, "остановки перед выстрелом", "медиана торможения до точной скорости"),
    d("peeks_won", MOVE, "%", High, "решённые дуэли, где вышел на стоящего врага", "победы, когда сам пикает"),
    d("holds_won", MOVE, "%", High, "решённые дуэли, где держал угол", "победы, когда держит угол, а враг выходит"),
    d("deaths_without_gun", MOVE, "%", Low, "смерти", "смерти с ножом, гранатой или бомбой в руках"),
    d("run_time", MOVE, "%", Neutral, "секунды жизни", "доля времени бегом (слышно), остальное — шаг, присед, стоя"),
    d("deaths_alone_untraded", POS, "%", Low, "смерти", "смерти, когда ближайший живой тиммейт дальше 900 юнитов и никто не разменял"),
    d("deaths_from_behind", POS, "%", Low, "смерти", "смерти, когда смотрел больше чем на 75° в сторону от убийцы"),
    d("mate_distance_at_death", POS, " юнитов", Neutral, "смерти", "медиана расстояния до ближайшего живого тиммейта при смерти"),
    d("peeks_with_mate_near", POS, "%", High, "выходы на стоящего врага", "выходы, когда живой тиммейт был ближе 900 юнитов и мог разменять"),
    d("alive_time", POS, " с", Neutral, "раунды", "сколько секунд в среднем живёт за раунд"),
    d("grenades_per_round", UTIL, "", High, "раунды", "брошенных гранат за раунд"),
    d("enemy_blind_per_flash", UTIL, " с", High, "флешки", "секунд ослепления врагов на одну флешку"),
    d("team_blind_per_flash", UTIL, " с", Low, "флешки", "секунд ослепления своих на одну флешку"),
    d("empty_flashes", UTIL, "%", Low, "флешки", "флешки, ослепившие врагов меньше чем на 0.7 с в сумме"),
    d("flashes_to_kill", UTIL, "%", High, "флешки", "флешки, после которых ослеплённого врага убили"),
    d("peeks_after_team_flash", UTIL, "%", High, "выходы на стоящего врага", "выходы в первые 3 с после взрыва флешки своей команды (своей или тиммейта) рядом с этим врагом"),
    d("grenade_damage_per_round", UTIL, "", High, "раунды", "урон HE и огнём по врагам за раунд"),
    d("unused_grenades_at_death", UTIL, " $", Low, "смерти", "стоимость неиспользованных гранат на одну смерть"),
    d("buy_mismatch", ECO, "%", Low, "раунды", "раунды с закупом вразрез с командой (фулл при командном эко или наоборот)"),
];

#[derive(Debug, Clone)]
enum Acc {
    /// A share of cases.
    Ratio { num: f64, den: f64 },
    /// An average over rounds, flashes or deaths; the sum of squares tells how much they differ.
    Mean { sum: f64, n: f64, squares: f64 },
    /// A median.
    Samples(Vec<f32>),
}

impl Acc {
    /// Standard error of the value. Shares have none of their own: they are compared as counts.
    fn error(&self) -> f64 {
        match self {
            Acc::Ratio { .. } => 0.0,
            Acc::Mean { n, .. } if *n < 2.0 => f64::INFINITY,
            Acc::Mean { sum, n, squares } => ((squares / n - (sum / n).powi(2)).max(0.0) / (n - 1.0)).sqrt(),
            Acc::Samples(v) => noise::median_error(v),
        }
    }
}

/// Raw data behind the metrics of one player, over one match or several.
#[derive(Debug, Clone, Default)]
pub struct Pool(BTreeMap<&'static str, Acc>);

fn duel_rate<'a>(it: impl Iterator<Item = &'a &'a Duel>) -> (f64, f64) {
    let (mut won, mut all) = (0.0, 0.0);
    for d in it.filter(|d| d.outcome != Outcome::Draw) {
        all += 1.0;
        if d.outcome == Outcome::Won {
            won += 1.0;
        }
    }
    (won, all)
}

impl Pool {
    fn ratio(&mut self, key: &'static str, num: impl Into<f64>, den: impl Into<f64>) {
        self.0.insert(key, Acc::Ratio { num: num.into(), den: den.into() });
    }
    fn samples(&mut self, key: &'static str, v: impl Iterator<Item = f32>) {
        self.0.insert(key, Acc::Samples(v.filter(|x| x.is_finite()).collect()));
    }
    /// `sum` over `n` cases is the value itself; `each` are the same cases one by one, for the spread.
    fn mean(&mut self, key: &'static str, sum: impl Into<f64>, n: impl Into<f64>, each: impl Iterator<Item = f64>) {
        self.0.insert(key, Acc::Mean { sum: sum.into(), n: n.into(), squares: each.map(|x| x * x).sum() });
    }

    /// `facts` are the rounds of the same player.
    pub fn of(a: &Analysis, r: &PlayerReport, facts: &[Facts]) -> Pool {
        let mut p = Pool::default();
        let each = |f: fn(&Facts) -> f64| facts.iter().map(f);
        let (b, mv, aim, pos, ut) = (&r.basic, &r.movement, &r.aim, &r.positioning, &r.utility);
        let rounds = b.rounds as f64;
        // deaths in the rounds: without those of a reconnect in freeze time, which count only for K/D
        let deaths = mv.deaths as f64;
        let per_round = |v: f32| v as f64 * rounds;

        p.mean("rating", per_round(b.rating), rounds, each(Facts::rating));
        p.mean("adr", b.damage, rounds, each(|f| f.damage as f64));
        p.ratio("kast", per_round(b.kast) / 100.0, rounds);
        p.mean("kills_per_round", b.kills, rounds, each(|f| f.kills as f64));
        p.mean("deaths_per_round", b.deaths, rounds, each(|f| f.death_tick.is_some() as u8 as f64));
        p.ratio("multikill_rounds", b.multi[2..].iter().map(|&x| x as f64).sum::<f64>(), rounds);
        // KAST already covers kill / assist / survived / traded: what is left is a round with no impact
        p.ratio("zero_impact_rounds", rounds - per_round(b.kast) / 100.0, rounds);
        p.ratio("opening_duels_won", b.opening_kills, b.opening_kills + b.opening_deaths);
        p.ratio("opening_involvement", b.opening_kills + b.opening_deaths, rounds);
        p.ratio("died_first_of_team", b.first_death_rounds, rounds);
        p.mean("trade_kills_per_round", b.trade_kills, rounds, each(|f| f.trades as f64));
        p.ratio("deaths_traded", b.traded_deaths, deaths);
        p.ratio("clutches_won", b.clutches.iter().filter(|c| c.won).count() as f64, b.clutches.len() as f64);

        let duels: Vec<&Duel> = a.duels_of(r.pid).collect();
        let contact = || duels.iter().filter(|d| d.contact_from_spotting);
        let (w, n) = duel_rate(duels.iter());
        p.ratio("duels_won", w, n);
        p.samples("crosshair_error", contact().filter_map(|d| d.xhair));
        p.samples("crosshair_vertical", contact().filter_map(|d| d.xhair_pitch));
        // the same windows as in analysis::aim: faster is a pre-fire, slower is not a reaction
        p.samples("reaction", contact().filter_map(|d| d.reaction_ms).filter(|r| (80.0..=1500.0).contains(r)));
        p.samples("time_to_damage", contact().filter_map(|d| d.ttd_ms).filter(|&r| r <= 3000.0));
        let decided = duels.iter().filter(|d| d.saw_first.is_some()).count() as f64;
        p.ratio("saw_enemy_first", duels.iter().filter(|d| d.saw_first == Some(true)).count() as f64, decided);
        let (w, n) = duel_rate(duels.iter().filter(|d| d.saw_first == Some(true)));
        p.ratio("won_when_saw_first", w, n);
        let (w, n) = duel_rate(duels.iter().filter(|d| d.saw_first == Some(false)));
        p.ratio("won_when_seen_first", w, n);
        for (i, key) in ["hit_rate_bullet_1", "hit_rate_bullets_2_4", "hit_rate_bullets_5_9", "hit_rate_bullets_10plus"].into_iter().enumerate() {
            p.ratio(key, aim.by_bullet[i].hits, aim.by_bullet[i].shots);
        }
        p.ratio("headshot_hits", aim.head_hits, aim.hits_total);
        p.ratio("deaths_while_flashed", aim.deaths_flashed, deaths);

        p.ratio("first_bullet_accurate", mv.first_shots_accurate, mv.first_shots);
        p.ratio("clean_counter_strafe", mv.stops_good, mv.stops);
        p.samples("stop_time", r.shots.iter().filter(|s| s.spray_idx == 1 && crate::analysis::weapons::needs_stop(&s.weapon)).filter_map(|s| s.stop.as_ref()?.decel_ms));
        let (w, n) = duel_rate(duels.iter().filter(|d| d.role == Role::Peeker));
        p.ratio("peeks_won", w, n);
        let peeks: Vec<&&Duel> = duels.iter().filter(|d| d.role == Role::Peeker).collect();
        p.ratio("peeks_with_mate_near", peeks.iter().filter(|d| d.mate_near()).count() as f64, peeks.len() as f64);
        p.ratio("peeks_after_team_flash", peeks.iter().filter(|d| d.team_flash.is_some()).count() as f64, peeks.len() as f64);
        let (w, n) = duel_rate(duels.iter().filter(|d| d.role == Role::Holder));
        p.ratio("holds_won", w, n);
        p.ratio("deaths_without_gun", mv.deaths_without_gun, deaths);
        let alive = per_round(pos.avg_alive_secs);
        p.ratio("run_time", alive * mv.time_run_pct as f64 / 100.0, alive);

        p.ratio("deaths_alone_untraded", pos.deaths_alone_untraded, deaths);
        p.ratio("deaths_from_behind", pos.deaths_from_behind, deaths);
        p.samples("mate_distance_at_death", pos.deaths.iter().filter_map(|d| d.teammate_dist));
        p.ratio("alive_time", alive, rounds);

        let flashes = || ut.flashes_detail.iter();
        p.mean("grenades_per_round", per_round(ut.per_round), rounds, each(|f| f.thrown as f64));
        p.mean("enemy_blind_per_flash", ut.enemy_blind_secs, ut.flashes, flashes().map(|f| f.enemy_secs as f64));
        p.mean("team_blind_per_flash", ut.team_blind_secs, ut.flashes, flashes().map(|f| f.team_secs as f64));
        p.ratio("empty_flashes", ut.useless_flashes, ut.flashes);
        p.ratio("flashes_to_kill", ut.flash_kills, ut.flashes);
        p.mean("grenade_damage_per_round", ut.he_damage + ut.fire_damage, rounds, each(|f| f.grenade_damage as f64));
        p.mean("unused_grenades_at_death", ut.unused_value, deaths, facts.iter().filter_map(|f| f.unused_value).map(|x| x as f64));
        p.ratio("buy_mismatch", r.economy.desync, rounds);
        p
    }

    pub fn merge(&mut self, o: &Pool) {
        for (k, v) in &o.0 {
            match (self.0.get_mut(k), v) {
                (Some(Acc::Ratio { num, den }), Acc::Ratio { num: n, den: d }) => {
                    *num += n;
                    *den += d;
                }
                (Some(Acc::Mean { sum, n, squares }), Acc::Mean { sum: s, n: k, squares: q }) => {
                    *sum += s;
                    *n += k;
                    *squares += q;
                }
                (Some(Acc::Samples(s)), Acc::Samples(x)) => s.extend_from_slice(x),
                _ => {
                    self.0.insert(k, v.clone());
                }
            }
        }
    }

    /// Value and the amount of data behind it.
    pub fn value(&self, def: &Def) -> Option<(f32, usize)> {
        match self.0.get(def.key)? {
            Acc::Ratio { den, .. } if *den <= 0.0 => None,
            Acc::Ratio { num, den } => Some(((num / den * if def.unit == "%" { 100.0 } else { 1.0 }) as f32, den.round() as usize)),
            Acc::Mean { n, .. } if *n <= 0.0 => None,
            Acc::Mean { sum, n, .. } => Some(((sum / n) as f32, n.round() as usize)),
            Acc::Samples(s) => Some((median(&mut s.clone())?, s.len())),
        }
    }

    pub fn get(&self, key: &str) -> Option<f32> {
        self.value(DEFS.iter().find(|d| d.key == key)?).map(|v| v.0)
    }

    /// This pool against another one: None for a matter of style or when there is nothing to compare.
    pub fn compare(&self, def: &Def, base: &Pool) -> Option<Verdict> {
        if def.better == Neutral {
            return None;
        }
        let (me, n) = self.value(def)?;
        let (oth, m) = base.value(def)?;
        let (a, b) = (self.0.get(def.key)?, base.0.get(def.key)?);
        if let (Acc::Ratio { num: x, den: n }, Acc::Ratio { num: y, den: m }) = (a, b) {
            return Some(noise::shares((*x, *n), (*y, *m), def.better == High));
        }
        if n < ENOUGH || m < ENOUGH {
            return Some(Verdict::Few);
        }
        let gain = if def.better == High { me - oth } else { oth - me };
        Some(noise::judge(gain as f64, noise::small(oth as f64, false), a.error().hypot(b.error())))
    }
}

fn digits(def: &Def) -> u32 {
    match def.key {
        "rating" | "kills_per_round" | "deaths_per_round" | "trade_kills_per_round" | "grenades_per_round" => 2,
        _ if matches!(def.unit, " мс" | " юнитов" | " $" | "%") => 0,
        _ => 1,
    }
}

/// The metrics table: own value, the same value over all the other players, sample size, verdict.
/// The others are pooled just like the player: a median of their single-match values would be 0 for
/// anything rare (clutches won, deaths while flashed) and would make up a difference out of nothing.
/// `recent` is the player's own latest matches, `before` his matches earlier than the ones in `me`.
pub fn table(me: &Pool, others: &Pool, recent: Option<&Pool>, before: Option<&Pool>) -> Value {
    let mut areas: serde_json::Map<String, Value> = Default::default();
    for def in DEFS {
        let Some((v, n)) = me.value(def) else { continue };
        let oth = others.value(def).filter(|o| o.1 >= ENOUGH).map(|o| o.0);
        let dg = digits(def);
        let past = before.and_then(|b| Some((b, b.value(def)?)));
        let row = Obj::new()
            .set("metric", def.key)
            .set("what", def.what)
            .set("unit", if def.unit.is_empty() { "число" } else { def.unit.trim() })
            .set("better", match def.better {
                High => "больше",
                Low => "меньше",
                Neutral => "нет: это стиль",
            })
            .set("me", num(v, dg))
            .opt("others", oth.map(|o| num(o, dg)))
            .opt("recent", recent.and_then(|r| r.value(def)).map(|r| num(r.0, dg)))
            .opt("verdict", oth.and_then(|_| me.compare(def, others)).map(Verdict::against))
            .set("n", n)
            .set("n_of", def.of)
            .opt("before", past.map(|(_, x)| num(x.0, dg)))
            .opt("before_n", past.map(|(_, x)| x.1))
            .opt("change", past.and_then(|(b, _)| me.compare(def, b)).map(Verdict::change))
            .build();
        areas.entry(def.area).or_insert_with(|| json!([])).as_array_mut().expect("array").push(row);
    }
    Value::Object(areas)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_definition_is_filled_and_back() {
        let r = PlayerReport {
            pid: 0,
            name: "x".into(),
            basic: Default::default(),
            movement: Default::default(),
            aim: Default::default(),
            positioning: Default::default(),
            utility: Default::default(),
            economy: Default::default(),
            shots: vec![],
            insights: vec![],
        };
        let a = Analysis { version: 0, has_inputs: false, players: vec![], duels: vec![] };
        let p = Pool::of(&a, &r, &[]);
        let defs: std::collections::BTreeSet<&str> = DEFS.iter().map(|d| d.key).collect();
        let filled: std::collections::BTreeSet<&str> = p.0.keys().copied().collect();
        assert_eq!(defs.len(), DEFS.len(), "duplicate keys");
        assert_eq!(defs, filled);
        // nothing played: no values, no division by zero
        assert!(DEFS.iter().all(|d| p.value(d).is_none()));
    }

    #[test]
    fn pooling_is_exact() {
        let def = |k: &str| DEFS.iter().find(|d| d.key == k).unwrap();
        let mut a = Pool::default();
        a.ratio("duels_won", 1.0, 4.0);
        a.samples("reaction", [100.0, 300.0].into_iter());
        let mut b = Pool::default();
        b.ratio("duels_won", 5.0, 6.0);
        b.samples("reaction", [500.0, f32::NAN, 700.0, 900.0].into_iter());
        a.merge(&b);
        assert_eq!(a.value(def("duels_won")), Some((60.0, 10)));
        assert_eq!(a.value(def("reaction")), Some((500.0, 5)));
    }

    #[test]
    fn verdicts_know_the_direction_and_the_spread() {
        let def = |k: &str| DEFS.iter().find(|d| d.key == k).unwrap();
        // the same value every round, but for a swing of `spread` up and down
        let damage = |v: f64, spread: f64, n: usize| {
            let mut p = Pool::default();
            p.mean("adr", v * n as f64, n as f64, (0..n).map(|i| if i % 2 == 0 { v + spread } else { v - spread }));
            p
        };
        let base = damage(75.0, 60.0, 2000);
        let adr = def("adr");
        assert_eq!(damage(90.0, 60.0, 20).compare(adr, &base), Some(Verdict::Chance));
        assert_eq!(damage(90.0, 60.0, 300).compare(adr, &base), Some(Verdict::Clear(true)));
        assert_eq!(damage(60.0, 60.0, 300).compare(adr, &base), Some(Verdict::Clear(false)));
        assert_eq!(damage(90.0, 5.0, 20).compare(adr, &base), Some(Verdict::Clear(true)));
        assert_eq!(damage(78.0, 5.0, 300).compare(adr, &base), Some(Verdict::Same));
        assert_eq!(damage(20.0, 60.0, 3).compare(adr, &base), Some(Verdict::Few));

        let reaction = |from: f32, n: usize| {
            let mut p = Pool::default();
            p.samples("reaction", (0..n).map(|i| from + (i * 37 % n) as f32 * 300.0 / n as f32));
            p
        };
        let (slow, base) = (reaction(250.0, 400), reaction(150.0, 4000));
        assert_eq!(slow.compare(def("reaction"), &base), Some(Verdict::Clear(false)));
        assert_eq!(base.compare(def("reaction"), &slow), Some(Verdict::Clear(true)));
        assert_eq!(reaction(210.0, 9).compare(def("reaction"), &base), Some(Verdict::Chance));

        let mut style = Pool::default();
        style.ratio("run_time", 20.0, 100.0);
        assert_eq!(style.compare(def("run_time"), &style.clone()), None);
    }

    #[test]
    fn earlier_matches_go_next_to_the_new_ones() {
        let shots = |good: f64, all: f64| {
            let mut p = Pool::default();
            p.ratio("first_bullet_accurate", good, all);
            p
        };
        let row = &table(&shots(280.0, 400.0), &shots(2800.0, 4000.0), None, Some(&shots(240.0, 400.0)))[MOVE][0];
        assert_eq!((&row["me"], &row["before"], &row["before_n"]), (&70.into(), &60.into(), &400.into()));
        assert_eq!((&row["verdict"], &row["change"]), (&"на уровне".into(), &"стало лучше".into()));
    }

    #[test]
    fn rare_events_compare_with_all_the_others_together() {
        let one = |num: f64| {
            let mut p = Pool::default();
            p.ratio("deaths_while_flashed", num, 10.0);
            p
        };
        // one player in five died flashed in every second match: the median of matches would be 0
        let mut others = one(2.0);
        for num in [0.0, 0.0, 2.0, 0.0] {
            others.merge(&one(num));
        }
        let mut me = one(0.0);
        (0..9).for_each(|i| me.merge(&one((i % 2) as f64)));
        let row = &table(&me, &others, None, None)[AIM][0];
        assert_eq!(row["me"], 4);
        assert_eq!(row["others"], 8);
        assert_ne!(row["verdict"], "хуже");
    }
}
