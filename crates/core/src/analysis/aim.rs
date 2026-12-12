//! Aim: crosshair placement, reaction, flicks, accuracy by bullet, recoil control, hit groups,
//! AWP habits, time spent flashed, and an estimate of in-game sensitivity from mouse deltas.

use super::duels::{Duel, Outcome};
use super::geom::{angle_diff, angle_to, mean, median, pct};
use super::movement::ShotRec;
use super::{Ctx, weapons};
use crate::demo::model::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Bucket {
    pub shots: u32,
    pub hits: u32,
    pub head: u32,
}

impl Bucket {
    pub fn acc(&self) -> f32 {
        pct(self.hits as usize, self.shots as usize)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Sens {
    /// Degrees of yaw per mouse count = sensitivity * m_yaw (0.022).
    pub deg_per_count: f32,
    pub sensitivity: f32,
    pub samples: u32,
    /// Spread of the estimate (relative MAD), lower is more reliable.
    pub spread: f32,
    /// cm per 360°, if DPI is known.
    pub cm360: Option<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Aim {
    pub duels: u32,
    pub duels_won: u32,
    pub duels_with_contact: u32,
    pub xhair_median: Option<f32>,
    pub xhair_yaw_median: Option<f32>,
    /// Median signed pitch error: positive = crosshair below the head.
    pub xhair_pitch_median: Option<f32>,
    pub xhair_good_pct: Option<f32>,
    pub reaction_median_ms: Option<f32>,
    pub ttd_median_ms: Option<f32>,
    pub ttk_median_ms: Option<f32>,
    pub flick_peak_median: Option<f32>,
    pub corrections_mean: Option<f32>,
    pub err_at_shot_median: Option<f32>,
    /// Share of decided duels (not a tie) in which the player noticed the enemy first.
    pub saw_first_pct: Option<f32>,
    #[serde(default)]
    pub saw_first_decided: u32,
    pub won_when_saw_first_pct: Option<f32>,
    /// [1st bullet, 2-4, 5-9, 10+]
    pub by_bullet: [Bucket; 4],
    pub hits_total: u32,
    pub head_hits: u32,
    pub hitgroups: Vec<(String, u32)>,
    /// Median distance from the enemy's head to where the punch-compensated aim pointed, during sprays (deg).
    pub spray_err_median: Option<f32>,
    pub spray_samples: u32,
    pub awp_shots: u32,
    pub awp_hits: u32,
    pub awp_noscope: u32,
    pub awp_moving: u32,
    pub awp_scope_to_shot_ms: Option<f32>,
    pub blind_secs: f32,
    pub deaths_flashed: u32,
    pub sens: Option<Sens>,
}

pub fn compute(c: &Ctx, p: Pid, shots: &[ShotRec], duels: &[&Duel]) -> Aim {
    let mut a = Aim { duels: duels.len() as u32, ..Default::default() };
    a.duels_won = duels.iter().filter(|d| d.outcome == Outcome::Won).count() as u32;
    let contact: Vec<&&Duel> = duels.iter().filter(|d| d.contact_from_spotting).collect();
    a.duels_with_contact = contact.len() as u32;
    let mut xh: Vec<f32> = contact.iter().filter_map(|d| d.xhair).collect();
    a.xhair_median = median(&mut xh);
    a.xhair_yaw_median = median(&mut contact.iter().filter_map(|d| d.xhair_yaw.map(f32::abs)).collect::<Vec<_>>());
    a.xhair_pitch_median = median(&mut contact.iter().filter_map(|d| d.xhair_pitch).collect::<Vec<_>>());
    if !xh.is_empty() {
        a.xhair_good_pct = Some(pct(xh.iter().filter(|&&x| x <= 5.0).count(), xh.len()));
    }
    // reactions faster than 80 ms are pre-fires/spams, slower than 1.5 s are not reactions
    a.reaction_median_ms =
        median(&mut contact.iter().filter_map(|d| d.reaction_ms).filter(|&r| (80.0..=1500.0).contains(&r)).collect::<Vec<_>>());
    a.ttd_median_ms = median(&mut contact.iter().filter_map(|d| d.ttd_ms).filter(|&r| r <= 3000.0).collect::<Vec<_>>());
    a.ttk_median_ms = median(&mut contact.iter().filter_map(|d| d.ttk_ms).filter(|&r| r <= 4000.0).collect::<Vec<_>>());
    a.flick_peak_median = median(&mut contact.iter().filter_map(|d| d.flick_peak).collect::<Vec<_>>());
    a.corrections_mean = mean(&contact.iter().filter(|d| d.reaction_ms.is_some()).map(|d| d.corrections as f32).collect::<Vec<_>>());
    a.err_at_shot_median = median(&mut contact.iter().filter_map(|d| d.err_at_shot).collect::<Vec<_>>());
    // over all duels, not only those with radar contact: a duel with no contact on your side is
    // exactly the case where the enemy saw you first (from behind, through a gap the mask missed)
    let sf: Vec<&&Duel> = duels.iter().filter(|d| d.saw_first.is_some()).collect();
    a.saw_first_decided = sf.len() as u32;
    if sf.len() >= 3 {
        let first: Vec<&&Duel> = sf.iter().filter(|d| d.saw_first == Some(true)).copied().collect();
        a.saw_first_pct = Some(pct(first.len(), sf.len()));
        let decided = first.iter().filter(|d| d.outcome != Outcome::Draw).count();
        if decided > 0 {
            a.won_when_saw_first_pct = Some(pct(first.iter().filter(|d| d.outcome == Outcome::Won).count(), decided));
        }
    }

    for s in shots {
        let b = match s.spray_idx {
            1 => 0,
            2..=4 => 1,
            5..=9 => 2,
            _ => 3,
        };
        a.by_bullet[b].shots += 1;
        if s.hit {
            a.by_bullet[b].hits += 1;
        }
        if s.head {
            a.by_bullet[b].head += 1;
        }
    }

    let mut groups: std::collections::BTreeMap<&'static str, u32> = Default::default();
    for h in c.m.events.hurts.iter().filter(|h| h.attacker == Some(p) && h.victim != p && weapons::info(&h.weapon).class.is_gun()) {
        if !c.enemies(p, h.victim, h.round) {
            continue;
        }
        a.hits_total += 1;
        if h.hitgroup == HitGroup::Head {
            a.head_hits += 1;
        }
        *groups.entry(h.hitgroup.label_ru()).or_default() += 1;
    }
    let mut g: Vec<(String, u32)> = groups.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    g.sort_by_key(|x| std::cmp::Reverse(x.1));
    a.hitgroups = g;

    spray_control(c, p, shots, &mut a);
    awp(c, p, shots, &mut a);

    for b in c.m.events.blinds.iter().filter(|b| b.victim == p) {
        a.blind_secs += b.duration;
    }
    for k in c.m.rounds.iter().flat_map(|r| c.m.kills_of(r)).filter(|k| k.victim == p) {
        if super::duels::blinded_at(c, p, k.tick) > 0.3 {
            a.deaths_flashed += 1;
        }
    }
    a.sens = sensitivity(c, p);
    a
}

/// During sprays at a visible enemy, how far the recoil-compensated aim (view + 2 × aim punch) was from
/// the head. Small = good recoil control.
fn spray_control(c: &Ctx, p: Pid, shots: &[ShotRec], a: &mut Aim) {
    let t = c.track(p);
    let mut errs = vec![];
    for s in shots.iter().filter(|s| s.spray_idx >= 3 && matches!(weapons::info(&s.weapon).class, weapons::Class::Rifle | weapons::Class::Smg | weapons::Class::Mg)) {
        let Some(f) = c.frame(s.tick) else { continue };
        // the nearest visible enemy to the aim direction
        let eye = c.eye(p, f);
        let yaw = t.yaw[f] + 2.0 * t.punch_yaw[f];
        let pitch = t.pitch[f] + 2.0 * t.punch_pitch[f];
        let mut best: Option<f32> = None;
        for e in 0..c.n as Pid {
            if !c.enemies(p, e, s.round) || !c.alive(e, f) || c.track(e).spotted_by[f] & (1 << p) == 0 {
                continue;
            }
            let ang = angle_to(yaw, pitch, eye, c.head(e, f));
            if ang.is_finite() && best.is_none_or(|b| ang < b) {
                best = Some(ang);
            }
        }
        if let Some(b) = best.filter(|&b| b < 15.0) {
            errs.push(b);
        }
    }
    a.spray_samples = errs.len() as u32;
    a.spray_err_median = median(&mut errs);
}

fn awp(c: &Ctx, p: Pid, shots: &[ShotRec], a: &mut Aim) {
    let t = c.track(p);
    let tl = c.tl;
    let mut scope_times = vec![];
    for s in shots.iter().filter(|s| s.weapon == "AWP") {
        a.awp_shots += 1;
        if s.hit {
            a.awp_hits += 1;
        }
        if !s.scoped {
            a.awp_noscope += 1;
        }
        if !s.accurate {
            a.awp_moving += 1;
        }
        if s.scoped
            && let Some(f) = c.frame(s.tick) {
                // last scoped frame before the shot, then back to where the scope went on
                let start = f.saturating_sub(192);
                if let Some(last) = (f.saturating_sub(3)..=f).rev().find(|&i| t.has(i, flag::SCOPED))
                    && let Some(fs) = (start..=last).rev().find(|&i| !t.has(i, flag::SCOPED)) {
                        scope_times.push(Ctx::ms(tl.ticks[f] - tl.ticks[fs + 1]));
                    }
            }
    }
    a.awp_scope_to_shot_ms = median(&mut scope_times);
}

/// In-game sensitivity from mouse counts vs. view rotation: Δyaw = -dx · sens · 0.022 (unscoped).
/// The user command may be applied a tick earlier or later than recorded, so the best of a few
/// alignments is used.
fn sensitivity(c: &Ctx, p: Pid) -> Option<Sens> {
    let t = c.track(p);
    if !t.has_inputs() {
        return None;
    }
    let n = t.len();
    let mut best: Option<Sens> = None;
    for lag in -2i64..=2 {
        let mut ratios = vec![];
        for f in 3..n.saturating_sub(3) {
            let g = (f as i64 + lag) as usize;
            if !t.alive(f) || t.has(f, flag::SCOPED) || c.tl.ticks[f] - c.tl.ticks[f - 1] != 1 {
                continue;
            }
            let dx = t.mouse_dx[g] as f32;
            if dx.abs() < 4.0 {
                continue;
            }
            let dyaw = angle_diff(t.yaw[f], t.yaw[f - 1]);
            if !dyaw.is_finite() || dyaw.abs() < 0.02 || dyaw.signum() == dx.signum() {
                continue;
            }
            ratios.push(dyaw.abs() / dx.abs());
        }
        if ratios.len() < 200 {
            continue;
        }
        let med = median(&mut ratios.clone())?;
        let mut dev: Vec<f32> = ratios.iter().map(|r| (r - med).abs()).collect();
        let mad = median(&mut dev)? / med;
        if best.as_ref().is_none_or(|b| mad < b.spread) {
            best = Some(Sens { deg_per_count: med, sensitivity: med / 0.022, samples: ratios.len() as u32, spread: mad, cm360: None });
        }
    }
    best.filter(|b| b.spread < 0.35)
}

/// cm/360 for a sensitivity estimate and a mouse DPI.
pub fn cm360(deg_per_count: f32, dpi: u32) -> Option<f32> {
    if dpi == 0 || deg_per_count <= 0.0 {
        return None;
    }
    let counts = 360.0 / deg_per_count;
    Some(counts / dpi as f32 * 2.54)
}
