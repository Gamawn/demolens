//! What happened in every round, from the player's point of view: the facts that decide rounds
//! (economy, first kill, numbers, bomb) and a chronology with place names instead of coordinates.

use super::json::{Obj, num};
use super::{grenades, noise};
use crate::analysis::basic::TRADE_SECS;
use crate::analysis::duels::{Duel, Outcome, blinded_at};
use crate::analysis::economy::{Buy, is_pistol_round};
use crate::analysis::{Analysis, Ctx, weapons};
use crate::demo::model::*;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};

/// Round facts for one player.
#[derive(Debug, Clone)]
pub struct Facts {
    pub num: u16,
    pub side: Side,
    /// None if the demo does not say who won.
    pub won: Option<bool>,
    pub buy: Buy,
    pub team_buy: Buy,
    pub enemy_buy: Buy,
    pub equip: u16,
    pub money_left: u16,
    pub team_equip: f32,
    pub enemy_equip: f32,
    pub kills: u16,
    pub damage: u32,
    pub damage_taken: u32,
    /// Kills of an enemy who had just killed a teammate.
    pub trades: u16,
    /// Grenades that went off, and their damage to enemies.
    pub thrown: u16,
    pub grenade_damage: u32,
    pub death_tick: Option<i32>,
    /// Died in the first `EARLY_SECS` of the round.
    pub early_death: bool,
    /// Price of the grenades still carried at death.
    pub unused_value: Option<u32>,
    /// First enemy-inflicted death of the round: (it was an enemy who died, killer is me, victim is me).
    pub opening: Option<(bool, bool, bool)>,
    pub died_first_of_team: bool,
    pub plant: Option<i32>,
    /// Own players alive minus enemies alive when the bomb was planted.
    pub plant_lead: Option<i32>,
    /// Largest lead and largest deficit in players alive before the round was over.
    pub best_lead: i32,
    pub worst_lead: i32,
}

pub const EARLY_SECS: f32 = 30.0;

impl Facts {
    /// The round's share of the HLTV 1.0 rating: the same formula as in `analysis::basic`, which is
    /// linear over rounds.
    pub fn rating(&self) -> f64 {
        let k = self.kills.min(5) as f64;
        (k / 0.679 + 0.7 * self.death_tick.is_none() as u8 as f64 / 0.317 + k * k / 1.277) / 2.7
    }
    /// The player had something to lose: a full or a force buy.
    fn armed(&self) -> bool {
        matches!(self.buy, Buy::Full | Buy::Force)
    }
}

/// Kill number `i` of the round avenges a teammate killed in the last `TRADE_SECS`.
fn is_trade(c: &Ctx, kills: &[&Kill], i: usize) -> bool {
    let k = kills[i];
    let window = (TRADE_SECS * TICKRATE) as i32;
    k.attacker.is_some_and(|a| kills[..i].iter().any(|e| e.attacker == Some(k.victim) && k.tick - e.tick <= window && c.teammates(e.victim, a, k.round)))
}

fn mean_equip(r: &Round, side: Side) -> f32 {
    let v: Vec<f32> = r.sides.iter().zip(&r.equip).filter(|(s, _)| **s == Some(side)).map(|(_, &e)| e as f32).collect();
    v.iter().sum::<f32>() / v.len().max(1) as f32
}

pub fn facts(c: &Ctx, p: Pid) -> Vec<Facts> {
    let m = c.m;
    let mut out = vec![];
    for r in &m.rounds {
        let Some(side) = r.sides.get(p as usize).copied().flatten() else { continue };
        let kills: Vec<&Kill> = m.kills_of(r).collect();
        let pistol = is_pistol_round(r.num);
        let (team_equip, enemy_equip) = (mean_equip(r, side), mean_equip(r, side.other()));
        let equip = r.equip.get(p as usize).copied().unwrap_or(0);

        let count = |s: Side| r.sides.iter().filter(|x| **x == Some(s)).count() as i32;
        let (mut mine, mut theirs) = (count(side), count(side.other()));
        let (mut best, mut worst) = (mine - theirs, mine - theirs);
        let plant = m.events.bomb.iter().find(|b| b.round == r.num && b.action == BombAction::Planted && b.tick <= r.end).map(|b| b.tick);
        let mut plant_lead = plant.map(|_| mine - theirs);
        for k in kills.iter().filter(|k| k.tick <= r.end) {
            if r.sides[k.victim as usize] == Some(side) { mine -= 1 } else { theirs -= 1 }
            best = best.max(mine - theirs);
            worst = worst.min(mine - theirs);
            if plant.is_some_and(|t| k.tick < t) {
                plant_lead = Some(mine - theirs);
            }
        }
        let death = kills.iter().find(|k| k.victim == p);
        let went_off: Vec<&UtilEvent> = m.events.utility.iter().filter(|e| e.round == r.num && e.thrower == Some(p) && e.phase == UtilPhase::Detonate).collect();
        let dmg = |f: &dyn Fn(&Hurt) -> bool| m.events.hurts.iter().filter(|h| h.round == r.num && f(h)).map(|h| h.dmg.max(0) as u32).sum::<u32>();
        out.push(Facts {
            num: r.num,
            side,
            won: r.winner.map(|w| w == side),
            buy: Buy::of(equip as f32, pistol),
            team_buy: Buy::of(team_equip, pistol),
            enemy_buy: Buy::of(enemy_equip, pistol),
            equip,
            money_left: r.money.get(p as usize).copied().unwrap_or(0),
            team_equip,
            enemy_equip,
            kills: kills.iter().filter(|k| k.attacker == Some(p) && c.enemies(p, k.victim, r.num)).count() as u16,
            damage: dmg(&|h| h.attacker == Some(p) && c.enemies(p, h.victim, r.num)),
            damage_taken: dmg(&|h| h.victim == p),
            trades: (0..kills.len()).filter(|&i| kills[i].attacker == Some(p) && c.enemies(p, kills[i].victim, r.num) && is_trade(c, &kills, i)).count() as u16,
            thrown: went_off.len() as u16,
            grenade_damage: went_off.iter().map(|e| grenades::dealt(c, p, e).0).sum(),
            death_tick: death.map(|k| k.tick),
            early_death: death.is_some_and(|k| k.tick <= r.end && r.secs(k.tick) <= EARLY_SECS),
            unused_value: death.map(|k| k.victim_inventory.iter().filter(|i| weapons::is_grenade_item(i)).map(|i| weapons::info(i).price as u32).sum()),
            // the same rule as Basic::opening_*: the first death of the round, if an enemy did it
            opening: kills.first().filter(|k| k.attacker.is_some_and(|a| c.enemies(a, k.victim, r.num))).map(|k| {
                (r.sides[k.victim as usize] != Some(side), k.attacker == Some(p), k.victim == p)
            }),
            died_first_of_team: kills.iter().find(|k| r.sides[k.victim as usize] == Some(side)).is_some_and(|k| k.victim == p),
            plant,
            plant_lead,
            best_lead: best,
            worst_lead: worst,
        });
    }
    out
}

