//! Scoreboard-level stats: K/D/A, ADR, HS%, KAST, opening duels, trades, multi-kills, clutches, rating.

use super::{Ctx, weapons};
use crate::demo::model::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const TRADE_SECS: f32 = 5.0;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SideLine {
    pub rounds: u16,
    pub kills: u16,
    pub deaths: u16,
    pub damage: u32,
    pub rounds_won: u16,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WeaponLine {
    pub weapon: String,
    pub kills: u16,
    pub headshots: u16,
    pub shots: u32,
    pub hits: u32,
    pub damage: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Clutch {
    pub round: u16,
    pub vs: u8,
    pub won: bool,
    pub kills: u8,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Basic {
    pub rounds: u16,
    pub kills: u16,
    pub deaths: u16,
    pub assists: u16,
    pub flash_assists: u16,
    pub headshot_kills: u16,
    pub damage: u32,
    pub adr: f32,
    pub hs_pct: f32,
    pub kast: f32,
    pub rating: f32,
    pub kpr: f32,
    pub opening_kills: u16,
    pub opening_deaths: u16,
    pub trade_kills: u16,
    pub traded_deaths: u16,
    /// Rounds with exactly k kills, index k (0..=5).
    pub multi: [u16; 6],
    pub clutches: Vec<Clutch>,
    pub survived: u16,
    /// [T, CT]
    pub sides: [SideLine; 2],
    pub weapons: Vec<WeaponLine>,
    pub team_kills: u16,
    /// Rounds where this player died first for his team.
    pub first_death_rounds: u16,
}

fn side_idx(s: Side) -> usize {
    match s {
        Side::T => 0,
        Side::CT => 1,
    }
}

pub fn compute(c: &Ctx) -> Vec<Basic> {
    let m = c.m;
    let n = c.n;
    let mut out: Vec<Basic> = vec![Basic::default(); n];
    let mut weapons: Vec<BTreeMap<String, WeaponLine>> = vec![BTreeMap::new(); n];

    for b in out.iter_mut() {
        b.rounds = 0;
    }
    for r in &m.rounds {
        // a reconnect in freeze time: a death for K/D, not for the round
        for k in m.events.kills.iter().filter(|k| k.round == r.num && k.tick < r.freeze_end) {
            out[k.victim as usize].deaths += 1;
            if let Some(s) = r.sides[k.victim as usize] {
                out[k.victim as usize].sides[side_idx(s)].deaths += 1;
            }
        }
        let kills: Vec<&Kill> = m.kills_of(r).collect();
        let mut kast = vec![false; n];
        let mut died = vec![false; n];
        let mut round_kills = vec![0u8; n];
        for p in 0..n {
            if let Some(s) = r.sides[p] {
                out[p].rounds += 1;
                let sl = &mut out[p].sides[side_idx(s)];
                sl.rounds += 1;
                if r.winner == Some(s) {
                    sl.rounds_won += 1;
                }
            }
        }
        // kills, deaths, trades
        for (i, k) in kills.iter().enumerate() {
            let v = k.victim as usize;
            died[v] = true;
            out[v].deaths += 1;
            if let Some(s) = r.sides[v] {
                out[v].sides[side_idx(s)].deaths += 1;
            }
            if let Some(a) = k.attacker {
                let a = a as usize;
                if a != v && c.enemies(a as Pid, v as Pid, r.num) {
                    out[a].kills += 1;
                    round_kills[a] += 1;
                    kast[a] = true;
                    if let Some(s) = r.sides[a] {
                        out[a].sides[side_idx(s)].kills += 1;
                    }
                    if k.headshot {
                        out[a].headshot_kills += 1;
                    }
                    let w = weapons[a].entry(weapons::display(&k.weapon)).or_default();
                    w.kills += 1;
                    if k.headshot {
                        w.headshots += 1;
                    }
                    if i == 0 {
                        out[a].opening_kills += 1;
                        out[v].opening_deaths += 1;
                    }
                    // was this a trade of an earlier death?
                    let window = (TRADE_SECS * TICKRATE) as i32;
                    if kills[..i].iter().any(|e| {
                        e.attacker == Some(v as Pid) && k.tick - e.tick <= window && c.teammates(e.victim, a as Pid, r.num)
                    }) {
                        out[a].trade_kills += 1;
                    }
                } else if a != v {
                    out[a].team_kills += 1;
                }
            }
            if let Some(asst) = k.assister
                && c.enemies(asst, k.victim, r.num) {
                    out[asst as usize].assists += 1;
                    kast[asst as usize] = true;
                    if k.flash_assist {
                        out[asst as usize].flash_assists += 1;
                    }
                }
            // traded: killer dies to a teammate of the victim within the window
            if let Some(a) = k.attacker {
                let window = (TRADE_SECS * TICKRATE) as i32;
                if kills[i + 1..].iter().any(|e| e.victim == a && e.tick - k.tick <= window && e.attacker.is_some_and(|x| c.teammates(x, k.victim, r.num))) {
                    out[v].traded_deaths += 1;
                    kast[v] = true;
                }
            }
        }
        // first death per team
        for side in [Side::T, Side::CT] {
            if let Some(k) = kills.iter().find(|k| r.sides[k.victim as usize] == Some(side)) {
                out[k.victim as usize].first_death_rounds += 1;
            }
        }
        for p in 0..n {
            if r.sides[p].is_none() {
                continue;
            }
            if !died[p] {
                kast[p] = true;
                out[p].survived += 1;
            }
            if kast[p] {
                out[p].kast += 1.0;
            }
            out[p].multi[round_kills[p].min(5) as usize] += 1;
        }
        // clutches: the last alive of a team, against >= 1
        clutches(c, r, &kills, &mut out);
    }

    // damage
    for h in &m.events.hurts {
        let Some(a) = h.attacker else { continue };
        if a == h.victim || !c.enemies(a, h.victim, h.round) {
            continue;
        }
        let dmg = h.dmg as u32;
        let b = &mut out[a as usize];
        b.damage += dmg;
        if let Some(s) = c.side(a, h.round) {
            b.sides[side_idx(s)].damage += dmg;
        }
        // older stored matches keep player_hurt's base name ("m4a1" for an M4A1-S): use the held weapon
        let held = c.frame(h.tick).map(|f| c.weapon(a, f)).filter(|w| weapons::hit_key(w) == weapons::hit_key(&h.weapon));
        let w = weapons[a as usize].entry(weapons::display(held.unwrap_or(&h.weapon))).or_default();
        w.hits += 1;
        w.damage += dmg;
    }
    for s in &m.events.shots {
        if weapons::info(&s.weapon).class.is_gun() {
            weapons[s.shooter as usize].entry(weapons::display(&s.weapon)).or_default().shots += 1;
        }
    }

    for (p, b) in out.iter_mut().enumerate() {
        let r = b.rounds.max(1) as f32;
        b.adr = b.damage as f32 / r;
        b.hs_pct = if b.kills > 0 { b.headshot_kills as f32 * 100.0 / b.kills as f32 } else { 0.0 };
        b.kast = b.kast * 100.0 / r;
        b.kpr = b.kills as f32 / r;
        // HLTV rating 1.0
        let kill_rating = b.kpr / 0.679;
        let surv_rating = (r - b.deaths as f32) / r / 0.317;
        let rmk = (b.multi[1] as f32 + 4.0 * b.multi[2] as f32 + 9.0 * b.multi[3] as f32 + 16.0 * b.multi[4] as f32 + 25.0 * b.multi[5] as f32)
            / r
            / 1.277;
        b.rating = (kill_rating + 0.7 * surv_rating + rmk) / 2.7;
        let mut w: Vec<WeaponLine> = std::mem::take(&mut weapons[p])
            .into_iter()
            .map(|(k, mut v)| {
                v.weapon = k;
                v
            })
            .filter(|w| w.kills > 0 || w.shots > 0 || w.damage > 0)
            .collect();
        w.sort_by_key(|w| std::cmp::Reverse((w.kills, w.damage)));
        b.weapons = w;
    }
    out
}

fn clutches(c: &Ctx, r: &Round, kills: &[&Kill], out: &mut [Basic]) {
    let n = c.n;
    let mut alive: Vec<bool> = (0..n).map(|p| r.sides[p].is_some()).collect();
    let mut found: Vec<Option<(u8, u8)>> = vec![None; n]; // (vs, kills since)
    for k in kills {
        alive[k.victim as usize] = false;
        if let Some(a) = k.attacker
            && let Some((_, ks)) = found.get_mut(a as usize).and_then(|x| x.as_mut())
            && c.enemies(a, k.victim, r.num)
        {
            *ks += 1;
        }
        for side in [Side::T, Side::CT] {
            let mine: Vec<usize> = (0..n).filter(|&p| alive[p] && r.sides[p] == Some(side)).collect();
            let theirs = (0..n).filter(|&p| alive[p] && r.sides[p] == Some(side.other())).count();
            if mine.len() == 1 && theirs >= 1 && found[mine[0]].is_none() {
                found[mine[0]] = Some((theirs as u8, 0));
            }
        }
    }
    for p in 0..n {
        if let Some((vs, ks)) = found[p] {
            out[p].clutches.push(Clutch { round: r.num, vs, won: r.winner.is_some() && r.winner == r.sides[p], kills: ks });
        }
    }
}
