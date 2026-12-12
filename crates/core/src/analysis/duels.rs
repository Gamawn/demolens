//! Duels: every exchange of damage between two enemies, seen from each side.
//!
//! The moment of first contact comes from the radar-spotting mask (`approximate_spotted_by`): the start
//! of the continuous stretch in which the enemy was visible to the player right before the fight. From
//! there: where the crosshair was (angle to the enemy's head), how long until the first shot (reaction),
//! the flick, who saw whom first, who was moving.

use super::geom::{angle_diff, angle_to, aim_error};
use super::{Ctx, weapons};
use crate::demo::model::*;
use serde::{Deserialize, Serialize};

/// Fight events closer than this belong to one duel.
const GAP_SECS: f32 = 3.0;
/// How far back from the first damage to look for first contact.
const LOOKBACK_SECS: f32 = 4.0;
/// Visibility gaps up to this many frames don't break a sighting.
const VIS_GAP_FRAMES: usize = 6;
/// Moving faster than this counts as moving (peeking) at contact.
const MOVING: f32 = 110.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Won,
    Lost,
    /// Damage exchanged, nobody died in this duel.
    Draw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    /// Player moved into the fight, enemy stood.
    Peeker,
    /// Enemy moved into the fight, player stood.
    Holder,
    Both,
    Static,
}