/// Place names for arbitrary points (a grenade landing), learned from where players walked.
pub struct Places(pub(super) HashMap<(i32, i32, i32), u16>);

const CELL: f32 = 128.0;

impl Places {
    pub fn learn(m: &MatchData) -> Places {
        let mut count: HashMap<(i32, i32, i32), BTreeMap<u16, u32>> = HashMap::new();
        for t in &m.timeline.tracks {
            for f in (0..t.len()).step_by(16) {
                let v = t.pos(f);
                if t.alive(f) && v.is_valid() && !m.string(t.place[f]).is_empty() {
                    let key = ((v.x / CELL).floor() as i32, (v.y / CELL).floor() as i32, (v.z / CELL).floor() as i32);
                    *count.entry(key).or_default().entry(t.place[f]).or_default() += 1;
                }
            }
        }
        Places(count.into_iter().filter_map(|(k, v)| Some((k, v.into_iter().max_by_key(|x| (x.1, x.0))?.0))).collect())
    }

    pub fn at<'a>(&self, m: &'a MatchData, v: Vec3) -> Option<&'a str> {
        if !v.is_valid() {
            return None;
        }
        let mid = |c: i32| (c as f32 + 0.5) * CELL;
        self.0
            .iter()
            .map(|(k, &place)| (Vec3::new(mid(k.0), mid(k.1), mid(k.2)).dist(&v), *k, place))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .filter(|b| b.0 < 700.0)
            .map(|b| m.string(b.2))
    }
}

/// Everything the chronology needs about one match.
pub struct Story<'a> {
    pub c: &'a Ctx<'a>,
    pub a: &'a Analysis,
    pub p: Pid,
    pub places: &'a Places,
}

fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

