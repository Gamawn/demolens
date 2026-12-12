//! Movement: speed at every shot (first-bullet accuracy), counter-strafing, shooting in the air or
//! crouched, how the round is spent (running, walking, standing), peek speed.

use super::duels::{Duel, Role};
use super::geom::{local_velocity, median, pct};
use super::{Ctx, weapons};
use crate::demo::model::*;
use serde::{Deserialize, Serialize};

/// Consecutive shots of one weapon closer than this form one spray.
const SPRAY_GAP: i32 = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShotRec {
    pub player: Pid,
    pub tick: i32,
    pub round: u16,
    pub weapon: String,
    pub speed: f32,
    pub accurate: bool,
    pub airborne: bool,
    pub crouched: bool,
    pub scoped: bool,
    /// 1 = first bullet of a spray.
    pub spray_idx: u16,
    pub hit: bool,
    pub head: bool,
    pub acc_penalty: f32,
    /// First bullets fired right after moving: how the stop went.
    pub stop: Option<Stop>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stop {
    /// Speed before stopping.
    pub from_speed: f32,
    /// From last full-speed frame to accurate speed (None if still too fast at the shot).
    pub decel_ms: Option<f32>,
    /// From reaching accurate speed to the shot.
    pub delay_ms: Option<f32>,
    /// The opposite movement key was pressed while stopping (needs input data).
    pub counter_key: Option<bool>,
    /// Both opposite keys held at the same time while stopping, ms.
    pub overlap_ms: Option<f32>,
}

impl Stop {
    pub fn quality(&self) -> StopQuality {
        match (self.decel_ms, self.delay_ms) {
            (None, _) => StopQuality::Moving,
            (Some(d), Some(w)) if d <= 110.0 && w <= 160.0 => StopQuality::Good,
            (Some(_), Some(w)) if w > 300.0 => StopQuality::Late,
            _ => StopQuality::Slow,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StopQuality {
    /// Quick stop, shot right away.
    Good,
    /// Slow stop (released the key instead of counter-strafing).
    Slow,
    /// Stopped and waited long.
    Late,
    /// Shot while still moving too fast.
    Moving,
}

impl StopQuality {
    pub fn label_ru(self) -> &'static str {
        match self {
            StopQuality::Good => "чистый контр-стрейф",
            StopQuality::Slow => "медленная остановка",
            StopQuality::Late => "остановился и ждал",
            StopQuality::Moving => "выстрел в движении",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Movement {
    pub gun_shots: u32,
    pub first_shots: u32,
    pub first_shots_accurate: u32,
    pub first_shots_moving: u32,
    pub first_shots_air: u32,
    pub accurate_first_pct: f32,
    pub stops: u32,
    pub stops_good: u32,
    pub stops_slow: u32,
    pub stops_late: u32,
    pub stops_moving: u32,
    pub decel_ms_median: Option<f32>,
    pub delay_ms_median: Option<f32>,
    pub counter_key_pct: Option<f32>,
    pub overlap_ms_median: Option<f32>,
    pub crouch_shots: u32,
    pub air_shots: u32,
    pub time_run_pct: f32,
    pub time_walk_pct: f32,
    pub time_crouch_pct: f32,
    pub time_still_pct: f32,
    pub avg_speed: f32,
    pub peek_speed_median: Option<f32>,
    pub peeks: u32,
    pub peeks_won: u32,
    pub holds: u32,
    pub holds_won: u32,
    pub duel_first_shot_accurate_pct: Option<f32>,
    pub deaths_moving: u32,
    pub deaths_without_gun: u32,
    pub deaths: u32,
}

/// Every gun shot of every player, with movement state and hit/miss.
pub fn shots(c: &Ctx) -> Vec<ShotRec> {
    let m = c.m;
    let tl = c.tl;
    // hurts by attacker, for hit attribution
    let mut hurts_by: Vec<Vec<&Hurt>> = vec![vec![]; c.n];
    for h in &m.events.hurts {
        if let Some(a) = h.attacker
            && a != h.victim {
                hurts_by[a as usize].push(h);
            }
    }
    let mut used: Vec<Vec<bool>> = hurts_by.iter().map(|v| vec![false; v.len()]).collect();
    let mut out = vec![];
    let mut last: Vec<Option<(i32, String, u16)>> = vec![None; c.n];
    for s in &m.events.shots {
        let inf = weapons::info(&s.weapon);
        if !inf.class.is_gun() {
            continue;
        }
        let p = s.shooter;
        let Some(f) = c.frame(s.tick) else { continue };
        let t = c.track(p);
        let wkey = weapons::hit_key(&s.weapon);
        let idx = match &last[p as usize] {
            Some((lt, lw, li)) if *lw == wkey && s.tick - lt <= SPRAY_GAP => li + 1,
            _ => 1,
        };
        last[p as usize] = Some((s.tick, wkey.clone(), idx));
        let speed = tl.speed2d(p, f);
        // a bolt-action shot drops the scope on the same tick: look at the frames just before it
        let scoped = (f.saturating_sub(3)..=f).any(|i| t.has(i, flag::SCOPED));
        let airborne = t.has(f, flag::AIRBORNE);
        let accurate = speed <= weapons::accurate_speed(&s.weapon, scoped) && !airborne;
        // hit: a hurt by this player with this weapon in the same or next tick
        let (mut hit, mut head) = (false, false);
        for (i, h) in hurts_by[p as usize].iter().enumerate() {
            if h.tick < s.tick {
                continue;
            }
            if h.tick > s.tick + 1 {
                break;
            }
            if used[p as usize][i] || weapons::hit_key(&h.weapon) != wkey {
                continue;
            }
            used[p as usize][i] = true;
            hit = true;
            head |= h.hitgroup == HitGroup::Head;
            if inf.class != weapons::Class::Shotgun {
                break;
            }
        }
        let stop = if idx == 1 { stop_at(c, p, f, &s.weapon, scoped) } else { None };
        out.push(ShotRec {
            player: p,
            tick: s.tick,
            round: s.round,
            weapon: weapons::display(&s.weapon),
            speed,
            accurate,
            airborne,
            crouched: t.duck[f] > 200,
            scoped,
            spray_idx: idx,
            hit,
            head,
            acc_penalty: t.acc_penalty[f],
            stop,
        });
    }
    out
}

/// How the player stopped before a first bullet, if he was moving in the half second before it.
fn stop_at(c: &Ctx, p: Pid, f: usize, weapon: &str, scoped: bool) -> Option<Stop> {
    let tl = c.tl;
    let t = c.track(p);
    let start = f.saturating_sub(32);
    let speeds: Vec<f32> = (start..=f).map(|i| tl.speed2d(p, i)).collect();
    let vmax = speeds.iter().copied().fold(0.0f32, f32::max);
    let max_speed = weapons::info(weapon).max_speed;
    if vmax < 0.6 * max_speed {
        return None;
    }
    let thr = weapons::accurate_speed(weapon, scoped);
    // last frame near full speed
    let peak_rel = speeds.iter().rposition(|&v| v >= 0.8 * vmax)?;
    let peak = start + peak_rel;
    let slow = (peak..=f).find(|&i| tl.speed2d(p, i) <= thr);
    let ms = |a: usize, b: usize| Ctx::ms(tl.ticks[b] - tl.ticks[a]);
    let (decel_ms, delay_ms) = match slow {
        Some(s) => (Some(ms(peak, s)), Some(ms(s, f))),
        None => (None, None),
    };
    let (mut counter_key, mut overlap_ms) = (None, None);
    if t.has_inputs() {
        let (vx, vy, _) = tl.velocity(p, peak);
        let (right, fwd) = local_velocity(t.yaw[peak], vx, vy);
        let (opp, same) = if right.abs() >= fwd.abs() {
            if right > 0.0 { (button::LEFT, button::RIGHT) } else { (button::RIGHT, button::LEFT) }
        } else if fwd > 0.0 {
            (button::BACK, button::FORWARD)
        } else {
            (button::FORWARD, button::BACK)
        };
        let end = slow.unwrap_or(f);
        let mut pressed = false;
        let mut overlap = 0;
        for &b in &t.buttons[peak..=end] {
            if b & opp != 0 && b & same == 0 {
                pressed = true;
            }
            if b & opp != 0 && b & same != 0 {
                overlap += 1;
            }
        }
        counter_key = Some(pressed);
        overlap_ms = Some(Ctx::ms(overlap));
    }
    Some(Stop { from_speed: vmax, decel_ms, delay_ms, counter_key, overlap_ms })
}

pub fn compute(c: &Ctx, p: Pid, shots: &[ShotRec], duels: &[&Duel]) -> Movement {
    let tl = c.tl;
    let t = c.track(p);
    let mut mv = Movement { gun_shots: shots.len() as u32, ..Default::default() };
    // first-bullet discipline only where stopping matters (rifles, snipers, SMGs, MGs, Deagle/R8):
    // running with a Glock in the pistol round is a legit tactic, not a mistake
    let firsts: Vec<&ShotRec> = shots.iter().filter(|s| s.spray_idx == 1 && weapons::needs_stop(&s.weapon)).collect();
    mv.first_shots = firsts.len() as u32;
    mv.first_shots_accurate = firsts.iter().filter(|s| s.accurate).count() as u32;
    mv.first_shots_air = firsts.iter().filter(|s| s.airborne).count() as u32;
    mv.first_shots_moving = firsts.iter().filter(|s| !s.accurate && !s.airborne).count() as u32;
    mv.accurate_first_pct = pct(mv.first_shots_accurate as usize, mv.first_shots as usize);
    mv.crouch_shots = shots.iter().filter(|s| s.crouched).count() as u32;
    mv.air_shots = shots.iter().filter(|s| s.airborne).count() as u32;

    let stops: Vec<&Stop> = firsts.iter().filter_map(|s| s.stop.as_ref()).collect();
    mv.stops = stops.len() as u32;
    for s in &stops {
        match s.quality() {
            StopQuality::Good => mv.stops_good += 1,
            StopQuality::Slow => mv.stops_slow += 1,
            StopQuality::Late => mv.stops_late += 1,
            StopQuality::Moving => mv.stops_moving += 1,
        }
    }
    mv.decel_ms_median = median(&mut stops.iter().filter_map(|s| s.decel_ms).collect::<Vec<_>>());
    mv.delay_ms_median = median(&mut stops.iter().filter_map(|s| s.delay_ms).collect::<Vec<_>>());
    let keyed: Vec<bool> = stops.iter().filter_map(|s| s.counter_key).collect();
    if !keyed.is_empty() {
        mv.counter_key_pct = Some(pct(keyed.iter().filter(|&&k| k).count(), keyed.len()));
        mv.overlap_ms_median = median(&mut stops.iter().filter_map(|s| s.overlap_ms).collect::<Vec<_>>());
    }

    // time split while alive inside rounds
    let (mut run, mut walk, mut crouch, mut still, mut total, mut sum_speed) = (0u32, 0u32, 0u32, 0u32, 0u32, 0f32);
    for r in &c.m.rounds {
        for f in tl.frame_range(r.freeze_end, r.end) {
            if !t.alive(f) {
                continue;
            }
            let sp = tl.speed2d(p, f);
            total += 1;
            sum_speed += sp;
            if t.duck[f] > 200 {
                crouch += 1;
            } else if sp < 10.0 {
                still += 1;
            } else if t.has(f, flag::WALKING) || sp < 150.0 {
                walk += 1;
            } else {
                run += 1;
            }
        }
    }
    if total > 0 {
        mv.time_run_pct = pct(run as usize, total as usize);
        mv.time_walk_pct = pct(walk as usize, total as usize);
        mv.time_crouch_pct = pct(crouch as usize, total as usize);
        mv.time_still_pct = pct(still as usize, total as usize);
        mv.avg_speed = sum_speed / total as f32;
    }

    // peeks and holds
    let mut peek_speeds = vec![];
    for d in duels {
        match d.role {
            Role::Peeker => {
                mv.peeks += 1;
                peek_speeds.push(d.speed_at_contact);
                if d.outcome == super::duels::Outcome::Won {
                    mv.peeks_won += 1;
                }
            }
            Role::Holder => {
                mv.holds += 1;
                if d.outcome == super::duels::Outcome::Won {
                    mv.holds_won += 1;
                }
            }
            _ => {}
        }
    }
    mv.peek_speed_median = median(&mut peek_speeds);
    let acc: Vec<bool> = duels.iter().filter_map(|d| d.first_shot_accurate).collect();
    if !acc.is_empty() {
        mv.duel_first_shot_accurate_pct = Some(pct(acc.iter().filter(|&&a| a).count(), acc.len()));
    }

    // deaths
    for k in c.m.rounds.iter().flat_map(|r| c.m.kills_of(r)).filter(|k| k.victim == p) {
        mv.deaths += 1;
        let Some(f) = c.frame(k.tick) else { continue };
        let f = f.saturating_sub(1);
        if tl.speed2d(p, f) > 110.0 {
            mv.deaths_moving += 1;
        }
        let w = k.victim_weapon.clone().unwrap_or_else(|| c.weapon(p, f).to_string());
        if !weapons::info(&w).class.is_gun() {
            mv.deaths_without_gun += 1;
        }
    }
    mv
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(decel: Option<f32>, delay: Option<f32>) -> Stop {
        Stop { from_speed: 250.0, decel_ms: decel, delay_ms: delay, counter_key: None, overlap_ms: None }
    }

    #[test]
    fn stop_classes() {
        assert_eq!(stop(Some(80.0), Some(100.0)).quality(), StopQuality::Good);
        assert_eq!(stop(Some(200.0), Some(100.0)).quality(), StopQuality::Slow);
        assert_eq!(stop(Some(80.0), Some(500.0)).quality(), StopQuality::Late);
        assert_eq!(stop(None, None).quality(), StopQuality::Moving);
    }
}
