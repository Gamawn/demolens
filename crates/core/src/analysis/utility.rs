//! Grenades: how many and which, flash effectiveness (enemies vs. own team), utility damage,
//! utility still in the pockets at death, repeated lineups.

use super::geom::pct;
use super::{Ctx, weapons};
use crate::demo::model::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Lineup {
    pub kind: Option<GrenadeKind>,
    pub from: Vec3,
    pub to: Vec3,
    pub count: u16,
    pub rounds: Vec<u16>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FlashResult {
    pub round: u16,
    pub tick: i32,
    pub enemies: u8,
    pub enemy_secs: f32,
    pub team_secs: f32,
    pub self_secs: f32,
    /// An enemy blinded by it died while still blind.
    pub led_to_kill: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Utility {
    pub smokes: u16,
    pub flashes: u16,
    pub hes: u16,
    pub molotovs: u16,
    pub decoys: u16,
    pub per_round: f32,
    pub enemies_flashed: u16,
    pub enemy_blind_secs: f32,
    pub team_blind_secs: f32,
    pub self_blind_secs: f32,
    pub useless_flashes: u16,
    pub flash_kills: u16,
    pub flashes_detail: Vec<FlashResult>,
    pub he_damage: u32,
    pub fire_damage: u32,
    pub team_util_damage: u32,
    /// Grenades still carried at death: count and value.
    pub unused_at_death: u16,
    pub unused_value: u32,
    pub lineups: Vec<Lineup>,
}

pub fn compute(c: &Ctx, p: Pid) -> Utility {
    let m = c.m;
    let mut u = Utility::default();
    for e in m.events.utility.iter().filter(|e| e.thrower == Some(p) && e.phase == UtilPhase::Detonate) {
        match e.kind {
            GrenadeKind::Smoke => u.smokes += 1,
            GrenadeKind::Flash => u.flashes += 1,
            GrenadeKind::He => u.hes += 1,
            GrenadeKind::Molotov => u.molotovs += 1,
            GrenadeKind::Decoy => u.decoys += 1,
        }
        if e.kind == GrenadeKind::Flash {
            let mut fr = FlashResult { round: e.round, tick: e.tick, ..Default::default() };
            for b in m.events.blinds.iter().filter(|b| b.attacker == Some(p) && (b.tick - e.tick).abs() <= 2) {
                if b.victim == p {
                    fr.self_secs += b.duration;
                } else if c.enemies(p, b.victim, e.round) {
                    fr.enemy_secs += b.duration;
                    if b.duration >= 1.0 {
                        fr.enemies += 1;
                    }
                    let blind_end = b.tick + (b.duration * TICKRATE) as i32;
                    if m.events.kills.iter().any(|k| k.victim == b.victim && k.tick >= b.tick && k.tick <= blind_end && k.attacker.is_some_and(|a| !c.enemies(a, p, e.round))) {
                        fr.led_to_kill = true;
                    }
                } else {
                    fr.team_secs += b.duration;
                }
            }
            u.enemies_flashed += fr.enemies as u16;
            u.enemy_blind_secs += fr.enemy_secs;
            u.team_blind_secs += fr.team_secs;
            u.self_blind_secs += fr.self_secs;
            if fr.enemy_secs < 0.7 {
                u.useless_flashes += 1;
            }
            if fr.led_to_kill {
                u.flash_kills += 1;
            }
            u.flashes_detail.push(fr);
        }
    }
    let rounds = m.rounds.iter().filter(|r| r.sides.get(p as usize).copied().flatten().is_some()).count();
    u.per_round = (u.smokes + u.flashes + u.hes + u.molotovs + u.decoys) as f32 / rounds.max(1) as f32;

    for h in m.events.hurts.iter().filter(|h| h.attacker == Some(p) && h.victim != p) {
        let k = weapons::hit_key(&h.weapon);
        let dmg = h.dmg as u32;
        let is_he = k.contains("hegrenade");
        let is_fire = k.contains("inferno") || k.contains("molotov") || k.contains("incgrenade");

        if !(is_he || is_fire) {
            continue;
        }
        if c.enemies(p, h.victim, h.round) {
            if is_he {
                u.he_damage += dmg;
            } else {
                u.fire_damage += dmg;
            }
        } else {
            u.team_util_damage += dmg;
        }
    }

    for k in m.rounds.iter().flat_map(|r| m.kills_of(r)).filter(|k| k.victim == p) {
        for item in &k.victim_inventory {
            if weapons::is_grenade_item(item) {
                u.unused_at_death += 1;
                u.unused_value += weapons::info(item).price as u32;
            }
        }
    }

    // lineups: same spot -> same landing, thrown at least twice
    let mut lineups: Vec<Lineup> = vec![];
    for g in m.grenades.iter().filter(|g| g.thrower == Some(p) && matches!(g.kind, GrenadeKind::Smoke | GrenadeKind::Flash | GrenadeKind::Molotov | GrenadeKind::He)) {
        let (from, to) = (g.from(), g.to());
        if let Some(l) = lineups.iter_mut().find(|l| l.kind == Some(g.kind) && l.from.dist2d(&from) < 120.0 && l.to.dist2d(&to) < 200.0) {
            l.count += 1;
            l.rounds.push(g.round);
        } else {
            lineups.push(Lineup { kind: Some(g.kind), from, to, count: 1, rounds: vec![g.round] });
        }
    }
    lineups.retain(|l| l.count >= 2);
    lineups.sort_by_key(|l| std::cmp::Reverse(l.count));
    lineups.truncate(12);
    u.lineups = lineups;
    u
}

impl Utility {
    pub fn useless_flash_pct(&self) -> f32 {
        pct(self.useless_flashes as usize, self.flashes as usize)
    }
}

/// One grenade that went off: where it flew and what it did.
#[derive(Debug, Clone, PartialEq)]
pub struct Throw {
    pub kind: GrenadeKind,
    pub round: u16,
    /// When it left the hand and when it went off.
    pub thrown: i32,
    pub tick: i32,
    pub to: Vec3,
    /// HE and fire: damage to enemies and to teammates, enemies hurt, enemies killed.
    pub damage: u32,
    pub team_damage: u32,
    pub enemies: u8,
    pub kills: u8,
    /// Smoke and fire: how long it stood, if the demo has the end of it.
    pub secs: Option<f32>,
}

/// Fire burns up to 7 s; damage later than this after the start is from another one.
const FIRE_TICKS: i32 = 8 * 64;

/// All grenades of one player in order of time. Not stored with the analysis: the match has everything.
pub fn throws(c: &Ctx, p: Pid) -> Vec<Throw> {
    let m = c.m;
    let evs: Vec<&UtilEvent> = m.events.utility.iter().filter(|e| e.thrower == Some(p) && e.phase == UtilPhase::Detonate).collect();
    let mut out: Vec<Throw> = evs
        .iter()
        .map(|e| {
            let path = m
                .grenades
                .iter()
                .filter(|g| g.thrower == Some(p) && g.kind == e.kind && g.round == e.round && g.start_tick <= e.tick && g.start_tick >= e.tick - 10 * 64)
                .min_by_key(|g| (g.end_tick - e.tick).abs());
            // an end that comes much later belongs to another grenade with the same entity id
            let end = m.events.utility.iter().filter(|x| x.phase == UtilPhase::Expire && x.kind == e.kind && x.entity_id == e.entity_id && x.tick > e.tick).map(|x| x.tick).min();
            Throw {
                kind: e.kind,
                round: e.round,
                thrown: path.map(|g| g.start_tick).unwrap_or(e.tick),
                tick: e.tick,
                to: e.pos,
                damage: 0,
                team_damage: 0,
                enemies: 0,
                kills: 0,
                secs: end.map(|t| (t - e.tick) as f32 / TICKRATE).filter(|&s| s <= 25.0),
            }
        })
        .collect();

    // each hit goes to one grenade: with two fires at once, to the one nearest to the victim
    let mut hurt: Vec<Vec<Pid>> = vec![vec![]; out.len()];
    for h in m.events.hurts.iter().filter(|h| h.attacker == Some(p) && h.victim != p) {
        let w = weapons::hit_key(&h.weapon);
        let (kind, until) = if w.contains("hegrenade") {
            (GrenadeKind::He, 4)
        } else if w.contains("inferno") || w.contains("molotov") || w.contains("incgrenade") {
            (GrenadeKind::Molotov, FIRE_TICKS)
        } else {
            continue;
        };
        let at = c.frame(h.tick).map(|f| c.track(h.victim).pos(f)).filter(|v| v.is_valid());
        let dist = |t: &Throw| at.map(|v| v.dist(&t.to)).unwrap_or(0.0);
        let hit = (0..out.len()).filter(|&i| out[i].kind == kind && out[i].round == h.round && h.tick >= out[i].thrown && h.tick <= out[i].tick + until).min_by(|&a, &b| dist(&out[a]).total_cmp(&dist(&out[b])));
        let Some(i) = hit else { continue };
        let dmg = h.dmg.max(0) as u32;
        if c.enemies(p, h.victim, h.round) {
            out[i].damage += dmg;
            out[i].kills += (h.health_after <= 0 && dmg > 0) as u8;
            // a grenade that bumps into somebody in flight takes 1 hp: that is not a hit
            if dmg > 0 && h.tick >= out[i].tick - 2 && !hurt[i].contains(&h.victim) {
                hurt[i].push(h.victim);
            }
        } else {
            out[i].team_damage += dmg;
        }
    }
    for (t, v) in out.iter_mut().zip(hurt) {
        t.enemies = v.len() as u8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_go_to_the_grenade_that_made_them() {
        let mut m = MatchData::default();
        let n = 2000;
        // the player far away, an enemy at each fire, a teammate at the second one
        for (i, x) in [5000.0, 0.0, 1000.0, 1000.0].into_iter().enumerate() {
            m.players.push(Player { steamid: i as u64 + 1, name: format!("p{i}"), team: None });
            let mut t = Track::with_len(n, false);
            (t.x, t.y, t.z) = (vec![x; n], vec![0.0; n], vec![0.0; n]);
            m.timeline.tracks.push(t);
        }
        m.timeline.ticks = (0..n as i32).collect();
        m.rounds.push(Round {
            num: 1,
            freeze_end: 0,
            end: n as i32,
            window_end: n as i32,
            winner: None,
            reason: String::new(),
            sides: vec![Some(Side::CT), Some(Side::T), Some(Side::T), Some(Side::CT)],
            score_after: [0, 0],
            equip: vec![0; 4],
            money: vec![0; 4],
        });
        let mut ev = |tick, kind, phase, x, id| m.events.utility.push(UtilEvent { tick, round: 1, kind, phase, thrower: Some(0), pos: Vec3::new(x, 0.0, 0.0), entity_id: Some(id) });
        ev(100, GrenadeKind::Molotov, UtilPhase::Detonate, 0.0, 1);
        ev(150, GrenadeKind::Molotov, UtilPhase::Detonate, 1000.0, 2);
        ev(100 + 64 * 5, GrenadeKind::Molotov, UtilPhase::Expire, 0.0, 1);
        ev(1500, GrenadeKind::He, UtilPhase::Detonate, 0.0, 3);
        let mut hit = |tick, victim, weapon: &str, dmg, health_after| {
            m.events.hurts.push(Hurt { tick, round: 1, attacker: Some(0), victim, weapon: weapon.into(), dmg_health: dmg, dmg, dmg_armor: 0, health_after, hitgroup: HitGroup::Generic })
        };
        hit(200, 1, "inferno", 30, 70);
        hit(210, 1, "inferno", 30, 40);
        hit(220, 2, "inferno", 100, 0);
        hit(230, 3, "inferno", 8, 92);
        hit(1501, 1, "hegrenade", 40, 0);
        hit(1502, 1, "ak47", 99, 0);
        let t = throws(&Ctx::new(&m), 0);
        let got: Vec<_> = t.iter().map(|t| (t.kind, t.damage, t.team_damage, t.enemies, t.kills, t.secs)).collect();
        assert_eq!(
            got,
            [(GrenadeKind::Molotov, 60, 0, 1, 0, Some(5.0)), (GrenadeKind::Molotov, 100, 8, 1, 1, None), (GrenadeKind::He, 40, 0, 1, 1, None)]
        );
    }
}