impl Story<'_> {
    /// Names as the model sees them: the player is always "me".
    pub fn who(&self, q: Pid) -> String {
        if q == self.p { "me".into() } else { self.c.m.players.get(q as usize).map(|x| x.name.clone()).unwrap_or_else(|| "?".into()) }
    }

    pub fn place(&self, q: Pid, tick: i32) -> Option<String> {
        let f = self.c.frame(tick)?;
        non_empty(self.c.m.string(*self.c.track(q).place.get(f)?))
    }

    /// The gun carried longest in the round: what the player actually fought with.
    fn main_gun(&self, r: &Round, until: i32) -> Option<String> {
        let t = self.c.track(self.p);
        let mut held: BTreeMap<u16, u32> = BTreeMap::new();
        for f in self.c.tl.frame_range(r.freeze_end, until) {
            *held.entry(t.weapon[f]).or_default() += 1;
        }
        held.into_iter()
            .filter(|(w, _)| weapons::info(self.c.m.string(*w)).class.is_gun())
            // a rifle on the back beats the pistol in the hands
            .max_by_key(|(w, n)| (weapons::info(self.c.m.string(*w)).class != weapons::Class::Pistol, *n))
            .map(|(w, _)| weapons::display(self.c.m.string(w)))
    }

    /// "0 TSpawn > 8 TRamp > 21 Middle": when each place was entered; stays under a second are skipped.
    fn route(&self, r: &Round, until: i32) -> String {
        let t = self.c.track(self.p);
        let mut stays: Vec<(i32, u16)> = vec![];
        for f in self.c.tl.frame_range(r.freeze_end, until) {
            if self.c.m.string(t.place[f]).is_empty() {
                continue;
            }
            if stays.last().is_none_or(|s| s.1 != t.place[f]) {
                stays.push((self.c.tl.ticks[f], t.place[f]));
            }
        }
        let mut kept: Vec<(i32, u16)> = vec![];
        for (i, s) in stays.iter().enumerate() {
            let leave = stays.get(i + 1).map(|n| n.0).unwrap_or(until);
            if (leave - s.0) as f32 >= TICKRATE && kept.last().is_none_or(|k| k.1 != s.1) {
                kept.push(*s);
            }
        }
        kept.iter().map(|(tick, w)| format!("{:.0} {}", r.secs(*tick), self.c.m.string(*w))).collect::<Vec<_>>().join(" > ")
    }

    /// Living teammates at frame `f`, the nearest first: {"name": "Middle, 420"}.
    fn mates(&self, r: &Round, f: usize) -> Map<String, Value> {
        self.c
            .mates(self.p, r.num, f)
            .into_iter()
            .map(|(q, dist)| {
                let place = self.c.m.string(self.c.track(q).place[f]);
                (self.who(q), Value::from(if place.is_empty() { format!("{dist:.0}") } else { format!("{place}, {dist:.0}") }))
            })
            .collect()
    }

    /// Who is alive and where, by team.
    fn positions(&self, r: &Round, tick: i32, why: &str) -> Option<Value> {
        let f = self.c.frame(tick)?;
        let side = r.sides[self.p as usize]?;
        let place = |q: Pid| Value::from(self.c.m.string(self.c.track(q).place[f]));
        // after his death the player stays where he fell: distances to him mean nothing
        let mine = if self.c.alive(self.p, f) {
            let mut o = Map::new();
            o.insert(self.who(self.p), place(self.p));
            o.extend(self.mates(r, f));
            o
        } else {
            self.alive_of(r, side, f).map(|q| (self.who(q), place(q))).collect()
        };
        let enemies: Map<String, Value> = self.alive_of(r, side.other(), f).map(|q| (self.who(q), place(q))).collect();
        Some(Obj::new().set("t", num(r.secs(tick), 1)).set("type", "positions").set("when", why).set("my_team", mine).set("enemies", enemies).build())
    }

    fn alive_of<'b>(&'b self, r: &'b Round, side: Side, f: usize) -> impl Iterator<Item = Pid> + 'b {
        (0..self.c.n as Pid).filter(move |&q| r.sides[q as usize] == Some(side) && self.c.alive(q, f))
    }

    fn duel(&self, r: &Round, d: &Duel) -> Value {
        let seen = d.contact_from_spotting;
        Obj::new()
            .set("t", num(r.secs(d.contact_tick), 1))
            .set("type", "duel")
            .set("vs", self.who(d.enemy))
            .set("result", match d.outcome {
                Outcome::Won => "won",
                Outcome::Lost => "lost",
                Outcome::Draw => "draw",
            })
            .set("my_weapon", weapons::display(&d.weapon))
            .set("enemy_weapon", weapons::display(&d.enemy_weapon))
            .opt("my_place", self.place(self.p, d.contact_tick))
            .opt("enemy_place", self.place(d.enemy, d.contact_tick))
            .set("distance", num(d.distance, 0))
            .opt("saw_first", d.saw_first.map(|s| if s { "me" } else { "enemy" }))
            .set("role", d.role.label_ru())
            .opt("crosshair_error", d.xhair.filter(|_| seen).map(|x| num(x, 0)))
            .opt("reaction_ms", d.reaction_ms.filter(|_| seen).map(|x| num(x, 0)))
            .opt("shot_accurate", d.first_shot_accurate)
            .set("shots", d.shots)
            .set("hits", d.hits)
            .set("damage", d.damage)
            .set("my_hp", d.hp_at_contact)
            .set("enemy_hp", d.enemy_hp_at_contact)
            .flag("i_was_flashed", d.flashed)
            .opt("enemy_blind_s", (d.enemy_blind_secs > 0.5).then(|| num(d.enemy_blind_secs, 1)))
            .opt("team_flash", d.team_flash.map(|f| json!({"by": self.who(f.by), "popped_s_before": num(f.secs_before, 1)})))
            .set("mates", self.c.frame(d.contact_tick).map(|f| self.mates(r, f)).unwrap_or_default())
            .build()
    }

    /// A grenade of the player's team: who, from where to where, when it was thrown and when it went off.
    fn grenade(&self, r: &Round, e: &UtilEvent, by: Pid) -> (i32, Value) {
        let m = self.c.m;
        // the throw that ended in this detonation
        let path = m
            .grenades
            .iter()
            .filter(|g| g.thrower == Some(by) && g.kind == e.kind && g.round == r.num && g.start_tick <= e.tick)
            .min_by_key(|g| (g.end_tick - e.tick).abs())
            .filter(|g| g.start_tick >= e.tick - 10 * 64 && g.to().dist(&e.pos) < 400.0);
        let tick = path.map(|g| g.start_tick).unwrap_or(e.tick);
        let mut o = Obj::new()
            .set("t", num(r.secs(tick), 1))
            .set("type", if by == self.p { "my_grenade" } else { "mate_grenade" })
            .opt("by", (by != self.p).then(|| self.who(by)))
            .set("kind", e.kind.label_ru())
            .set("went_off", num(r.secs(e.tick), 1))
            .opt("from", path.and_then(|g| self.place(by, g.start_tick)))
            .opt("landed", self.places.at(m, e.pos));
        match e.kind {
            GrenadeKind::Flash => {
                let fr = self.a.player(by).and_then(|x| x.utility.flashes_detail.iter().find(|x| x.tick == e.tick));
                if let Some(fr) = fr {
                    o = o
                        .set("enemies_blinded", fr.enemies)
                        .set("enemy_blind_s", num(fr.enemy_secs, 1))
                        .opt("team_blind_s", (fr.team_secs >= 0.5).then(|| num(fr.team_secs, 1)))
                        .opt("self_blind_s", (fr.self_secs >= 0.5).then(|| num(fr.self_secs, 1)))
                        .flag("led_to_kill", fr.led_to_kill);
                }
            }
            GrenadeKind::He | GrenadeKind::Molotov => {
                let (x, y) = grenades::dealt(self.c, by, e);
                o = o.set("damage", x).opt("team_damage", (y > 0).then_some(y));
            }
            _ => {}
        }
        (tick, o.build())
    }

    fn my_death(&self, k: &Kill) -> Option<Value> {
        let rep = self.a.player(self.p)?;
        let d = rep.positioning.deaths.iter().find(|d| d.tick == k.tick)?;
        let unused: Vec<String> = k.victim_inventory.iter().filter(|i| weapons::is_grenade_item(i)).map(|i| weapons::display(i)).collect();
        Some(
            Obj::new()
                .opt("nearest_mate_distance", d.teammate_dist.map(|x| num(x, 0)))
                .set("traded", d.traded)
                .flag("first_of_team", d.first_of_team)
                .flag("killer_was_behind_or_aside", d.from_behind)
                .flag("i_was_flashed", blinded_at(self.c, self.p, k.tick) > 0.3)
                .opt("in_hands", k.victim_weapon.as_deref().map(weapons::display))
                .opt("unused_grenades", (!unused.is_empty()).then(|| json!(unused)))
                .build(),
        )
    }

    /// One round: the header with the facts and the events in order of time.
    pub fn round(&self, f: &Facts) -> Option<Value> {
        let m = self.c.m;
        let r = m.round(f.num)?;
        let p = self.p;
        let until = f.death_tick.unwrap_or(r.end).min(r.end);
        let mut ev: Vec<(i32, Value)> = vec![];

        // kills of both teams, with the numbers alive after each
        let count = |s: Side| r.sides.iter().filter(|x| **x == Some(s)).count() as i32;
        let (mut mine, mut theirs) = (count(f.side), count(f.side.other()));
        let kills: Vec<&Kill> = m.kills_of(r).collect();
        for (i, k) in kills.iter().enumerate() {
            let victim_mine = r.sides[k.victim as usize] == Some(f.side);
            if victim_mine { mine -= 1 } else { theirs -= 1 }
            let trade = is_trade(self.c, &kills, i);
            let teamkill = k.attacker.is_some_and(|a| a != k.victim && self.c.teammates(a, k.victim, r.num));
            ev.push((
                k.tick,
                Obj::new()
                    .set("t", num(r.secs(k.tick), 1))
                    .set("type", "kill")
                    .set("killer", k.attacker.map(|a| self.who(a)).unwrap_or_else(|| "мир (падение, бомба)".into()))
                    .set("victim", self.who(k.victim))
                    .set("victim_team", if victim_mine { "my" } else { "enemy" })
                    .set("weapon", weapons::display(&k.weapon))
                    .opt("killer_place", k.attacker.and_then(|a| self.place(a, k.tick)))
                    .opt("victim_place", self.place(k.victim, k.tick - 1))
                    .set("alive_my_vs_enemy", format!("{mine}v{theirs}"))
                    .flag("headshot", k.headshot)
                    .flag("first_kill_of_round", i == 0 && k.attacker.is_some_and(|a| self.c.enemies(a, k.victim, r.num)))
                    .flag("trade", trade)
                    .flag("through_smoke", k.thrusmoke)
                    .flag("wallbang", k.penetrated)
                    .flag("team_kill", teamkill)
                    .flag("after_round_end", k.tick > r.end)
                    .opt("assist", k.assister.map(|a| self.who(a)))
                    .opt("my_death", (k.victim == p).then(|| self.my_death(k)).flatten())
                    .build(),
            ));
        }
        for d in self.a.duels_of(p).filter(|d| d.round == r.num) {
            ev.push((d.contact_tick, self.duel(r, d)));
        }
        for e in m.events.utility.iter().filter(|e| e.round == r.num && e.phase == UtilPhase::Detonate) {
            // what teammates throw once the round is decided helps nobody to judge it
            if let Some(by) = e.thrower.filter(|&q| q == p || self.c.teammates(p, q, r.num) && e.tick <= r.end) {
                ev.push(self.grenade(r, e, by));
            }
        }
        for b in m.events.blinds.iter().filter(|b| b.round == r.num && b.victim == p && b.attacker != Some(p) && b.duration >= 0.7 && b.tick <= until) {
            let by_mate = b.attacker.is_some_and(|a| self.c.teammates(a, p, r.num));
            ev.push((b.tick, Obj::new().set("t", num(r.secs(b.tick), 1)).set("type", "i_was_flashed").opt("by", b.attacker.map(|a| self.who(a))).flag("by_teammate", by_mate).set("seconds", num(b.duration, 1)).build()));
        }
        // grenade and fire damage taken, one line per source
        let mut burned: BTreeMap<(Option<Pid>, String), (i32, u32)> = BTreeMap::new();
        for h in m.events.hurts.iter().filter(|h| h.round == r.num && h.victim == p && !weapons::info(&h.weapon).class.is_gun()) {
            let e = burned.entry((h.attacker, weapons::display(&h.weapon))).or_insert((h.tick, 0));
            e.1 += h.dmg.max(0) as u32;
        }
        for ((by, what), (tick, dmg)) in burned.into_iter().filter(|x| x.1.1 >= 5) {
            ev.push((tick, Obj::new().set("t", num(r.secs(tick), 1)).set("type", "damage_to_me").set("from", what).opt("by", by.map(|a| self.who(a))).set("damage", dmg).build()));
        }
        for b in m.events.bomb.iter().filter(|b| b.round == r.num) {
            let what = match b.action {
                BombAction::Planted => "bomb_planted",
                BombAction::Defused => "bomb_defused",
                BombAction::Exploded => "bomb_exploded",
                _ => continue,
            };
            let place = b.player.filter(|_| b.action == BombAction::Planted).and_then(|q| self.place(q, b.tick));
            ev.push((b.tick, Obj::new().set("t", num(r.secs(b.tick), 1)).set("type", what).opt("by", b.player.map(|q| self.who(q))).opt("place", place).flag("after_round_end", b.tick > r.end).build()));
        }
        // where everybody was: the setup, the plant, the moment of the player's death
        let setup = r.freeze_end + 20 * 64;
        if setup < r.end {
            ev.extend(self.positions(r, setup, "20-я секунда").map(|v| (setup, v)));
        }
        if let Some(t) = f.plant {
            ev.extend(self.positions(r, t, "установка бомбы").map(|v| (t, v)));
        }
        if let Some(t) = f.death_tick.filter(|&t| t <= r.end) {
            // a tick earlier, while the player is still on the list
            ev.extend(self.positions(r, t - 1, "перед моей смертью").map(|v| (t - 1, v)));
        }
        ev.sort_by_key(|e| e.0);

        let bought: Vec<String> = m.purchases_of(p, r).iter().map(|x| item(&x.item)).collect();
        let team = m.players[p as usize].team;
        let score = if team == Some(Team::B) { [r.score_after[1], r.score_after[0]] } else { r.score_after };
        let clutch = self.a.player(p).and_then(|x| x.basic.clutches.iter().find(|x| x.round == r.num));
        Some(
            Obj::new()
                .set("round", r.num)
                .set("side", f.side.label())
                .opt("won", f.won)
                .set("how", r.reason_ru())
                .set("score_my_enemy", format!("{}:{}", score[0], score[1]))
                .set("duration", num(r.secs(r.end), 0))
                .set(
                    "buy",
                    json!({
                        "me": f.buy.label_ru(), "my_team": f.team_buy.label_ru(), "enemy": f.enemy_buy.label_ru(),
                        "my_equipment": f.equip, "team_average": num(f.team_equip, 0), "enemy_average": num(f.enemy_equip, 0), "my_money_left": f.money_left,
                    }),
                )
                .opt("main_weapon", self.main_gun(r, until))
                .set("bought", bought)
                .set(
                    "me",
                    Obj::new()
                        .set("kills", f.kills)
                        .set("damage", f.damage)
                        .set("damage_taken", f.damage_taken)
                        .opt("died_at", f.death_tick.map(|t| num(r.secs(t), 1)))
                        .flag("survived", f.death_tick.is_none())
                        .opt("clutch", clutch.map(|x| format!("1v{} {}", x.vs, if x.won { "выигран" } else { "проигран" })))
                        .build(),
                )
                .set("my_route", self.route(r, until))
                .set("events", ev.into_iter().map(|e| e.1).collect::<Vec<_>>())
                .build(),
        )
    }

    /// One line about a round for the multi-match file.
    pub fn line(&self, f: &Facts) -> Option<String> {
        let r = self.c.m.round(f.num)?;
        let mut s = format!("р{} {}: {}; закуп {} против {}", f.num, f.side.label(), r.reason_ru(), f.team_buy.label_ru(), f.enemy_buy.label_ru());
        if f.team_buy != f.buy {
            s += &format!(" (у меня {})", f.buy.label_ru());
        }
        s += &format!("; убийств {}, урон {}", f.kills, f.damage);
        let death = self.a.player(self.p).and_then(|x| x.positioning.deaths.iter().find(|d| d.round == f.num));
        match (f.death_tick, death) {
            (Some(t), Some(d)) => {
                s += &format!("; умер на {:.0} с", r.secs(t));
                if !d.place.is_empty() {
                    s += &format!(", {}", d.place);
                }
                s += &format!(", от {}", d.killer_weapon);
                if t > r.end {
                    s += ", уже после конца раунда";
                } else if f.opening.is_some_and(|o| o.2) {
                    s += ", первая смерть раунда";
                } else if f.died_first_of_team {
                    s += ", первым в команде";
                }
                if t <= r.end {
                    s += if d.traded { ", разменян" } else { ", без размена" };
                }
                if t <= r.end && !d.traded && d.teammate_dist.is_none_or(|x| x > 900.0) {
                    s += ", рядом никого";
                }
                if d.from_behind {
                    s += ", убийца сбоку или сзади";
                }
            }
            (Some(t), None) => s += &format!("; умер на {:.0} с", r.secs(t)),
            _ => s += "; выжил",
        }
        if f.best_lead >= 2 {
            s += &format!("; был перевес +{}", f.best_lead);
        }
        if f.plant.is_some() {
            s += "; бомба стояла";
        }
        Some(s)
    }
}

