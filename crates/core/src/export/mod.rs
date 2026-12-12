//! Export for a language model: one match in full detail, or several matches pooled.
//!
//! The file is self-contained: it starts with the task and the reading rules, so it can be dropped into
//! any chat as is. Raw 64 Hz tracks are left out (a model cannot use them); instead there are place
//! names, seconds, who was alive, and every metric next to the other players' value and its sample size.
//! No API keys, tokens, SteamIDs or local paths get in here.

mod grenades;
mod json;
pub mod metrics;
mod noise;
pub mod rounds;

use crate::analysis::duels::{Duel, Outcome, Role};
use crate::analysis::insights::{Insight, Severity};
use crate::analysis::{Analysis, Ctx, weapons};
use crate::config::{Config, Paths, sanitize, write_atomic};
use crate::demo::model::*;
use crate::store::{Entry, Library, Stage};
use anyhow::{Context, Result, bail};
use grenades::Grenades;
use json::{Obj, num, print};
use metrics::Pool;
use rounds::{Facts, Places, SideStat, Story, Tally};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

// ------------------------------------------------------------------ digest of one match

#[derive(Debug, Clone, Default)]
struct Spot {
    secs: f32,
    kills: u32,
    deaths: u32,
    alone: u32,
    behind: u32,
    first: u32,
}

/// (question, order, answer) -> won, lost, draw
type Splits = BTreeMap<(u8, u8, String), [u32; 3]>;

