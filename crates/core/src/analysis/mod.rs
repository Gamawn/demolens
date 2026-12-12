//! Analysis of a parsed match. Everything is computed for all players, so each one can be compared with
//! the other nine in the same match and with his own history.

pub mod aim;
pub mod basic;
pub mod duels;
pub mod economy;
pub mod geom;
pub mod insights;
pub mod movement;
pub mod positioning;
pub mod utility;
pub mod weapons;

use crate::demo::model::*;
use serde::{Deserialize, Serialize};

/// Bump when the analysis changes: stored analyses of an older version are recomputed.
pub const VERSION: u32 = 7;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Analysis {
    pub version: u32,
    pub has_inputs: bool,
    pub players: Vec<PlayerReport>,
    pub duels: Vec<duels::Duel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerReport {
    pub pid: Pid,
    pub name: String,
    pub basic: basic::Basic,
    pub movement: movement::Movement,
    pub aim: aim::Aim,
    pub positioning: positioning::Positioning,
    pub utility: utility::Utility,
    pub economy: economy::Economy,
    pub shots: Vec<movement::ShotRec>,
    pub insights: Vec<insights::Insight>,
}

impl Analysis {
    pub fn player(&self, p: Pid) -> Option<&PlayerReport> {
        self.players.iter().find(|r| r.pid == p)
    }
    pub fn duels_of(&self, p: Pid) -> impl Iterator<Item = &duels::Duel> {
        self.duels.iter().filter(move |d| d.player == p)
    }
}

/// Shared lookups for all analysis passes.
pub struct Ctx<'a> {
    pub m: &'a MatchData,
    pub tl: &'a Timeline,
    pub n: usize,
}

impl<'a> Ctx<'a> {
    pub fn new(m: &'a MatchData) -> Self {
        Ctx { m, tl: &m.timeline, n: m.players.len() }
    }
    pub fn frame(&self, tick: i32) -> Option<usize> {
        self.tl.frame_near(tick, 4)
    }
    pub fn track(&self, p: Pid) -> &Track {
        &self.tl.tracks[p as usize]
    }
    pub fn side(&self, p: Pid, round: u16) -> Option<Side> {
        self.m.side_of(p, round)
    }
    pub fn enemies(&self, a: Pid, b: Pid, round: u16) -> bool {
        match (self.side(a, round), self.side(b, round)) {
            (Some(x), Some(y)) => x != y,
            _ => a != b,
        }
    }
    pub fn teammates(&self, a: Pid, b: Pid, round: u16) -> bool {
        a != b && matches!((self.side(a, round), self.side(b, round)), (Some(x), Some(y)) if x == y)
    }
    pub fn alive(&self, p: Pid, f: usize) -> bool {
        self.tl.tracks[p as usize].alive(f)
    }
    /// Living teammates of `p` at frame `f` with the distance to him, the nearest first.
    pub fn mates(&self, p: Pid, round: u16, f: usize) -> Vec<(Pid, f32)> {
        let me = self.track(p).pos(f);
        let mut v: Vec<(Pid, f32)> = (0..self.n as Pid)
            .filter(|&q| self.teammates(p, q, round) && self.alive(q, f))
            .map(|q| (q, self.track(q).pos(f).dist(&me)))
            .filter(|x| x.1.is_finite())
            .collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        v
    }
    /// Eye position (origin + eye height for the current duck amount).
    pub fn eye(&self, p: Pid, f: usize) -> Vec3 {
        let t = self.track(p);
        let mut v = t.pos(f);
        v.z += geom::eye_height(t.duck[f] as f32 / 255.0);
        v
    }
    pub fn head(&self, p: Pid, f: usize) -> Vec3 {
        let mut v = self.eye(p, f);
        v.z -= geom::HEAD_DROP;
        v
    }
    pub fn view(&self, p: Pid, f: usize) -> (f32, f32) {
        let t = self.track(p);
        (t.yaw[f], t.pitch[f])
    }
    pub fn weapon(&self, p: Pid, f: usize) -> &str {
        self.m.string(self.track(p).weapon[f])
    }
    pub fn ms(ticks: i32) -> f32 {
        ticks as f32 * 1000.0 / TICKRATE
    }
}

pub fn analyze(m: &MatchData) -> Analysis {
    let ctx = Ctx::new(m);
    let duels = duels::find(&ctx);
    let shots = movement::shots(&ctx);
    let basics = basic::compute(&ctx);
    let mut players = vec![];
    for p in 0..ctx.n as Pid {
        let my_duels: Vec<&duels::Duel> = duels.iter().filter(|d| d.player == p).collect();
        let my_shots: Vec<movement::ShotRec> = shots.iter().filter(|s| s.player == p).cloned().collect();
        players.push(PlayerReport {
            pid: p,
            name: m.players[p as usize].name.clone(),
            basic: basics[p as usize].clone(),
            movement: movement::compute(&ctx, p, &my_shots, &my_duels),
            aim: aim::compute(&ctx, p, &my_shots, &my_duels),
            positioning: positioning::compute(&ctx, p),
            utility: utility::compute(&ctx, p),
            economy: economy::compute(&ctx, p),
            shots: my_shots,
            insights: vec![],
        });
    }
    let all = players.clone();
    for r in players.iter_mut() {
        r.insights = insights::compute(&ctx, r, &all, &duels);
    }
    Analysis { version: VERSION, has_inputs: m.timeline.has_inputs, players, duels }
}