fn item(name: &str) -> String {
    let l = name.to_lowercase();
    if l.contains("assaultsuit") || l.contains("helmet") {
        "Броня и шлем".into()
    } else if l.contains("kevlar") {
        "Броня".into()
    } else if l.contains("defus") || l.contains("cutters") {
        "Набор сапёра".into()
    } else {
        weapons::display(name)
    }
}

// ------------------------------------------------------------------ what decides rounds

type Test = fn(&Facts) -> bool;

/// Whose rounds show what a win rate is worth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Versus {
    /// The two teams mirror each other here: the rate already says it all.
    Nobody,
    /// The situation belongs to a team: the opposing team in the same one.
    Enemies,
    /// The situation belongs to a player: all the other nine.
    Others,
}
use Versus::{Enemies, Nobody, Others};

/// Situations whose win rate shows where rounds are lost.
pub const SITUATIONS: &[(&str, Versus, Test)] = &[
    ("все раунды", Nobody, |_| true),
    ("за T", Enemies, |f| f.side == Side::T),
    ("за CT", Enemies, |f| f.side == Side::CT),
    ("пистолетные раунды", Nobody, |f| f.team_buy == Buy::Pistol),
    ("фулл-бай против фулл-бая", Nobody, |f| f.team_buy == Buy::Full && f.enemy_buy == Buy::Full),
    ("мы закупились слабее соперника", Enemies, |f| (f.team_buy as u8) < f.enemy_buy as u8),
    ("мы закупились сильнее соперника", Enemies, |f| f.team_buy as u8 > f.enemy_buy as u8),
    ("первое убийство раунда сделала моя команда", Enemies, |f| f.opening.is_some_and(|o| o.0)),
    ("первое убийство раунда сделал соперник", Enemies, |f| f.opening.is_some_and(|o| !o.0)),
    ("первое убийство раунда сделал я", Others, |f| f.opening.is_some_and(|o| o.1)),
    ("первая смерть раунда — моя", Others, |f| f.opening.is_some_and(|o| o.2)),
    ("я с закупом (фулл или форс) умер в первые 30 с", Others, |f| f.armed() && f.early_death),
    ("я с закупом (фулл или форс) в первые 30 с не умер", Others, |f| f.armed() && !f.early_death),
    ("я выжил", Others, |f| f.death_tick.is_none()),
    ("я умер, не сделав убийства", Others, |f| f.death_tick.is_some() && f.kills == 0),
    ("я сделал 2+ убийства", Others, |f| f.kills >= 2),
    ("T: бомба установлена", Enemies, |f| f.side == Side::T && f.plant.is_some()),
    ("T: бомба не установлена", Enemies, |f| f.side == Side::T && f.plant.is_none()),
    ("CT: соперник не установил бомбу", Enemies, |f| f.side == Side::CT && f.plant.is_none()),
    ("CT: соперник установил бомбу (ретейк)", Enemies, |f| f.side == Side::CT && f.plant.is_some()),
    ("ретейк, при установке нас не меньше, чем соперников", Enemies, |f| retake(f, 0..=5)),
    ("ретейк, при установке нас на 1 меньше", Enemies, |f| retake(f, -1..=-1)),
    ("ретейк, при установке нас меньше на 2 и больше", Enemies, |f| retake(f, -5..=-2)),
    ("у нас был перевес в 2+ игрока", Enemies, |f| f.best_lead >= 2),
    ("у соперника был перевес в 2+ игрока", Enemies, |f| f.worst_lead <= -2),
];