impl Role {
    pub fn label_ru(self) -> &'static str {
        match self {
            Role::Peeker => "пикал",
            Role::Holder => "держал",
            Role::Both => "оба в движении",
            Role::Static => "оба стояли",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Duel {
    pub round: u16,
    pub player: Pid,
    pub enemy: Pid,
    /// First contact (or first event if the enemy was never spotted).
    pub contact_tick: i32,
    pub first_event_tick: i32,
    pub end_tick: i32,
    pub contact_from_spotting: bool,
    pub outcome: Outcome,
    /// Some(true) if the player spotted the enemy before the enemy spotted him.
    pub saw_first: Option<bool>,
    pub distance: f32,
    pub weapon: String,
    pub enemy_weapon: String,
    /// Crosshair at contact: total angle to the head, and signed yaw / pitch parts (degrees).
    pub xhair: Option<f32>,
    pub xhair_yaw: Option<f32>,
    pub xhair_pitch: Option<f32>,
    /// Contact -> first shot.
    pub reaction_ms: Option<f32>,
    /// Contact -> first damage dealt to this enemy.
    pub ttd_ms: Option<f32>,
    /// Contact -> kill of this enemy.
    pub ttk_ms: Option<f32>,
    /// View rotation between contact and first shot, degrees, and the peak speed of it (deg/s).
    pub flick_deg: Option<f32>,
    pub flick_peak: Option<f32>,
    /// Direction changes of the horizontal aim before the first shot.
    pub corrections: u8,
    /// Angle to the head at the first shot.
    pub err_at_shot: Option<f32>,
    pub shots: u16,
    pub hits: u16,
    pub head_hits: u16,
    pub damage: u16,
    pub speed_at_contact: f32,
    pub enemy_speed_at_contact: f32,
    pub speed_at_first_shot: Option<f32>,
    pub first_shot_accurate: Option<bool>,
    pub role: Role,
    /// Player was flashed at contact (flash time left > 0.5 s).
    pub flashed: bool,
    pub enemy_hp_at_contact: u8,
    pub hp_at_contact: u8,
    /// The last flash of the player's team (his own included) that popped near the enemy right before contact.
    pub team_flash: Option<TeamFlash>,
    /// Seconds of blindness the enemy had left at contact.
    pub enemy_blind_secs: f32,
    /// Nearest living teammate at contact and the distance to him; None if the player was the last one.
    pub mate: Option<(Pid, f32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TeamFlash {
    pub by: Pid,
    /// From the pop (not from the throw) to contact.
    pub secs_before: f32,
}

impl Duel {
    pub fn mate_near(&self) -> bool {
        self.mate.is_some_and(|m| m.1 <= super::positioning::ALONE)
    }
}

/// A flash helps a fight that starts this soon after it popped.
pub const FLASH_SECS: f32 = 3.0;
/// Farther from the enemy than this a flash was meant for somebody else.
const FLASH_REACH: f32 = 1500.0;

fn team_flash(c: &Ctx, p: Pid, e: Pid, round: u16, f: usize) -> Option<TeamFlash> {
    let tick = c.tl.ticks[f];
    let enemy = c.track(e).pos(f);
    c.m.events
        .utility
        .iter()
        .filter(|u| u.kind == GrenadeKind::Flash && u.phase == UtilPhase::Detonate && u.round == round)
        .filter(|u| u.tick <= tick && (tick - u.tick) as f32 <= FLASH_SECS * TICKRATE && u.pos.dist(&enemy) <= FLASH_REACH)
        .filter_map(|u| u.thrower.filter(|&t| t == p || c.teammates(t, p, round)).map(|t| (u.tick, t)))
        .max_by_key(|x| x.0)
        .map(|(t, by)| TeamFlash { by, secs_before: (tick - t) as f32 / TICKRATE })
}

/// Seconds of blindness left for `p` at `tick` (0 if not flashed).
pub fn blinded_at(c: &Ctx, p: Pid, tick: i32) -> f32 {
    c.m.events
        .blinds
        .iter()
        .filter(|b| b.victim == p && b.tick <= tick)
        .map(|b| b.duration - (tick - b.tick) as f32 / TICKRATE)
        .fold(0.0f32, f32::max)
}

#[derive(Clone, Copy)]
struct FightEv {
    tick: i32,
    attacker: Pid,
    kill: bool,
}

pub fn find(c: &Ctx) -> Vec<Duel> {
    let m = c.m;
    let mut out = vec![];
    for r in &m.rounds {
        // fight events of the round, grouped by unordered pair
        let mut by_pair: std::collections::BTreeMap<(Pid, Pid), Vec<FightEv>> = Default::default();
        for h in m.events.hurts.iter().filter(|h| h.round == r.num) {
            let Some(a) = h.attacker else { continue };
            if a == h.victim || !c.enemies(a, h.victim, r.num) || !weapons::info(&h.weapon).class.is_gun() && weapons::info(&h.weapon).class != weapons::Class::Knife
            {
                continue;
            }
            by_pair.entry((a.min(h.victim), a.max(h.victim))).or_default().push(FightEv { tick: h.tick, attacker: a, kill: false });
        }
        for k in m.events.kills.iter().filter(|k| k.round == r.num) {
            let Some(a) = k.attacker else { continue };
            if a == k.victim || !c.enemies(a, k.victim, r.num) {
                continue;
            }
            by_pair.entry((a.min(k.victim), a.max(k.victim))).or_default().push(FightEv { tick: k.tick, attacker: a, kill: true });
        }
        for ((p1, p2), mut evs) in by_pair {
            evs.sort_by_key(|e| (e.tick, e.kill));
            let gap = (GAP_SECS * TICKRATE) as i32;
            let mut groups: Vec<Vec<FightEv>> = vec![];
            for e in evs {
                match groups.last_mut() {
                    Some(g) if e.tick - g.last().unwrap().tick <= gap => g.push(e),
                    _ => groups.push(vec![e]),
                }
            }
            for g in groups {
                for (p, e) in [(p1, p2), (p2, p1)] {
                    if let Some(d) = duel(c, r, p, e, &g) {
                        out.push(d);
                    }
                }
            }
        }
    }
    out.sort_by_key(|d| (d.contact_tick, d.player));
    out
}

/// Start of the stretch in which `target` was visible to `viewer`, ending at or just before `until`.
fn contact(c: &Ctx, viewer: Pid, target: Pid, until: i32, r: &Round) -> Option<i32> {
    let tl = c.tl;
    let from = (until - (LOOKBACK_SECS * TICKRATE) as i32).max(r.freeze_end);
    let range = tl.frame_range(from, until);
    if range.is_empty() {
        return None;
    }
    let t = c.track(target);
    let bit = 1u32 << viewer;
    // walk back from `until` while visible (allowing short gaps)
    let mut last_vis: Option<usize> = None;
    let mut gap = 0usize;
    for f in range.clone().rev() {
        if t.spotted_by[f] & bit != 0 {
            last_vis = Some(f);
            gap = 0;
        } else if last_vis.is_some() {
            gap += 1;
            if gap > VIS_GAP_FRAMES {
                break;
            }
        } else if range.end - f > 64 {
            // not visible at all in the last second before the event
            return None;
        }
    }
    last_vis.map(|f| tl.ticks[f])
}

/// Half-angle of the "attention" cone: the enemy counts as noticed once he is visible and this close
/// to where the player is looking.
const NOTICE_DEG: f32 = 30.0;
/// Differences smaller than this (≈ 60 ms) are a tie.
const SIMULTANEOUS_TICKS: i32 = 4;

/// First tick in [from, until] at which `target` is visible to `viewer` and within NOTICE_DEG of his view.
fn noticed(c: &Ctx, viewer: Pid, target: Pid, from: i32, until: i32) -> Option<i32> {
    let bit = 1u32 << viewer;
    let tt = c.track(target);
    for f in c.tl.frame_range(from, until) {
        if tt.spotted_by[f] & bit == 0 || !c.alive(viewer, f) || !c.alive(target, f) {
            continue;
        }
        let (yaw, pitch) = c.view(viewer, f);
        let ang = angle_to(yaw, pitch, c.eye(viewer, f), c.head(target, f));
        if ang.is_finite() && ang <= NOTICE_DEG {
            return Some(c.tl.ticks[f]);
        }
    }
    None
}

fn duel(c: &Ctx, r: &Round, p: Pid, e: Pid, g: &[FightEv]) -> Option<Duel> {
    let tl = c.tl;
    let first = g.first()?.tick;
    let end = g.last()?.tick;
    // first shot of p in the fight window counts as an event too: the duel may start with misses
    let shots_p: Vec<&Shot> = c
        .m
        .events
        .shots
        .iter()
        .filter(|s| s.shooter == p && s.tick >= first - (1.5 * TICKRATE) as i32 && s.tick <= end && weapons::info(&s.weapon).class.is_gun())
        .collect();
    let anchor = shots_p.first().map(|s| s.tick.min(first)).unwrap_or(first);
    let spotted = contact(c, p, e, anchor, r);
    let contact_tick = spotted.unwrap_or(anchor);
    let f0 = c.frame(contact_tick)?;
    if !c.alive(p, f0) {
        return None;
    }
    let tp = c.track(p);
    let te = c.track(e);
    let eye = c.eye(p, f0);
    let head = c.head(e, f0);
    if !eye.is_valid() || !head.is_valid() {
        return None;
    }
    let (yaw, pitch) = c.view(p, f0);
    let xhair_ok = yaw.is_finite() && pitch.is_finite();
    let (ey, ep) = if xhair_ok { aim_error(yaw, pitch, eye, head) } else { (f32::NAN, f32::NAN) };

    let outcome = if g.iter().any(|x| x.kill && x.attacker == p) {
        Outcome::Won
    } else if g.iter().any(|x| x.kill && x.attacker == e) {
        Outcome::Lost
    } else {
        Outcome::Draw
    };
    // Visibility from the radar mask is symmetric (both become visible on the same tick), so "who saw
    // first" is who first had the other inside his field of view while visible.
    let saw_first = {
        let start = [spotted, contact(c, e, p, anchor.max(first), r)].into_iter().flatten().min().unwrap_or(contact_tick);
        match (noticed(c, p, e, start, end), noticed(c, e, p, start, end)) {
            (Some(a), Some(b)) if (a - b).abs() >= SIMULTANEOUS_TICKS => Some(a < b),
            (Some(_), None) => Some(true),
            (None, Some(_)) => Some(false),
            _ => None,
        }
    };

    // shots after contact
    let my_shots: Vec<&Shot> = c
        .m
        .events
        .shots
        .iter()
        .filter(|s| s.shooter == p && s.tick >= contact_tick && s.tick <= end + 16 && weapons::info(&s.weapon).class.is_gun())
        .collect();
    let first_shot = my_shots.first().map(|s| s.tick);
    let hurts: Vec<&Hurt> =
        c.m.events.hurts.iter().filter(|h| h.attacker == Some(p) && h.victim == e && h.tick >= contact_tick && h.tick <= end).collect();
    let ttd = hurts.first().map(|h| Ctx::ms(h.tick - contact_tick));
    let ttk = g.iter().find(|x| x.kill && x.attacker == p).map(|x| Ctx::ms(x.tick - contact_tick));

    // flick: view path from contact to first shot
    let (mut flick_deg, mut flick_peak, mut corrections, mut err_at_shot) = (None, None, 0u8, None);
    let mut speed_at_first_shot = None;
    let mut first_shot_accurate = None;
    if let Some(fs) = first_shot
        && let Some(f1) = c.frame(fs) {
            let mut total = 0.0f32;
            let mut peak = 0.0f32;
            let mut last_sign = 0.0f32;
            for f in f0 + 1..=f1 {
                let dy = angle_diff(tp.yaw[f], tp.yaw[f - 1]);
                let dp = tp.pitch[f] - tp.pitch[f - 1];
                if !dy.is_finite() || !dp.is_finite() {
                    continue;
                }
                let d = (dy * dy + dp * dp).sqrt();
                let dt = (tl.ticks[f] - tl.ticks[f - 1]).max(1) as f32;
                total += d;
                peak = peak.max(d * TICKRATE / dt);
                if dy.abs() > 0.15 {
                    let s = dy.signum();
                    if last_sign != 0.0 && s != last_sign {
                        corrections = corrections.saturating_add(1);
                    }
                    last_sign = s;
                }
            }
            if f1 > f0 {
                flick_deg = Some(total);
                flick_peak = Some(peak);
            }
            let eye1 = c.eye(p, f1);
            let head1 = c.head(e, f1);
            if tp.yaw[f1].is_finite() && eye1.is_valid() && head1.is_valid() {
                err_at_shot = Some(angle_to(tp.yaw[f1], tp.pitch[f1], eye1, head1));
            }
            let sp = tl.speed2d(p, f1);
            speed_at_first_shot = Some(sp);
            let w = c.weapon(p, f1);
            first_shot_accurate = Some(sp <= weapons::accurate_speed(w, tp.has(f1, flag::SCOPED)) && !tp.has(f1, flag::AIRBORNE));
        }

    let sp = tl.speed2d(p, f0);
    let esp = tl.speed2d(e, f0);
    let role = match (sp > MOVING, esp > MOVING) {
        (true, false) => Role::Peeker,
        (false, true) => Role::Holder,
        (true, true) => Role::Both,
        (false, false) => Role::Static,
    };
    let weapon = weapons::display(c.weapon(p, f0));
    let enemy_weapon = weapons::display(c.weapon(e, f0));

    Some(Duel {
        round: r.num,
        player: p,
        enemy: e,
        contact_tick,
        first_event_tick: first,
        end_tick: end,
        contact_from_spotting: spotted.is_some(),
        outcome,
        saw_first,
        distance: eye.dist(&head),
        weapon,
        enemy_weapon,
        xhair: if xhair_ok { Some(angle_to(yaw, pitch, eye, head)) } else { None },
        xhair_yaw: ey.is_finite().then_some(ey),
        xhair_pitch: ep.is_finite().then_some(ep),
        reaction_ms: first_shot.map(|t| Ctx::ms(t - contact_tick)).filter(|_| spotted.is_some()),
        ttd_ms: ttd.filter(|_| spotted.is_some()),
        ttk_ms: ttk.filter(|_| spotted.is_some()),
        flick_deg,
        flick_peak,
        corrections,
        err_at_shot,
        shots: my_shots.len() as u16,
        hits: hurts.len() as u16,
        head_hits: hurts.iter().filter(|h| h.hitgroup == HitGroup::Head).count() as u16,
        damage: hurts.iter().map(|h| h.dmg).sum::<i32>() as u16,
        speed_at_contact: sp,
        enemy_speed_at_contact: esp,
        speed_at_first_shot,
        first_shot_accurate,
        role,
        flashed: blinded_at(c, p, contact_tick) > 0.5,
        enemy_hp_at_contact: te.health[f0],
        hp_at_contact: tp.health[f0],
        team_flash: team_flash(c, p, e, r.num, f0),
        enemy_blind_secs: blinded_at(c, e, contact_tick),
        mate: c.mates(p, r.num, f0).first().copied(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Players 0 and 1 against 2 and 3, each standing still 300 units further along x than the previous one.
    fn still() -> MatchData {
        let mut m = MatchData::default();
        let n = 1000;
        for i in 0..4u8 {
            m.players.push(Player { steamid: i as u64 + 1, name: format!("p{i}"), team: Some(if i < 2 { Team::A } else { Team::B }) });
            let mut t = Track::with_len(n, false);
            t.x = vec![i as f32 * 300.0; n];
            t.y = vec![0.0; n];
            t.z = vec![0.0; n];
            t.flags = vec![flag::ALIVE; n];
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
            sides: vec![Some(Side::CT), Some(Side::CT), Some(Side::T), Some(Side::T)],
            score_after: [0, 0],
            equip: vec![0; 4],
            money: vec![0; 4],
        });
        m
    }

    fn flash(m: &mut MatchData, tick: i32, by: Pid, x: f32) {
        m.events.utility.push(UtilEvent { tick, round: 1, kind: GrenadeKind::Flash, phase: UtilPhase::Detonate, thrower: Some(by), pos: Vec3::new(x, 0.0, 0.0), entity_id: None });
    }

    #[test]
    fn team_flash_is_recent_near_the_enemy_and_ours() {
        let mut m = still();
        let at = |m: &MatchData| team_flash(&Ctx::new(m), 0, 2, 1, 500);
        assert_eq!(at(&m), None);
        flash(&mut m, 500 - 64 * 3 - 1, 1, 600.0); // too early
        flash(&mut m, 450, 1, 5000.0); // the other end of the map
        flash(&mut m, 460, 3, 600.0); // the enemy's own
        flash(&mut m, 501, 1, 600.0); // after contact
        assert_eq!(at(&m), None);
        flash(&mut m, 372, 0, 600.0);
        assert_eq!(at(&m), Some(TeamFlash { by: 0, secs_before: 2.0 }));
        flash(&mut m, 436, 1, 600.0); // the latest one counts
        assert_eq!(at(&m), Some(TeamFlash { by: 1, secs_before: 1.0 }));
    }

    #[test]
    fn mates_are_living_teammates() {
        let mut m = still();
        assert_eq!(Ctx::new(&m).mates(0, 1, 500), [(1, 300.0)]);
        m.timeline.tracks[1].flags[500] = 0;
        assert!(Ctx::new(&m).mates(0, 1, 500).is_empty());
    }
}