/// One player's match boiled down to what pools with other matches.
#[derive(Debug, Clone)]
pub struct Digest {
    pub nick: String,
    pub map: String,
    /// Unix time the match started, if known.
    pub time: Option<i64>,
    /// Which match in a row it was that evening, starting from 1.
    pub nth: Option<u32>,
    pub score: [u16; 2],
    kda: [u16; 3],
    opening: [u16; 2],
    pool: Pool,
    /// All the other players of the match together.
    others: Pool,
    tally: Tally,
    tally_enemies: Tally,
    tally_others: Tally,
    /// (map, side)
    sides: BTreeMap<(String, &'static str), SideStat>,
    grenades: Grenades,
    others_grenades: Grenades,
    /// weapon -> kills, headshots, shots, hits, damage
    weapons: BTreeMap<String, [u32; 5]>,
    /// (map, side, place)
    spots: BTreeMap<(String, &'static str, String), Spot>,
    /// (map, side, place) -> rounds
    setups: BTreeMap<(String, &'static str, String), u32>,
    splits: Splits,
    others_splits: Splits,
    /// In full for the single match, and with the moments in one line for a series.
    findings: [Value; 2],
    lost_rounds: Vec<String>,
    facts: Vec<Facts>,
}

const SPLITS: [&str; 13] = [
    "моё оружие",
    "дистанция",
    "кто увидел первым",
    "кто двигался",
    "моё здоровье при встрече",
    "мой первый выстрел",
    "я ослеплён флешкой",
    "враг ослеплён флешкой",
    "флешка моей команды взорвалась рядом с врагом за 3 с до встречи",
    "ближайший живой тиммейт при встрече",
    "мои выходы на стоящего врага: чем поддержаны",
    "винтовки: дистанция и мой первый выстрел",
    "винтовки от 500 юнитов: кто двигался и мой первый выстрел",
];

fn splits(d: &Duel) -> Vec<(u8, u8, String)> {
    let yes_no = |v: bool| (!v as u8, if v { "да" } else { "нет" });
    let enemy_blind = yes_no(d.enemy_blind_secs > 0.5);
    let flash = match d.team_flash {
        Some(f) if f.by == d.player => (0, "моя"),
        Some(_) => (1, "тиммейта"),
        None => (2, "не было"),
    };
    let mate = match d.mate {
        Some((_, x)) if x <= 500.0 => (0, "до 500 юнитов"),
        Some(_) if d.mate_near() => (1, "500–900"),
        Some(_) => (2, "дальше 900"),
        None => (3, "никого не осталось"),
    };
    let class = weapons::info(&d.weapon).class;
    let dist = match d.distance {
        x if x < 500.0 => (0, "до 500 юнитов"),
        x if x < 1000.0 => (1, "500–1000"),
        x if x < 1500.0 => (2, "1000–1500"),
        _ => (3, "больше 1500"),
    };
    let saw = match d.saw_first {
        Some(true) => (0, "я"),
        Some(false) => (1, "враг"),
        None => (2, "одновременно или неясно"),
    };
    let hp = match d.hp_at_contact {
        81.. => (0, "81–100"),
        41..=80 => (1, "41–80"),
        _ => (2, "до 40"),
    };
    let shot = match d.first_shot_accurate {
        Some(true) => (0, "с места"),
        Some(false) => (1, "в движении"),
        None => (2, "не выстрелил"),
    };
    let mut v: Vec<(u8, u8, String)> = vec![
        (0, class as u8, class.label_ru().into()),
        (1, dist.0, dist.1.into()),
        (2, saw.0, saw.1.into()),
        (3, d.role as u8, d.role.label_ru().into()),
        (4, hp.0, hp.1.into()),
        (5, shot.0, shot.1.into()),
        (6, yes_no(d.flashed).0, yes_no(d.flashed).1.into()),
        (7, enemy_blind.0, enemy_blind.1.into()),
        (8, flash.0, flash.1.into()),
        (9, mate.0, mate.1.into()),
    ];
    if d.role == Role::Peeker {
        let (i, name) = match (d.team_flash.is_some(), d.mate_near()) {
            (true, true) => (0, "и флешкой, и тиммейтом ближе 900"),
            (true, false) => (1, "только флешкой"),
            (false, true) => (2, "только тиммейтом ближе 900"),
            (false, false) => (3, "ничем"),
        };
        v.push((10, i, name.into()));
    }
    // moving costs nothing up close and a lot at range: the two only show together
    if class == weapons::Class::Rifle && d.first_shot_accurate.is_some() {
        let near = match d.distance {
            x if x < 500.0 => (0, "до 500 юнитов"),
            x if x < 1000.0 => (2, "500–1000"),
            _ => (4, "больше 1000"),
        };
        v.push((11, near.0 + shot.0, format!("{}, {}", near.1, shot.1)));
        if d.distance >= 500.0 {
            v.push((12, d.role as u8 * 2 + shot.0, format!("{}, {}", d.role.label_ru(), shot.1)));
        }
    }
    v
}

fn splits_of(a: &Analysis, p: Pid) -> Splits {
    let mut out = Splits::new();
    for d in a.duels_of(p) {
        let i = match d.outcome {
            Outcome::Won => 0,
            Outcome::Lost => 1,
            Outcome::Draw => 2,
        };
        for key in splits(d) {
            out.entry(key).or_default()[i] += 1;
        }
    }
    out
}

fn merge_splits(to: &mut Splits, from: &Splits) {
    for (k, v) in from {
        for (a, b) in to.entry(k.clone()).or_default().iter_mut().zip(v) {
            *a += b;
        }
    }
}

fn side_label(s: Option<Side>) -> &'static str {
    s.map(|s| s.label()).unwrap_or("?")
}

impl Digest {
    pub fn of(m: &MatchData, a: &Analysis, p: Pid, time: Option<i64>) -> Result<Digest> {
        let r = a.player(p).context("игрока нет в анализе")?;
        let c = Ctx::new(m);
        let places = Places(Default::default());
        let story = Story { c: &c, a, p, places: &places };
        let facts = rounds::facts(&c, p);
        let map = m.meta.map.clone();
        let score = if m.players[p as usize].team == Some(Team::B) { [m.score()[1], m.score()[0]] } else { m.score() };

        let mut spots: BTreeMap<(String, &'static str, String), Spot> = BTreeMap::new();
        for x in &r.positioning.places {
            spots.entry((map.clone(), side_label(x.side), x.place.clone())).or_default().secs += x.secs;
        }
        for d in &r.positioning.deaths {
            let s = spots.entry((map.clone(), side_label(m.side_of(p, d.round)), d.place.clone())).or_default();
            s.deaths += 1;
            s.alone += (!d.traded && d.teammate_dist.is_none_or(|x| x > 900.0)) as u32;
            s.behind += d.from_behind as u32;
            s.first += d.first_of_team as u32;
        }
        for k in m.events.kills.iter().filter(|k| k.attacker == Some(p) && c.enemies(p, k.victim, k.round)) {
            if let Some(place) = story.place(p, k.tick) {
                spots.entry((map.clone(), side_label(m.side_of(p, k.round)), place)).or_default().kills += 1;
            }
        }
        let mut setups = BTreeMap::new();
        for (side, list) in [("CT", &r.positioning.ct_setups), ("T", &r.positioning.t_setups)] {
            for s in list {
                setups.insert((map.clone(), side, s.place.clone()), s.rounds as u32);
            }
        }
        let team = |q: Pid| m.players[q as usize].team;
        let mut sides: BTreeMap<(String, &'static str), SideStat> = BTreeMap::new();
        for f in &facts {
            sides.entry((map.clone(), f.side.label())).or_default().add(f);
        }
        let (mut others, mut tally_others, mut others_grenades, mut others_splits) = (Pool::default(), Tally::default(), Grenades::default(), Splits::new());
        // rounds of the opposing team as its most present player saw them
        let mut enemy: Vec<Facts> = vec![];
        for o in a.players.iter().filter(|o| o.pid != p && o.basic.rounds > 0) {
            let theirs = rounds::facts(&c, o.pid);
            others.merge(&Pool::of(a, o, &theirs));
            tally_others.merge(&Tally::of(&theirs));
            others_grenades.merge(&Grenades::of(&c, o));
            merge_splits(&mut others_splits, &splits_of(a, o.pid));
            if team(o.pid) == team(p) {
                for f in &theirs {
                    sides.entry((map.clone(), f.side.label())).or_default().add_mate(f);
                }
            } else if theirs.len() > enemy.len() {
                enemy = theirs;
            }
        }
        let b = &r.basic;
        Ok(Digest {
            nick: r.name.clone(),
            time,
            nth: None,
            score,
            kda: [b.kills, b.deaths, b.assists],
            opening: [b.opening_kills, b.opening_deaths],
            pool: Pool::of(a, r, &facts),
            others,
            tally: Tally::of(&facts),
            tally_enemies: Tally::of(&enemy),
            tally_others,
            sides,
            grenades: Grenades::of(&c, r),
            others_grenades,
            weapons: b.weapons.iter().map(|w| (w.weapon.clone(), [w.kills as u32, w.headshots as u32, w.shots, w.hits, w.damage])).collect(),
            spots,
            setups,
            splits: splits_of(a, p),
            others_splits,
            findings: [findings(&r.insights, m, false), findings(&r.insights, m, true)],
            lost_rounds: facts.iter().filter(|f| f.won == Some(false)).filter_map(|f| story.line(f)).collect(),
            facts,
            map,
        })
    }

    pub fn won(&self) -> Option<bool> {
        (self.score[0] != self.score[1]).then_some(self.score[0] > self.score[1])
    }

    fn result(&self) -> &'static str {
        match self.won() {
            Some(true) => "победа",
            Some(false) => "поражение",
            None => "ничья",
        }
    }

    fn merge(&mut self, o: &Digest) {
        self.pool.merge(&o.pool);
        self.others.merge(&o.others);
        self.tally.merge(&o.tally);
        self.tally_enemies.merge(&o.tally_enemies);
        self.tally_others.merge(&o.tally_others);
        self.grenades.merge(&o.grenades);
        self.others_grenades.merge(&o.others_grenades);
        for (k, v) in &o.sides {
            self.sides.entry(k.clone()).or_default().merge(v);
        }
        for (k, v) in &o.weapons {
            for (a, b) in self.weapons.entry(k.clone()).or_default().iter_mut().zip(v) {
                *a += b;
            }
        }
        for (k, v) in &o.spots {
            let s = self.spots.entry(k.clone()).or_default();
            s.secs += v.secs;
            s.kills += v.kills;
            s.deaths += v.deaths;
            s.alone += v.alone;
            s.behind += v.behind;
            s.first += v.first;
        }
        for (k, v) in &o.setups {
            *self.setups.entry(k.clone()).or_default() += v;
        }
        merge_splits(&mut self.splits, &o.splits);
        merge_splits(&mut self.others_splits, &o.others_splits);
    }

    fn situations_json(&self, before: Option<&Digest>) -> Value {
        rounds::situations(&self.tally, &self.tally_enemies, &self.tally_others, before.map(|b| &b.tally))
    }

    fn sides_json(&self, before: Option<&Digest>) -> Value {
        self.sides.iter().map(|(k, s)| s.json(&k.0, k.1, before.and_then(|b| b.sides.get(k)))).collect()
    }

    fn grenades_json(&self, before: Option<&Digest>) -> Value {
        self.grenades.json(&self.others_grenades, before.map(|b| &b.grenades))
    }

    fn weapons_json(&self) -> Value {
        let mut v: Vec<_> = self.weapons.iter().filter(|(_, w)| w[0] > 0 || w[2] >= 10 || w[4] >= 50).collect();
        v.sort_by_key(|(_, w)| std::cmp::Reverse((w[0], w[4])));
        v.into_iter()
            .take(12)
            .map(|(name, w)| {
                Obj::new()
                    .set("weapon", name.as_str())
                    .set("kills", w[0])
                    .set("headshot_kills", w[1])
                    .set("shots", w[2])
                    .set("hits", w[3])
                    .opt("hit_pct", (w[2] > 0).then(|| num(w[3] as f32 * 100.0 / w[2] as f32, 0)))
                    .set("damage", w[4])
                    .build()
            })
            .collect()
    }

    fn duels_json(&self, before: Option<&Digest>) -> Value {
        let decided = |w: &[u32; 3]| (w[0] as f64, (w[0] + w[1]) as f64);
        let pct = |w: &[u32; 3]| (w[0] + w[1] > 0).then(|| num(w[0] as f32 * 100.0 / (w[0] + w[1]) as f32, 0));
        let mut out: Vec<Value> = vec![];
        for (i, q) in SPLITS.iter().enumerate() {
            let rows: Vec<Value> = self
                .splits
                .iter()
                .filter(|(k, _)| k.0 as usize == i)
                .map(|(k, w)| {
                    let others = self.others_splits.get(k);
                    let past = before.and_then(|b| b.splits.get(k));
                    let verdict = |base: &[u32; 3]| rounds::enough(noise::shares(decided(w), decided(base), true));
                    Obj::new()
                        .set("value", k.2.as_str())
                        .set("won", w[0])
                        .set("lost", w[1])
                        .set("draw", w[2])
                        .opt("win_pct", pct(w))
                        .opt("others_win_pct", others.and_then(pct))
                        .opt("verdict", others.and_then(verdict).map(|v| v.against()))
                        .opt("before_decided", past.map(|b| b[0] + b[1]))
                        .opt("before_win_pct", past.and_then(pct))
                        .opt("change", past.and_then(verdict).map(|v| v.change()))
                        .build()
                })
                .collect();
            if !rows.is_empty() {
                out.push(json!({"by": q, "rows": rows}));
            }
        }
        Value::from(out)
    }

    /// Places where the player fights, per map and side, the deadliest first.
    fn places_json(&self, per_side: usize) -> Value {
        let mut groups: BTreeMap<(&str, &str), Vec<(&str, &Spot)>> = BTreeMap::new();
        for ((map, side, place), s) in &self.spots {
            if s.kills + s.deaths > 0 {
                groups.entry((map, side)).or_default().push((place, s));
            }
        }
        let mut out = vec![];
        for ((map, side), mut v) in groups {
            v.sort_by_key(|(_, s)| std::cmp::Reverse((s.deaths, s.kills)));
            for (place, s) in v.into_iter().take(per_side) {
                out.push(
                    Obj::new()
                        .set("map", map)
                        .set("side", side)
                        .set("place", if place.is_empty() { "без названия" } else { place })
                        .set("kills", s.kills)
                        .set("deaths", s.deaths)
                        .opt("deaths_alone_untraded", (s.alone > 0).then_some(s.alone))
                        .opt("deaths_killer_behind_or_aside", (s.behind > 0).then_some(s.behind))
                        .opt("deaths_first_of_team", (s.first > 0).then_some(s.first))
                        .set("seconds_spent", num(s.secs, 0))
                        .build(),
                );
            }
        }
        Value::from(out)
    }

    fn setups_json(&self) -> Value {
        let mut groups: BTreeMap<(&str, &str), Vec<(&str, u32)>> = BTreeMap::new();
        for ((map, side, place), n) in &self.setups {
            groups.entry((map, side)).or_default().push((place, *n));
        }
        groups
            .into_iter()
            .map(|((map, side), mut v)| {
                v.sort_by_key(|x| std::cmp::Reverse(x.1));
                let places: serde_json::Map<String, Value> = v.into_iter().take(6).map(|(p, n)| (p.to_string(), Value::from(n))).collect();
                json!({"map": map, "side": side, "second": if side == "CT" { 20 } else { 30 }, "rounds_by_place": places})
            })
            .collect()
    }
}

// ------------------------------------------------------------------ texts

/// `series` is the number of matches, `since` the date that splits them into before and after.
fn task(nick: &str, series: Option<usize>, since: Option<&str>) -> Vec<String> {
    let mut v = vec![match series {
        None => format!("Ты тренер по Counter-Strike 2. Здесь один матч FACEIT, снятый с демки, глазами игрока {nick} (в данных он «me»). Найди его слабые стороны и объясни, что и как делать, чтобы чаще побеждать."),
        Some(n) => format!("Ты тренер по Counter-Strike 2. Здесь сводка по матчам FACEIT игрока {nick} (в данных он «me»), матчей: {n}. Найди его слабые стороны, которые повторяются, и объясни, что и как делать, чтобы чаще побеждать."),
    }];
    v.push(
        match series {
            None => "1. Начни с раундов: пройди rounds и situations и назови, из-за чего проиграны раунды. Отдели то, что зависело от me, от того, что решили тиммейты, экономика или соперник.",
            Some(_) => "1. Начни с раундов: по situations и lost_rounds назови, где теряются раунды. Отдели то, что зависит от me, от того, что решают тиммейты, экономика или соперник.",
        }
        .into(),
    );
    if let Some(day) = since {
        v.push(format!("Главный вопрос этого файла — что изменилось. Основные цифры здесь за матчи с {day}, рядом в before те же цифры за более ранние матчи, а change говорит, значит ли разница что-нибудь. Начни ответ с этого: что стало лучше, что хуже, что осталось как было. Если в чате уже есть прошлый разбор с целями, пройди по каждой цели: достигнута, движется или нет."));
    }
    let moment = if series.is_some() { "«карта, дата, раунд N»" } else { "«раунд N, M:SS»" };
    v.push(format!("2. Назови 3–5 главных слабых сторон по порядку влияния на победу. К каждой приведи доказательства: цифры из metrics, duels_by, by_map_side, grenades, places и конкретные моменты в виде {moment}. Если цифра стоит на малом n, скажи об этом."));
    v.extend(
        [
            "3. Для каждой слабой стороны дай решение: как играть эту ситуацию иначе прямо в матче (позиция, тайминг, граната, ожидание размена, отказ от дуэли) и что тренировать, сколько минут и на чём.",
            "4. Поставь по каждой стороне измеримую цель: какая цифра из файла и до какого значения должна измениться.",
            "5. Назови 2–3 сильные стороны, на которые стоит опереться, и одно самое важное правило на следующий матч.",
            "Опирайся только на данные файла. Если данных для вывода не хватает, так и напиши, не додумывай. Не пересказывай цифры подряд: нужны причины и решения. Отвечай по-русски.",
        ]
        .map(String::from),
    );
    v
}

fn how_to_read(m: Option<&MatchData>) -> Vec<String> {
    let mut v: Vec<String> = [
        "Время t — секунды от начала раунда (конец закупки), а не обратный таймер на экране. Длина раунда 115 с, бомба взрывается через 40 с после установки.",
        "Названия мест — внутриигровые зоны карты, расстояния — в игровых юнитах: 1000 юнитов ≈ 25 м.",
        "metrics: me — значение игрока, others — то же по всем остальным игрокам тех же матчей вместе, better — куда лучше, n — объём данных под цифрой me (n_of — что посчитано). Чем меньше n, тем слабее вывод.",
        "verdict во всех таблицах сравнивает разницу с обычным разбросом при таком объёме данных. «может быть случайностью» — не строй на ней вывод; «скорее лучше», «скорее хуже» — намёк, нужны другие подтверждения; «лучше», «хуже» — разница заметно больше разброса. Строк десятки, поэтому одна-две и из последних могут оказаться случайными.",
        "situations — доля выигранных раундов в разных условиях. enemies_win_pct — то же у команды соперника, когда в такой ситуации была она (например, её ретейки против нас), others_win_pct — у остальных девяти игроков в такой же личной ситуации. Низкая доля сама по себе не слабость: смотри, хуже ли она, чем у них.",
        "duels_by — доля выигранных дуэлей в разных условиях; win_pct считается без ничьих, others_win_pct — то же у остальных девяти игроков. Ничья — обменялись уроном и разошлись.",
        "by_map_side — карта и сторона: me рядом со средним тиммейтом (average_mate) в тех же раундах. Если у тиммейтов то же самое, дело в команде, а не в me. early_deaths — смерти в первые 30 с раунда, full_buy_vs_full_buy — выиграно из сыгранных.",
        "grenades — по видам: bought — куплено (вместе с гранатами для тиммейтов), thrown — брошено, worked — сработало (флешка ослепила врага на 1 с и дольше, HE или огонь нанесли врагу урон), unused_at_death — осталось при смерти. Огонь часто бросают, чтобы закрыть проход: отсутствие урона тогда не ошибка. У смока результат не считается.",
        "saw_first — кто раньше увидел другого по данным радара: это приближение, а не точное время, когда игрок заметил врага глазами.",
        "findings — автоматические выводы программы по порогам, каждый по одному матчу; moments — самые яркие примеры к ним, а не все случаи. Проверяй их по остальным данным, а не повторяй. «У остальных в матче» там — медиана по игрокам, поэтому цифры чуть расходятся с others.",
        "Выход на стоящего врага (пик) считается поддержанным флешкой, если флешка моей команды, своя или тиммейта, взорвалась рядом с этим врагом не раньше чем за 3 с до встречи: peeks_after_team_flash в metrics и разрезы в duels_by. Тиммейт ближе 900 юнитов — тот, кто мог разменять.",
        "Чего в файле нет: голосовой связи, замысла команды, уровня соперников, гранат соперника, которые не задели me.",
    ]
    .map(String::from)
    .into();
    if let Some(m) = m {
        v.push("my_grenade и mate_grenade — гранаты me и тиммейтов (by). t — момент броска, went_off — момент взрыва: связь флешки с выходом считай от went_off, а не от t. Смок стоит 22 с, огонь горит до 7 с. enemies_blinded — врагов, ослеплённых на 1 с и дольше, led_to_kill — ослеплённого убил кто-то из моей команды.".into());
        v.push("В duel: mates — живые тиммейты в момент встречи, от ближнего к дальнему, в виде «место, расстояние до me»; пусто — me остался один. team_flash — готовая связь с флешкой команды: кто бросил и за сколько секунд до встречи она взорвалась. enemy_blind_s — сколько ещё секунд враг был слеп. В positions у тиммейтов та же запись с расстоянием до me, пока me жив.".into());
        v.push("rounds.events — события по порядку. Поля-флажки (headshot, trade, i_was_flashed и другие) есть, только когда это правда. Сторона victim_team и счёт живых alive_my_vs_enemy даны с точки зрения команды me.".into());
        v.push("bought — что me купил в этом раунде, включая оружие для тиммейтов. my_equipment — сколько стоит то, с чем он вышел, вместе с сохранённым с прошлого раунда.".into());
        v.push("Событие positions показывает всех живых игроков, но сам игрок видел только часть: не упрекай его в том, чего он не мог знать.".into());
        if !m.timeline.has_inputs {
            v.push("В этом матче нет данных о нажатиях клавиш и мыши.".into());
        }
    }
    v
}

/// Moments of one finding in a series, where every match has its own findings.
const SHORT_MOMENTS: usize = 4;

/// `short`: the moments as one line of text, only the first few.
fn findings(list: &[Insight], m: &MatchData, short: bool) -> Value {
    list.iter()
        .map(|i| {
            let moments = i.moments.iter().filter_map(|x| Some((x, m.round(x.round)?.secs(x.tick))));
            let moments = if short {
                Value::from(moments.take(SHORT_MOMENTS).map(|(x, t)| format!("р{} на {t:.0} с: {}", x.round, x.label)).collect::<Vec<_>>().join("; "))
            } else {
                moments.map(|(x, t)| json!({"round": x.round, "t": num(t, 0), "what": x.label})).collect()
            };
            Obj::new()
                .set("kind", match i.severity {
                    Severity::Bad => "проблема",
                    Severity::Warn => "внимание",
                    Severity::Info => "заметка",
                    Severity::Good => "сильная сторона",
                })
                .set("area", i.area.label_ru())
                .set("title", i.title.as_str())
                .set("detail", i.detail.as_str())
                .opt("moments", (!i.moments.is_empty()).then_some(moments))
                .build()
        })
        .collect()
}

fn date(t: Option<i64>) -> Option<String> {
    Some(chrono::DateTime::from_timestamp(t?, 0)?.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
}

// ------------------------------------------------------------------ the two files

/// One match in full: metrics, situations and every round as a chronology.
pub fn match_text(m: &MatchData, a: &Analysis, p: Pid, time: Option<i64>) -> Result<String> {
    let d = Digest::of(m, a, p, time)?;
    let c = Ctx::new(m);
    let places = Places::learn(m);
    let story = Story { c: &c, a, p, places: &places };
    let my_team = m.players[p as usize].team;

    let mut table: Vec<_> = a.players.iter().filter(|r| r.basic.rounds > 0).collect();
    table.sort_by(|x, y| {
        let mine = |r: &&crate::analysis::PlayerReport| m.players[r.pid as usize].team == my_team;
        mine(y).cmp(&mine(x)).then(y.basic.rating.total_cmp(&x.basic.rating))
    });
    let players: Vec<Value> = table
        .into_iter()
        .map(|r| {
            let b = &r.basic;
            Obj::new()
                .set("name", story.who(r.pid))
                .set("team", if m.players[r.pid as usize].team == my_team { "my" } else { "enemy" })
                .set("kills", b.kills)
                .set("deaths", b.deaths)
                .set("assists", b.assists)
                .set("adr", num(b.adr, 0))
                .set("kast", num(b.kast, 0))
                .set("rating", num(b.rating, 2))
                .set("opening_kills", b.opening_kills)
                .set("opening_deaths", b.opening_deaths)
                .set("trade_kills", b.trade_kills)
                .build()
        })
        .collect();

    let mut read = how_to_read(Some(m));
    let reconnects: Vec<String> = m
        .rounds
        .iter()
        .flat_map(|r| m.events.kills.iter().filter(move |k| k.round == r.num && k.tick < r.freeze_end))
        .map(|k| format!("{} (раунд {})", story.who(k.victim), k.round))
        .collect();
    if !reconnects.is_empty() {
        read.push(format!("Переподключение до начала раунда игра засчитала как смерть: {}. Она есть в deaths таблицы players, но в rounds её нет, и на раунд она не повлияла.", reconnects.join(", ")));
    }

    let v = Obj::new()
        .set("format", "demolens: один матч, версия 3")
        .set("task", task(&d.nick, None, None))
        .set("how_to_read", read)
        .set(
            "match",
            Obj::new()
                .set("player", d.nick.as_str())
                .set("map", d.map.as_str())
                .opt("date", date(time))
                .set("result", d.result())
                .set("score_my_enemy", format!("{}:{}", d.score[0], d.score[1]))
                .opt("started_as", d.facts.first().map(|f| f.side.label()))
                .set("rounds", m.rounds.len())
                .build(),
        )
        .set("players", players)
        .set("metrics", metrics::table(&d.pool, &d.others, None, None))
        .set("situations", d.situations_json(None))
        .set("by_map_side", d.sides_json(None))
        .set("duels_by", d.duels_json(None))
        .set("grenades", d.grenades_json(None))
        .set("weapons", d.weapons_json())
        .set("places", d.places_json(12))
        .set("usual_positions", d.setups_json())
        .set("findings", d.findings[0].clone())
        .set("rounds", d.facts.iter().filter_map(|f| story.round(f)).collect::<Vec<_>>())
        .build();
    Ok(print(&v))
}

/// How many of the latest matches make up the "recent" column.
const RECENT: usize = 5;

fn pooled<'a>(mut it: impl Iterator<Item = &'a Digest>) -> Option<Digest> {
    let mut sum = it.next()?.clone();
    for d in it {
        sum.merge(d);
    }
    Some(sum)
}

fn period(list: &[Digest]) -> Obj {
    let count = |w: Option<bool>| list.iter().filter(|d| d.won() == w).count();
    Obj::new()
        .set("matches", list.len())
        .set("won", count(Some(true)))
        .set("lost", count(Some(false)))
        .opt("from", date(list.first().and_then(|d| d.time)))
        .opt("to", date(list.last().and_then(|d| d.time)))
}

/// The same player in the first, second, third and later matches of one sitting.
fn by_session(list: &[Digest]) -> Option<Value> {
    const LATE: u32 = 4;
    let rows: Vec<Value> = (1..=LATE)
        .filter_map(|n| {
            let l: Vec<&Digest> = list.iter().filter(|d| d.nth.is_some_and(|x| x.min(LATE) == n)).collect();
            let sum = pooled(l.iter().copied())?;
            let count = |w: bool| l.iter().filter(|d| d.won() == Some(w)).count();
            let mut o = Obj::new().set("match_of_session", if n == LATE { format!("{n}-й и дальше") } else { format!("{n}-й") }).set("matches", l.len()).set("won", count(true)).set("lost", count(false));
            for key in ["rating", "adr", "kast", "duels_won", "reaction"] {
                o = o.opt(key, sum.pool.get(key).map(|v| num(v, if key == "rating" { 2 } else { 0 })));
            }
            Some(o.build())
        })
        .collect();
    (rows.len() > 1).then(|| Value::from(rows))
}

/// Several matches pooled. `list` goes from the oldest to the newest. With `since`, the file is about the
/// matches from that moment on, and the earlier ones stand next to them as "before".
pub fn series_text(list: &[Digest], since: Option<i64>) -> Result<String> {
    let (old, list) = list.split_at(since.map_or(0, |s| list.partition_point(|d| d.time.is_some_and(|t| t < s))));
    let day = date(since);
    if let Some(day) = &day {
        if list.is_empty() {
            bail!("с {day} разобранных матчей нет");
        }
        if old.is_empty() {
            bail!("до {day} разобранных матчей нет, сравнивать не с чем: возьми больше матчей или дату позже");
        }
    }
    let Some(all) = pooled(list.iter()) else { bail!("нет разобранных матчей для выгрузки") };
    let before = pooled(old.iter());
    let before = before.as_ref();
    let recent = if before.is_none() && list.len() > RECENT { pooled(list[list.len() - RECENT..].iter()) } else { None };

    let mut maps: BTreeMap<&str, Vec<&Digest>> = BTreeMap::new();
    for d in list {
        maps.entry(&d.map).or_default().push(d);
    }
    let by_map: Vec<Value> = maps
        .into_iter()
        .map(|(map, l)| {
            let sum = pooled(l.iter().copied()).expect("not empty");
            let count = |w: bool| l.iter().filter(|d| d.won() == Some(w)).count();
            let mut o = Obj::new().set("map", map).set("matches", l.len()).set("won", count(true)).set("lost", count(false));
            for key in ["rating", "adr", "kast", "duels_won", "opening_duels_won", "deaths_alone_untraded"] {
                o = o.opt(key, sum.pool.get(key).map(|v| num(v, if key == "rating" { 2 } else { 0 })));
            }
            o.build()
        })
        .collect();

    let matches: Vec<Value> = list
        .iter()
        .rev()
        .map(|d| {
            Obj::new()
                .opt("date", date(d.time))
                .set("map", d.map.as_str())
                .opt("match_of_session", d.nth)
                .set("result", d.result())
                .set("score_my_enemy", format!("{}:{}", d.score[0], d.score[1]))
                .set("kills_deaths_assists", format!("{}/{}/{}", d.kda[0], d.kda[1], d.kda[2]))
                .set("rating", num(d.pool.get("rating").unwrap_or(f32::NAN), 2))
                .set("adr", num(d.pool.get("adr").unwrap_or(f32::NAN), 0))
                .set("kast", num(d.pool.get("kast").unwrap_or(f32::NAN), 0))
                .set("opening_kills_deaths", format!("{}/{}", d.opening[0], d.opening[1]))
                .set("findings", d.findings[1].clone())
                .set("lost_rounds", d.lost_rounds.clone())
                .build()
        })
        .collect();

    let mut read = how_to_read(None);
    if recent.is_some() {
        read.push(format!("recent в metrics — то же значение за последние матчи ({RECENT}): видно, становится лучше или хуже."));
    }
    if let Some(day) = &day {
        read.push(format!("before во всех таблицах — те же цифры me за матчи до {day} (сколько их и какие — в summary.before), change — сравнение с ними по тем же правилам, что и verdict. before_n, before_rounds, before_decided — объём тех данных. Раздел matches_newest_first — только матчи с {day}."));
    }
    let sessions = by_session(list);
    if sessions.is_some() {
        read.push(format!("match_of_session — какой это матч подряд за один присест: между началами соседних матчей меньше {} ч, неразобранные матчи тоже считаются. by_session_order складывает матчи по этому номеру. Матчей в строке мало, и карты в них разные: это повод проверить усталость, а не доказательство.", SESSION_GAP / 3600));
    }
    let v = Obj::new()
        .set("format", "demolens: серия матчей, версия 3")
        .set("task", task(&all.nick, Some(list.len()), day.as_deref()))
        .set("how_to_read", read)
        .set("summary", period(list).set("player", all.nick.as_str()).opt("before", before.map(|_| period(old).build())).build())
        .set("metrics", metrics::table(&all.pool, &all.others, recent.as_ref().map(|r| &r.pool), before.map(|b| &b.pool)))
        .set("situations", all.situations_json(before))
        .set("by_map", by_map)
        .set("by_map_side", all.sides_json(before))
        .opt("by_session_order", sessions)
        .set("duels_by", all.duels_json(before))
        .set("grenades", all.grenades_json(before))
        .set("weapons", all.weapons_json())
        .set("places", all.places_json(8))
        .set("usual_positions", all.setups_json())
        .set("matches_newest_first", matches)
        .build();
    Ok(print(&v))
}

// ------------------------------------------------------------------ from the library

/// Matches that start closer than this belong to one sitting.
const SESSION_GAP: i64 = 4 * 3600;

/// The number of each match within its sitting; `times` are sorted starts.
fn session_order(times: &[i64]) -> Vec<u32> {
    let mut out: Vec<u32> = vec![];
    for (i, t) in times.iter().enumerate() {
        out.push(if i > 0 && t - times[i - 1] < SESSION_GAP { out[i - 1] + 1 } else { 1 });
    }
    out
}

#[derive(Debug, Clone)]
pub struct PickedMatch {
    pub key: String,
    pub time: Option<i64>,
    /// Which match in a row it was, see `Digest::nth`.
    pub nth: Option<u32>,
}

/// Parsed matches of one player, oldest first.
pub struct Picked {
    pub nick: String,
    pub matches: Vec<PickedMatch>,
}

impl Picked {
    /// Where the matches can be split into before and after: the start of every sitting but the first,
    /// the latest first, with the number of matches from there on.
    pub fn sittings(&self) -> Vec<(i64, usize)> {
        let times: Vec<i64> = self.matches.iter().filter_map(|m| m.time).collect();
        let order = session_order(&times);
        (1..times.len()).rev().filter(|&i| order[i] == 1).map(|i| (times[i], times.len() - i)).collect()
    }
}

/// Whose matches to export and which: the given nick, else the configured one, else the most frequent
/// focus player; optionally one map and only the `last` newest matches.
pub fn pick(lib: &Library, cfg: &Config, nick: Option<&str>, map: Option<&str>, last: Option<usize>) -> Option<Picked> {
    let done: Vec<_> = lib.entries.iter().filter(|e| e.stage == Stage::Done && map.is_none_or(|m| e.map() == Some(m))).collect();
    let in_summary = |e: &Entry, n: &str| e.summary.as_ref().is_some_and(|s| s.line(n).is_some());
    let played = |n: &str| done.iter().filter(|e| in_summary(e, n)).count();
    let nick = nick.map(String::from).or_else(|| (!cfg.nick.is_empty() && played(&cfg.nick) > 0).then(|| cfg.nick.clone())).or_else(|| {
        let mut n: BTreeMap<&str, usize> = BTreeMap::new();
        for f in done.iter().filter_map(|e| e.focus.as_deref()) {
            *n.entry(f).or_default() += 1;
        }
        n.into_iter().max_by_key(|x| x.1).map(|x| x.0.to_string())
    })?;
    // the evening is counted over everything the player played, on any map and with or without a demo
    let mut all: Vec<i64> = lib
        .entries
        .iter()
        .filter(|e| in_summary(e, &nick) || e.faceit.as_ref().is_some_and(|f| f.score_for(&nick).is_some()))
        .filter_map(|e| e.played_at())
        .collect();
    all.sort();
    all.dedup();
    let order = session_order(&all);
    let nth = |t: i64| all.binary_search(&t).ok().map(|i| order[i]);

    let mut v: Vec<(i64, String, Option<i64>)> = done.iter().filter(|e| in_summary(e, &nick)).map(|e| (e.time(), e.key.clone(), e.played_at())).collect();
    v.sort();
    let skip = v.len().saturating_sub(last.unwrap_or(usize::MAX));
    let matches: Vec<PickedMatch> = v.into_iter().skip(skip).map(|(_, key, time)| PickedMatch { key, time, nth: time.and_then(nth) }).collect();
    (!matches.is_empty()).then_some(Picked { nick, matches })
}

/// "2026-12-12" or "2026-12-12 18:30", local time.
pub fn parse_since(s: &str) -> Result<i64> {
    let s = s.trim();
    let t = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M")
        .or_else(|_| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").map(|d| d.and_time(chrono::NaiveTime::MIN)))
        .ok()
        .with_context(|| format!("'{s}' — не дата: нужно 2026-12-31 или \"2026-12-31 18:30\""))?;
    Ok(t.and_local_timezone(chrono::Local).earliest().context("такого времени не было: перевод часов")?.timestamp())
}

/// Load the picked matches one by one (each is large in memory) and pool them, see `series_text`.
/// Returns the text, the number of matches the file is about and the matches that could not be used.
pub fn series_from_library(paths: &Paths, picked: &Picked, since: Option<i64>, progress: &dyn Fn(usize)) -> Result<(String, usize, Vec<String>)> {
    let mut list = vec![];
    let mut failed = vec![];
    for (i, x) in picked.matches.iter().enumerate() {
        progress(i);
        if since.is_some() && x.time.is_none() {
            failed.push(format!("{}: неизвестно, когда сыгран", x.key));
            continue;
        }
        let one = crate::pipeline::load(paths, &x.key).and_then(|(m, a)| {
            let p = m.pid_by_name(&picked.nick).context("игрока нет в матче")?;
            Digest::of(&m, &a, p, x.time)
        });
        match one {
            Ok(d) => list.push(Digest { nth: x.nth, ..d }),
            Err(e) => failed.push(format!("{}: {e:#}", x.key)),
        }
    }
    if list.is_empty() {
        bail!("ни один матч не прочитался: {}", failed.join("; "));
    }
    let n = list.iter().filter(|d| since.is_none_or(|s| d.time.is_some_and(|t| t >= s))).count();
    Ok((series_text(&list, since)?, n, failed))
}

fn file_time(t: Option<i64>) -> Option<String> {
    Some(chrono::DateTime::from_timestamp(t?, 0)?.with_timezone(&chrono::Local).format("%Y-%m-%d_%H-%M").to_string())
}

pub fn match_file_name(m: &MatchData, nick: &str, time: Option<i64>) -> String {
    let day = file_time(time).map(|d| format!("_{d}")).unwrap_or_default();
    format!("demolens_{}{day}_{}.json", sanitize(&m.meta.map), sanitize(nick))
}

pub fn series_file_name(nick: &str, map: Option<&str>, n: usize, since: Option<i64>) -> String {
    let map = map.map(|m| format!("_{}", sanitize(m))).unwrap_or_default();
    let since = file_time(since).map(|d| format!("_since_{d}")).unwrap_or_default();
    format!("demolens_series_{n}{map}{since}_{}.json", sanitize(nick))
}

/// Save into the exports folder of the data directory.
pub fn save(paths: &Paths, name: &str, text: &str) -> Result<PathBuf> {
    let path = paths.exports().join(name);
    write_atomic(&path, text.as_bytes())?;
    Ok(path)
}

/// Rough size for a chat: Russian text and JSON come to about 3 characters per token.
pub fn tokens(text: &str) -> usize {
    text.chars().count() / 3
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;

    #[test]
    fn a_sitting_lasts_while_matches_follow_each_other() {
        assert_eq!(session_order(&[]), Vec::<u32>::new());
        // across midnight the evening goes on; the next day starts anew
        assert_eq!(session_order(&[0, HOUR, 2 * HOUR, 20 * HOUR, 21 * HOUR]), [1, 2, 3, 1, 2]);
        assert_eq!(session_order(&[0, SESSION_GAP - 1, 2 * SESSION_GAP]), [1, 2, 1]);
    }

    #[test]
    fn periods_split_at_the_start_of_a_sitting() {
        let at = |t: Option<i64>| PickedMatch { key: "k".into(), time: t, nth: None };
        let p = Picked { nick: "x".into(), matches: vec![at(None), at(Some(0)), at(Some(HOUR)), at(Some(20 * HOUR)), at(Some(21 * HOUR)), at(Some(50 * HOUR))] };
        assert_eq!(p.sittings(), [(50 * HOUR, 1), (20 * HOUR, 3)]);
        assert!(Picked { nick: "x".into(), matches: vec![at(Some(0))] }.sittings().is_empty());
    }

    #[test]
    fn dates_are_local_days_or_minutes() {
        let (day, evening) = (parse_since("2026-12-12").unwrap(), parse_since(" 2026-12-12 18:30 ").unwrap());
        assert_eq!(evening - day, 18 * HOUR + 1800);
        assert_eq!(date(Some(evening)).unwrap(), "2026-12-12 18:30");
        assert!(parse_since("12.12.2026").is_err());
    }

    #[test]
    fn rifle_duels_split_by_distance_and_stop() {
        let mut d = Duel {
            round: 1,
            player: 0,
            enemy: 1,
            contact_tick: 0,
            first_event_tick: 0,
            end_tick: 0,
            contact_from_spotting: true,
            outcome: Outcome::Won,
            saw_first: None,
            distance: 700.0,
            weapon: "AK-47".into(),
            enemy_weapon: "AK-47".into(),
            xhair: None,
            xhair_yaw: None,
            xhair_pitch: None,
            reaction_ms: None,
            ttd_ms: None,
            ttk_ms: None,
            flick_deg: None,
            flick_peak: None,
            corrections: 0,
            err_at_shot: None,
            shots: 1,
            hits: 1,
            head_hits: 0,
            damage: 100,
            speed_at_contact: 0.0,
            enemy_speed_at_contact: 0.0,
            speed_at_first_shot: None,
            first_shot_accurate: Some(false),
            role: Role::Peeker,
            flashed: false,
            enemy_hp_at_contact: 100,
            hp_at_contact: 100,
            team_flash: None,
            enemy_blind_secs: 0.0,
            mate: None,
        };
        let crossed = |d: &Duel| splits(d).into_iter().filter(|x| x.0 >= 11).map(|x| x.2).collect::<Vec<_>>();
        assert_eq!(crossed(&d), ["500–1000, в движении", "пикал, в движении"]);
        d.distance = 300.0;
        d.first_shot_accurate = Some(true);
        assert_eq!(crossed(&d), ["до 500 юнитов, с места"]);
        d.first_shot_accurate = None;
        assert!(crossed(&d).is_empty());
        (d.first_shot_accurate, d.weapon) = (Some(true), "Glock-18".into());
        assert!(crossed(&d).is_empty());
        assert!(splits(&d).iter().all(|x| (x.0 as usize) < SPLITS.len()));
    }
}