fn retake(f: &Facts, lead: std::ops::RangeInclusive<i32>) -> bool {
    f.side == Side::CT && f.plant_lead.is_some_and(|x| lead.contains(&x))
}

/// Rounds and wins per situation.
#[derive(Debug, Clone)]
pub struct Tally(pub Vec<(u32, u32)>);

impl Default for Tally {
    fn default() -> Self {
        Tally(vec![(0, 0); SITUATIONS.len()])
    }
}

impl Tally {
    pub fn of(facts: &[Facts]) -> Tally {
        let mut t = Tally::default();
        for f in facts {
            let Some(won) = f.won else { continue };
            for (i, s) in SITUATIONS.iter().enumerate() {
                if (s.2)(f) {
                    t.0[i].0 += 1;
                    t.0[i].1 += won as u32;
                }
            }
        }
        t
    }
    pub fn merge(&mut self, o: &Tally) {
        for (a, b) in self.0.iter_mut().zip(&o.0) {
            a.0 += b.0;
            a.1 += b.1;
        }
    }
}

/// The situations of the player next to the same ones of the opposing team and of the other players,
/// and next to his own earlier matches.
pub fn situations(me: &Tally, enemies: &Tally, others: &Tally, before: Option<&Tally>) -> Value {
    let pct = |c: (u32, u32)| (c.0 > 0).then(|| num(c.1 as f32 * 100.0 / c.0 as f32, 0));
    let counts = |c: (u32, u32)| (c.1 as f64, c.0 as f64);
    let mut out = vec![];
    for (i, (name, versus, _)) in SITUATIONS.iter().enumerate() {
        let my = me.0[i];
        let past = before.map(|b| b.0[i]).filter(|b| b.0 > 0);
        if my.0 == 0 && past.is_none() {
            continue;
        }
        let mut o = Obj::new().set("situation", *name).set("rounds", my.0).set("won", my.1).opt("win_pct", pct(my));
        let base = match versus {
            Nobody => None,
            Enemies => Some((enemies.0[i], "enemies_rounds", "enemies_win_pct")),
            Others => Some((others.0[i], "others_rounds", "others_win_pct")),
        };
        if let Some((b, rounds, win)) = base.filter(|b| b.0.0 > 0) {
            o = o.set(rounds, b.0).opt(win, pct(b)).opt("verdict", enough(noise::shares(counts(my), counts(b), true)).map(|v| v.against()));
        }
        if let Some(b) = past {
            o = o.set("before_rounds", b.0).opt("before_win_pct", pct(b)).opt("change", enough(noise::shares(counts(my), counts(b), true)).map(|v| v.change()));
        }
        out.push(o.build());
    }
    Value::from(out)
}

