//! Positioning: where time is spent, where and how deaths happen (alone, from behind, untraded),
//! fight distances, and how predictable the setups are.

use super::basic::TRADE_SECS;
use super::geom::{angle_diff, look_at, median, pct};
use super::{Ctx, weapons};
use crate::demo::model::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// With the nearest living teammate farther than this the player fights alone.
pub const ALONE: f32 = 900.0;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaceTime {
    pub place: String,
    pub side: Option<Side>,
    pub secs: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Setup {
    pub place: String,
    pub rounds: u16,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeathInfo {
    pub round: u16,
    pub tick: i32,
    pub secs: f32,
    pub place: String,
    pub pos: Vec3,
    pub killer_pos: Option<Vec3>,
    pub teammate_dist: Option<f32>,
    pub from_behind: bool,
    pub traded: bool,
    pub first_of_team: bool,
    pub killer_weapon: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Positioning {
    pub places: Vec<PlaceTime>,
    pub deaths: Vec<DeathInfo>,
    pub deaths_alone: u16,
    pub deaths_alone_untraded: u16,
    pub deaths_from_behind: u16,
    pub teammate_dist_median: Option<f32>,
    /// Median kill distance by weapon class.
    pub kill_dist: Vec<(String, f32, u16)>,
    /// Where the player is 20 s into CT rounds / 30 s into T rounds.
    pub ct_setups: Vec<Setup>,
    pub t_setups: Vec<Setup>,
    pub ct_predictability: Option<f32>,
    pub avg_alive_secs: f32,
}

pub fn compute(c: &Ctx, p: Pid) -> Positioning {
    let m = c.m;
    let tl = c.tl;
    let t = c.track(p);
    let mut pos = Positioning::default();

    // time per place and side
    let mut places: BTreeMap<(String, Option<Side>), f32> = BTreeMap::new();
    let mut alive_secs = 0.0f32;
    let mut rounds = 0u32;
    for r in &m.rounds {
        let side = r.sides.get(p as usize).copied().flatten();
        if side.is_none() {
            continue;
        }
        rounds += 1;
        for f in tl.frame_range(r.freeze_end, r.end) {
            if !t.alive(f) {
                continue;
            }
            let dt = if f > 0 { (tl.ticks[f] - tl.ticks[f - 1]).clamp(0, 4) as f32 / TICKRATE } else { 0.0 };
            alive_secs += dt;
            let place = m.string(t.place[f]);
            if !place.is_empty() {
                *places.entry((place.to_string(), side)).or_default() += dt;
            }
        }
    }
    pos.avg_alive_secs = if rounds > 0 { alive_secs / rounds as f32 } else { 0.0 };
    let mut pl: Vec<PlaceTime> = places.into_iter().map(|((place, side), secs)| PlaceTime { place, side, secs }).collect();
    pl.sort_by(|a, b| b.secs.partial_cmp(&a.secs).unwrap());
    pos.places = pl;

    // deaths
    let mut tm_dists = vec![];
    for (r, k) in m.rounds.iter().flat_map(|r| m.kills_of(r).map(move |k| (r, k))).filter(|(_, k)| k.victim == p) {
        let Some(f) = c.frame(k.tick) else { continue };
        let f = f.saturating_sub(1);
        let me = t.pos(f);
        if !me.is_valid() {
            continue;
        }
        // nearest alive teammate
        let near = c.mates(p, k.round, f).first().map(|x| x.1);
        if let Some(d) = near {
            tm_dists.push(d);
        }
        let killer_pos = k.attacker.filter(|&a| a != p).map(|a| c.track(a).pos(f)).filter(|v| v.is_valid());
        // horizontal angle between where he looked and where the killer was
        let from_behind = killer_pos.is_some_and(|kp| t.yaw[f].is_finite() && angle_diff(t.yaw[f], look_at(me, kp).0).abs() > 75.0);
        let window = (TRADE_SECS * TICKRATE) as i32;
        let traded = k.attacker.is_some_and(|a| {
            m.events.kills.iter().any(|e| e.victim == a && e.tick > k.tick && e.tick - k.tick <= window && e.attacker.is_some_and(|x| c.teammates(x, p, k.round)))
        });
        let side = r.sides[p as usize];
        let first_of_team = m.kills_of(r).filter(|e| r.sides[e.victim as usize] == side).map(|e| e.tick).min() == Some(k.tick);
        let alone = near.is_none_or(|d| d > ALONE);
        if alone {
            pos.deaths_alone += 1;
            if !traded {
                pos.deaths_alone_untraded += 1;
            }
        }
        if from_behind {
            pos.deaths_from_behind += 1;
        }
        pos.deaths.push(DeathInfo {
            round: k.round,
            tick: k.tick,
            secs: r.secs(k.tick),
            place: m.string(t.place[f]).to_string(),
            pos: me,
            killer_pos,
            teammate_dist: near,
            from_behind,
            traded,
            first_of_team,
            killer_weapon: weapons::display(&k.weapon),
        });
    }
    pos.teammate_dist_median = median(&mut tm_dists);

    // kill distances
    let mut by_class: BTreeMap<&'static str, Vec<f32>> = BTreeMap::new();
    for k in m.events.kills.iter().filter(|k| k.attacker == Some(p) && k.victim != p) {
        let (Some(a), Some(v)) = (&k.attacker_snap, &k.victim_snap) else { continue };
        let d = a.pos.dist(&v.pos);
        if d.is_finite() {
            by_class.entry(weapons::info(&k.weapon).class.label_ru()).or_default().push(d);
        }
    }
    pos.kill_dist = by_class.into_iter().map(|(k, mut v)| (k.to_string(), median(&mut v).unwrap_or(0.0), v.len() as u16)).collect();

    // setups
    let mut ct: BTreeMap<String, u16> = BTreeMap::new();
    let mut tt: BTreeMap<String, u16> = BTreeMap::new();
    for r in &m.rounds {
        let side = r.sides.get(p as usize).copied().flatten();
        let at = match side {
            Some(Side::CT) => r.freeze_end + 20 * 64,
            Some(Side::T) => r.freeze_end + 30 * 64,
            None => continue,
        };
        if at >= r.end {
            continue;
        }
        let Some(f) = c.frame(at) else { continue };
        if !t.alive(f) {
            continue;
        }
        let place = m.string(t.place[f]).to_string();
        if place.is_empty() {
            continue;
        }
        *(if side == Some(Side::CT) { &mut ct } else { &mut tt }).entry(place).or_default() += 1;
    }
    let to_vec = |m: BTreeMap<String, u16>| {
        let mut v: Vec<Setup> = m.into_iter().map(|(place, rounds)| Setup { place, rounds }).collect();
        v.sort_by_key(|s| std::cmp::Reverse(s.rounds));
        v
    };
    pos.ct_setups = to_vec(ct);
    pos.t_setups = to_vec(tt);
    let ct_total: u16 = pos.ct_setups.iter().map(|s| s.rounds).sum();
    if ct_total >= 5 {
        pos.ct_predictability = Some(pct(pos.ct_setups[0].rounds as usize, ct_total as usize));
    }
    pos
}