/// The counts stand right in the row: no need to say in words that there are few of them.
pub fn enough(v: noise::Verdict) -> Option<noise::Verdict> {
    (v != noise::Verdict::Few).then_some(v)
}

// ------------------------------------------------------------------ map and side

#[derive(Debug, Clone, Copy, Default)]
struct Line {
    /// Rounds played, summed over players.
    rounds: u32,
    kills: u32,
    deaths: u32,
    damage: u32,
    early: u32,
    early_won: u32,
}

impl Line {
    fn add(&mut self, f: &Facts) {
        self.rounds += 1;
        self.kills += f.kills as u32;
        self.deaths += f.death_tick.is_some() as u32;
        self.damage += f.damage;
        self.early += f.early_death as u32;
        self.early_won += (f.early_death && f.won == Some(true)) as u32;
    }
    fn merge(&mut self, o: &Line) {
        self.rounds += o.rounds;
        self.kills += o.kills;
        self.deaths += o.deaths;
        self.damage += o.damage;
        self.early += o.early;
        self.early_won += o.early_won;
    }
}

/// One side of one map: how the rounds went, the player, and his teammates in the same rounds.
#[derive(Debug, Clone, Copy, Default)]
pub struct SideStat {
    rounds: u32,
    won: u32,
    full: u32,
    full_won: u32,
    plants: u32,
    me: Line,
    mates: Line,
}

impl SideStat {
    pub fn add(&mut self, f: &Facts) {
        let won = (f.won == Some(true)) as u32;
        let full = (f.team_buy == Buy::Full && f.enemy_buy == Buy::Full) as u32;
        self.rounds += 1;
        self.won += won;
        self.full += full;
        self.full_won += full * won;
        self.plants += f.plant.is_some() as u32;
        self.me.add(f);
    }
    pub fn add_mate(&mut self, f: &Facts) {
        self.mates.add(f);
    }
    pub fn merge(&mut self, o: &SideStat) {
        self.rounds += o.rounds;
        self.won += o.won;
        self.full += o.full;
        self.full_won += o.full_won;
        self.plants += o.plants;
        self.me.merge(&o.me);
        self.mates.merge(&o.mates);
    }

    fn row(&self, o: Obj) -> Obj {
        let pct = |a: u32, b: u32| (b > 0).then(|| num(a as f32 * 100.0 / b as f32, 0));
        let adr = |l: &Line| num(l.damage as f32 / l.rounds.max(1) as f32, 0);
        // what one teammate did on average over as many rounds as the player played
        let share = self.me.rounds as f32 / self.mates.rounds.max(1) as f32;
        let mate = |x: u32| num(x as f32 * share, 1);
        o.set("rounds", self.rounds)
            .set("won", self.won)
            .opt("win_pct", pct(self.won, self.rounds))
            .set("full_buy_vs_full_buy", format!("{} из {}", self.full_won, self.full))
            .set("bomb_planted", self.plants)
            .set(
                "me",
                json!({"kills": self.me.kills, "deaths": self.me.deaths, "adr": adr(&self.me), "early_deaths": self.me.early, "rounds_won_after_early_death": self.me.early_won}),
            )
            .opt(
                "average_mate",
                (self.mates.rounds > 0).then(|| json!({"kills": mate(self.mates.kills), "deaths": mate(self.mates.deaths), "adr": adr(&self.mates), "early_deaths": mate(self.mates.early)})),
            )
    }

    pub fn json(&self, map: &str, side: &str, before: Option<&SideStat>) -> Value {
        self.row(Obj::new().set("map", map).set("side", side)).opt("before", before.map(|b| b.row(Obj::new()).build())).build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Facts {
        Facts {
            num: 2,
            side: Side::T,
            won: Some(true),
            buy: Buy::Full,
            team_buy: Buy::Full,
            enemy_buy: Buy::Eco,
            equip: 5000,
            money_left: 0,
            team_equip: 5000.0,
            enemy_equip: 900.0,
            kills: 0,
            damage: 0,
            damage_taken: 0,
            trades: 0,
            thrown: 0,
            grenade_damage: 0,
            death_tick: None,
            early_death: false,
            unused_value: None,
            opening: None,
            died_first_of_team: false,
            plant: None,
            plant_lead: None,
            best_lead: 0,
            worst_lead: 0,
        }
    }

    #[test]
    fn tally_counts_wins_per_situation() {
        let lost = Facts { won: Some(false), opening: Some((false, false, true)), death_tick: Some(10), best_lead: 0, worst_lead: -3, ..base() };
        let unknown = Facts { won: None, ..base() };
        let mut t = Tally::of(&[base(), lost.clone(), unknown]);
        t.merge(&Tally::of(&[lost]));
        let at = |name: &str| t.0[SITUATIONS.iter().position(|s| s.0 == name).unwrap()];
        assert_eq!(at("все раунды"), (3, 1));
        assert_eq!(at("за CT"), (0, 0));
        assert_eq!(at("мы закупились сильнее соперника"), (3, 1));
        assert_eq!(at("мы закупились слабее соперника"), (0, 0));
        assert_eq!(at("первая смерть раунда — моя"), (2, 0));
        assert_eq!(at("первое убийство раунда сделала моя команда"), (0, 0));
        assert_eq!(at("у соперника был перевес в 2+ игрока"), (2, 0));
        assert_eq!(at("я выжил"), (1, 1));
    }

    fn row<'a>(v: &'a Value, name: &str) -> &'a Value {
        v.as_array().unwrap().iter().find(|r| r["situation"] == name).unwrap_or(&Value::Null)
    }

    #[test]
    fn retakes_split_by_numbers_and_face_the_enemy_retakes() {
        let retake = |lead, won| Facts { side: Side::CT, won: Some(won), plant: Some(9), plant_lead: Some(lead), ..base() };
        let me = Tally::of(&[retake(1, true), retake(0, false), retake(-1, false), retake(-2, false), retake(-4, false)]);
        let enemies = Tally::of(&[retake(0, true), retake(0, true), retake(-3, false), retake(-3, true)]);
        let v = situations(&me, &enemies, &Tally::default(), None);
        let equal = row(&v, "ретейк, при установке нас не меньше, чем соперников");
        assert_eq!((&equal["rounds"], &equal["win_pct"], &equal["enemies_rounds"], &equal["enemies_win_pct"]), (&2.into(), &50.into(), &2.into(), &100.into()));
        assert_eq!(row(&v, "ретейк, при установке нас на 1 меньше")["rounds"], 1);
        assert_eq!(row(&v, "ретейк, при установке нас меньше на 2 и больше")["rounds"], 2);
        assert_eq!(row(&v, "CT: соперник установил бомбу (ретейк)")["rounds"], 5);
        // two rounds are not a verdict, and a row without rounds is not a row
        assert!(equal.get("verdict").is_none());
        assert!(row(&v, "за T").is_null());
    }

    #[test]
    fn personal_situations_face_the_other_players() {
        let early = |won| Facts { won: Some(won), early_death: true, death_tick: Some(5), ..base() };
        let many = |n: usize, wins: usize| (0..n).map(|i| early(i < wins)).collect::<Vec<_>>();
        let (me, others, before) = (Tally::of(&many(50, 10)), Tally::of(&many(400, 200)), Tally::of(&many(50, 12)));
        let v = situations(&me, &Tally::default(), &others, Some(&before));
        let r = row(&v, "я с закупом (фулл или форс) умер в первые 30 с");
        assert_eq!((&r["win_pct"], &r["others_win_pct"], &r["verdict"]), (&20.into(), &50.into(), &"хуже".into()));
        assert_eq!((&r["before_win_pct"], &r["change"]), (&24.into(), &"может быть случайностью".into()));
        // an eco round is nobody's mistake
        assert!(row(&situations(&Tally::of(&[Facts { buy: Buy::Eco, ..early(false) }]), &me, &me, None), "я с закупом (фулл или форс) умер в первые 30 с").is_null());
    }

    #[test]
    fn a_side_compares_the_player_with_an_average_mate() {
        let mut s = SideStat::default();
        for _ in 0..2 {
            s.add(&Facts { kills: 1, damage: 80, ..base() });
            for _ in 0..4 {
                s.add_mate(&Facts { kills: 2, damage: 100, death_tick: Some(5), early_death: true, ..base() });
            }
        }
        let mut all = s;
        all.merge(&s);
        let v = all.json("de_mirage", "T", Some(&s));
        assert_eq!((&v["rounds"], &v["me"]["kills"], &v["me"]["adr"]), (&4.into(), &4.into(), &80.into()));
        assert_eq!((&v["average_mate"]["kills"], &v["average_mate"]["early_deaths"], &v["average_mate"]["adr"]), (&8.into(), &4.into(), &100.into()));
        assert_eq!(v["before"]["rounds"], 2);
    }

    #[test]
    fn rating_per_round_adds_up_to_the_formula() {
        // three rounds: 2 kills and alive, 0 kills and dead, 1 kill and dead
        let rounds = [Facts { kills: 2, ..base() }, Facts { death_tick: Some(1), ..base() }, Facts { kills: 1, death_tick: Some(1), ..base() }];
        let mean = rounds.iter().map(Facts::rating).sum::<f64>() / 3.0;
        let whole = (1.0 / 0.679 + 0.7 * (1.0 / 3.0) / 0.317 + (1.0 + 4.0) / 3.0 / 1.277) / 2.7;
        assert!((mean - whole).abs() < 1e-9);
    }
}
