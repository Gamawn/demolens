//! In-memory model of one parsed match. Everything the analysis and the GUI need lives here;
//! it is stored compressed per match (see `store::matchfile`).

use serde::{Deserialize, Serialize};

pub const TICKRATE: f32 = 64.0;

/// Index into `MatchData::players`.
pub type Pid = u8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Side {
    T,
    CT,
}

impl Side {
    pub fn from_team_num(n: i64) -> Option<Side> {
        match n {
            2 => Some(Side::T),
            3 => Some(Side::CT),
            _ => None,
        }
    }
    pub fn other(self) -> Side {
        match self {
            Side::T => Side::CT,
            Side::CT => Side::T,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Side::T => "T",
            Side::CT => "CT",
        }
    }
}

/// Team identity that survives the side switch: A started the first real round as CT.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Team {
    A,
    B,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Player {
    pub steamid: u64,
    pub name: String,
    pub team: Option<Team>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Round {
    /// 1-based number among real (non-warmup, non-knife) rounds.
    pub num: u16,
    pub freeze_end: i32,
    pub end: i32,
    /// Last tick of the round's timeline window (end + a few seconds, before the next round).
    pub window_end: i32,
    pub winner: Option<Side>,
    pub reason: String,
    /// Side of each player in this round (index = Pid).
    pub sides: Vec<Option<Side>>,
    /// Score after this round, [team A, team B].
    pub score_after: [u16; 2],
    /// Equipment value at freeze end per player (after buying).
    pub equip: Vec<u16>,
    /// Money at freeze end per player (after buying).
    pub money: Vec<u16>,
}

impl Round {
    pub fn secs(&self, tick: i32) -> f32 {
        (tick - self.freeze_end) as f32 / TICKRATE
    }
    pub fn contains(&self, tick: i32) -> bool {
        tick >= self.freeze_end && tick <= self.window_end
    }
    /// How the round ended, in words.
    pub fn reason_ru(&self) -> &str {
        match self.reason.as_str() {
            "bomb_exploded" => "бомба взорвалась",
            "bomb_defused" => "бомба обезврежена",
            "ct_killed" => "все CT убиты",
            "t_killed" => "все T убиты",
            "time_ran_out" => "время вышло",
            s if s.contains("surrender") => "сдача",
            s => s,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    pub fn nan() -> Self {
        Self::new(f32::NAN, f32::NAN, f32::NAN)
    }
    pub fn is_valid(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
    pub fn dist(&self, o: &Vec3) -> f32 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2) + (self.z - o.z).powi(2)).sqrt()
    }
    pub fn dist2d(&self, o: &Vec3) -> f32 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2)).sqrt()
    }
}

// ---------------------------------------------------------------- events

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerSnap {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Kill {
    pub tick: i32,
    pub round: u16,
    pub attacker: Option<Pid>,
    pub victim: Pid,
    pub assister: Option<Pid>,
    pub weapon: String,
    pub headshot: bool,
    pub penetrated: bool,
    pub noscope: bool,
    pub thrusmoke: bool,
    pub attacker_blind: bool,
    pub flash_assist: bool,
    pub attacker_snap: Option<PlayerSnap>,
    pub victim_snap: Option<PlayerSnap>,
    pub victim_weapon: Option<String>,
    /// What the victim carried when he died (to price unused utility).
    pub victim_inventory: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hurt {
    pub tick: i32,
    pub round: u16,
    pub attacker: Option<Pid>,
    pub victim: Pid,
    pub weapon: String,
    /// Raw damage from the event: not capped by the victim's remaining health.
    pub dmg_health: i32,
    /// Health actually taken away (capped by remaining health): use this for ADR and damage stats.
    pub dmg: i32,
    pub dmg_armor: i32,
    pub health_after: i32,
    pub hitgroup: HitGroup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HitGroup {
    Generic,
    Head,
    Chest,
    Stomach,
    LeftArm,
    RightArm,
    LeftLeg,
    RightLeg,
    Neck,
    Gear,
}

impl HitGroup {
    pub fn from_raw(v: i64) -> Self {
        match v {
            1 => Self::Head,
            2 => Self::Chest,
            3 => Self::Stomach,
            4 => Self::LeftArm,
            5 => Self::RightArm,
            6 => Self::LeftLeg,
            7 => Self::RightLeg,
            8 => Self::Neck,
            10 => Self::Gear,
            _ => Self::Generic,
        }
    }
    pub fn from_name(s: &str) -> Self {
        let s = s.to_ascii_lowercase();
        match s.as_str() {
            "head" => Self::Head,
            "chest" => Self::Chest,
            "stomach" => Self::Stomach,
            "left_arm" | "leftarm" => Self::LeftArm,
            "right_arm" | "rightarm" => Self::RightArm,
            "left_leg" | "leftleg" => Self::LeftLeg,
            "right_leg" | "rightleg" => Self::RightLeg,
            "neck" => Self::Neck,
            "gear" => Self::Gear,
            _ => s.parse::<i64>().map(Self::from_raw).unwrap_or(Self::Generic),
        }
    }
    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Generic => "тело",
            Self::Head => "голова",
            Self::Chest => "грудь",
            Self::Stomach => "живот",
            Self::LeftArm | Self::RightArm => "рука",
            Self::LeftLeg | Self::RightLeg => "нога",
            Self::Neck => "шея",
            Self::Gear => "снаряжение",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shot {
    pub tick: i32,
    pub round: u16,
    pub shooter: Pid,
    pub weapon: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Blind {
    pub tick: i32,
    pub round: u16,
    pub attacker: Option<Pid>,
    pub victim: Pid,
    pub duration: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GrenadeKind {
    Smoke,
    Flash,
    He,
    Molotov,
    Decoy,
}

impl GrenadeKind {
    pub fn from_name(s: &str) -> Option<Self> {
        let s = s.to_ascii_lowercase();
        if s.contains("smoke") {
            Some(Self::Smoke)
        } else if s.contains("flash") {
            Some(Self::Flash)
        } else if s.contains("hegrenade") || s.contains("he_grenade") || s == "he" || s.contains("he grenade") {
            Some(Self::He)
        } else if s.contains("molotov") || s.contains("incgrenade") || s.contains("incendiary") || s.contains("inferno") || s.contains("fire") {
            Some(Self::Molotov)
        } else if s.contains("decoy") {
            Some(Self::Decoy)
        } else {
            None
        }
    }
    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Smoke => "смок",
            Self::Flash => "флешка",
            Self::He => "HE",
            Self::Molotov => "молотов",
            Self::Decoy => "декой",
        }
    }
    pub fn price(self) -> u16 {
        match self {
            Self::Smoke => 300,
            Self::Flash => 200,
            Self::He => 300,
            Self::Molotov => 500,
            Self::Decoy => 50,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UtilPhase {
    Detonate,
    Expire,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UtilEvent {
    pub tick: i32,
    pub round: u16,
    pub kind: GrenadeKind,
    pub phase: UtilPhase,
    pub thrower: Option<Pid>,
    pub pos: Vec3,
    pub entity_id: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrenadePath {
    pub round: u16,
    pub kind: GrenadeKind,
    pub thrower: Option<Pid>,
    pub start_tick: i32,
    pub end_tick: i32,
    /// (tick, position) samples, thinned to ~16 Hz.
    pub points: Vec<(i32, Vec3)>,
}

impl GrenadePath {
    pub fn from(&self) -> Vec3 {
        self.points.first().map(|p| p.1).unwrap_or_default()
    }
    pub fn to(&self) -> Vec3 {
        self.points.last().map(|p| p.1).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BombAction {
    Pickup,
    Drop,
    BeginPlant,
    Planted,
    BeginDefuse,
    Defused,
    Exploded,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BombEvent {
    pub tick: i32,
    pub round: u16,
    pub action: BombAction,
    pub player: Option<Pid>,
    pub pos: Option<Vec3>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Purchase {
    pub tick: i32,
    pub round: u16,
    pub player: Pid,
    pub item: String,
    pub cost: i32,
    pub sold: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Events {
    pub kills: Vec<Kill>,
    pub hurts: Vec<Hurt>,
    pub shots: Vec<Shot>,
    pub blinds: Vec<Blind>,
    pub utility: Vec<UtilEvent>,
    pub bomb: Vec<BombEvent>,
    pub purchases: Vec<Purchase>,
}

impl Events {
    /// Give late events back to the round they belong to, then work out the damage.
    ///
    /// Players go on fighting after the round is decided, sometimes past its recorded window; nobody can
    /// fight before freeze time ends. So anything violent before a round's freeze end is the tail of the
    /// previous one. Left in the new round, a late kill would look like its first kill and, with the
    /// victim's health already at zero, swallow the damage dealt to that player in the whole round.
    /// Running it again changes nothing.
    pub fn settle(&mut self, rounds: &[Round]) {
        let fix = |round: &mut u16, tick: i32| {
            if *round > 1 && rounds.get(*round as usize - 1).is_some_and(|r| tick < r.freeze_end) {
                *round -= 1;
            }
        };
        for k in self.kills.iter_mut().filter(|k| k.attacker.is_some_and(|a| a != k.victim) || k.weapon.contains("c4")) {
            fix(&mut k.round, k.tick);
        }
        for h in self.hurts.iter_mut() {
            fix(&mut h.round, h.tick);
        }
        for s in self.shots.iter_mut() {
            fix(&mut s.round, s.tick);
        }
        for b in self.blinds.iter_mut() {
            fix(&mut b.round, b.tick);
        }
        for u in self.utility.iter_mut() {
            fix(&mut u.round, u.tick);
        }
        // picking the bomb up and dropping it does happen in freeze time
        for b in self.bomb.iter_mut().filter(|b| !matches!(b.action, BombAction::Pickup | BombAction::Drop)) {
            fix(&mut b.round, b.tick);
        }
        // damage actually taken = health before − health after (dmg_health is not capped: an AWP hit on a
        // 30 hp player reports 115); health is 100 at the start of every round
        self.hurts.sort_by_key(|h| h.tick);
        let mut hp: std::collections::HashMap<(u16, Pid), i32> = Default::default();
        for h in self.hurts.iter_mut() {
            let before = hp.entry((h.round, h.victim)).or_insert(100);
            let after = h.health_after.clamp(0, 100);
            h.dmg = (*before - after).clamp(0, h.dmg_health.max(0));
            *before = after;
        }
    }
}

// ---------------------------------------------------------------- timeline

/// Bits of `Track::flags`.
pub mod flag {
    pub const ALIVE: u16 = 1 << 0;
    pub const SCOPED: u16 = 1 << 1;
    pub const AIRBORNE: u16 = 1 << 2;
    pub const WALKING: u16 = 1 << 3;
    pub const DUCKING: u16 = 1 << 4;
    pub const HELMET: u16 = 1 << 5;
    pub const DEFUSER: u16 = 1 << 6;
    pub const SPOTTED: u16 = 1 << 7;
    pub const DEFUSING: u16 = 1 << 8;
    /// Sample present in the demo for this frame.
    pub const PRESENT: u16 = 1 << 15;
}

/// Bits of `Track::buttons` (from the optional input pass).
pub mod button {
    pub const FORWARD: u8 = 1 << 0;
    pub const BACK: u8 = 1 << 1;
    pub const LEFT: u8 = 1 << 2;
    pub const RIGHT: u8 = 1 << 3;
    pub const FIRE: u8 = 1 << 4;
    pub const JUMP: u8 = 1 << 5;
    pub const DUCK: u8 = 1 << 6;
    pub const WALK: u8 = 1 << 7;
}

/// One player's state, one entry per frame of `Timeline::ticks`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Track {
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub z: Vec<f32>,
    pub yaw: Vec<f32>,
    pub pitch: Vec<f32>,
    pub health: Vec<u8>,
    pub armor: Vec<u8>,
    /// Index into `MatchData::strings`; `u16::MAX` = none.
    pub weapon: Vec<u16>,
    /// Index into `MatchData::strings`; `u16::MAX` = none.
    pub place: Vec<u16>,
    pub flags: Vec<u16>,
    pub duck: Vec<u8>,
    pub flash: Vec<f32>,
    pub punch_pitch: Vec<f32>,
    pub punch_yaw: Vec<f32>,
    pub acc_penalty: Vec<f32>,
    pub shots_fired: Vec<u16>,
    pub ammo: Vec<i16>,
    /// Bit i set = spotted by player i.
    pub spotted_by: Vec<u32>,
    /// Empty if the input pass did not run or found nothing.
    pub buttons: Vec<u8>,
    pub mouse_dx: Vec<i16>,
    pub mouse_dy: Vec<i16>,
}

impl Track {
    pub fn with_len(n: usize, with_inputs: bool) -> Self {
        let mut t = Track {
            x: vec![f32::NAN; n],
            y: vec![f32::NAN; n],
            z: vec![f32::NAN; n],
            yaw: vec![f32::NAN; n],
            pitch: vec![f32::NAN; n],
            health: vec![0; n],
            armor: vec![0; n],
            weapon: vec![u16::MAX; n],
            place: vec![u16::MAX; n],
            flags: vec![0; n],
            duck: vec![0; n],
            flash: vec![0.0; n],
            punch_pitch: vec![0.0; n],
            punch_yaw: vec![0.0; n],
            acc_penalty: vec![0.0; n],
            shots_fired: vec![0; n],
            ammo: vec![-1; n],
            spotted_by: vec![0; n],
            ..Default::default()
        };
        if with_inputs {
            t.buttons = vec![0; n];
            t.mouse_dx = vec![0; n];
            t.mouse_dy = vec![0; n];
        }
        t
    }
    pub fn len(&self) -> usize {
        self.x.len()
    }
    pub fn is_empty(&self) -> bool {
        self.x.is_empty()
    }
    pub fn pos(&self, f: usize) -> Vec3 {
        Vec3::new(self.x[f], self.y[f], self.z[f])
    }
    pub fn alive(&self, f: usize) -> bool {
        self.flags[f] & flag::ALIVE != 0
    }
    pub fn has(&self, f: usize, bit: u16) -> bool {
        self.flags[f] & bit != 0
    }
    pub fn has_inputs(&self) -> bool {
        !self.buttons.is_empty()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Timeline {
    /// Frame index -> tick. Sorted, only ticks inside round windows.
    pub ticks: Vec<i32>,
    /// Index = Pid.
    pub tracks: Vec<Track>,
    pub has_inputs: bool,
}

impl Timeline {
    /// Frame at or right before `tick`.
    pub fn frame_at(&self, tick: i32) -> Option<usize> {
        match self.ticks.binary_search(&tick) {
            Ok(i) => Some(i),
            Err(0) => None,
            Err(i) => Some(i - 1),
        }
    }
    /// Frame exactly at `tick` or the closest one within `tol` ticks.
    pub fn frame_near(&self, tick: i32, tol: i32) -> Option<usize> {
        let i = match self.ticks.binary_search(&tick) {
            Ok(i) => return Some(i),
            Err(i) => i,
        };
        let mut best: Option<(i32, usize)> = None;
        for j in [i.wrapping_sub(1), i] {
            if let Some(&t) = self.ticks.get(j) {
                let d = (t - tick).abs();
                if d <= tol && best.is_none_or(|b| d < b.0) {
                    best = Some((d, j));
                }
            }
        }
        best.map(|b| b.1)
    }
    /// Frames of [from, to] ticks (inclusive).
    pub fn frame_range(&self, from: i32, to: i32) -> std::ops::Range<usize> {
        let a = self.ticks.partition_point(|&t| t < from);
        let b = self.ticks.partition_point(|&t| t <= to);
        a..b.max(a)
    }
    /// Horizontal speed in units/s at frame `f` (from position deltas).
    pub fn speed2d(&self, p: Pid, f: usize) -> f32 {
        let (vx, vy, _) = self.velocity(p, f);
        (vx * vx + vy * vy).sqrt()
    }
    pub fn velocity(&self, p: Pid, f: usize) -> (f32, f32, f32) {
        if f == 0 {
            return (0.0, 0.0, 0.0);
        }
        let t = &self.tracks[p as usize];
        let dt = (self.ticks[f] - self.ticks[f - 1]) as f32;
        if dt <= 0.0 || dt > 4.0 {
            return (0.0, 0.0, 0.0);
        }
        let k = TICKRATE / dt;
        let vx = (t.x[f] - t.x[f - 1]) * k;
        let vy = (t.y[f] - t.y[f - 1]) * k;
        let vz = (t.z[f] - t.z[f - 1]) * k;
        if vx.is_finite() && vy.is_finite() && vz.is_finite() && (vx * vx + vy * vy) < 2000.0 * 2000.0 {
            (vx, vy, vz)
        } else {
            (0.0, 0.0, 0.0)
        }
    }
}

// ---------------------------------------------------------------- match

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MatchMeta {
    pub map: String,
    pub match_id: Option<String>,
    pub source_file: String,
    pub server: Option<String>,
    pub demo_build: Option<String>,
    pub knife_round: bool,
    pub team_names: [Option<String>; 2],
    /// Total parse time, seconds.
    pub parse_secs: f32,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MatchData {
    pub meta: MatchMeta,
    pub players: Vec<Player>,
    pub rounds: Vec<Round>,
    pub events: Events,
    pub grenades: Vec<GrenadePath>,
    pub timeline: Timeline,
    /// Interned strings (weapons, places) referenced by the timeline.
    pub strings: Vec<String>,
}

impl MatchData {
    pub fn pid_by_name(&self, name: &str) -> Option<Pid> {
        let low = name.to_lowercase();
        self.players
            .iter()
            .position(|p| p.name == name)
            .or_else(|| self.players.iter().position(|p| p.name.to_lowercase() == low))
            .or_else(|| {
                let hits: Vec<usize> =
                    self.players.iter().enumerate().filter(|(_, p)| p.name.to_lowercase().contains(&low)).map(|(i, _)| i).collect();
                if hits.len() == 1 { Some(hits[0]) } else { None }
            })
            .map(|i| i as Pid)
    }
    pub fn round(&self, num: u16) -> Option<&Round> {
        self.rounds.get((num as usize).wrapping_sub(1))
    }
    pub fn round_of_tick(&self, tick: i32) -> Option<&Round> {
        self.rounds.iter().find(|r| r.contains(tick))
    }
    pub fn string(&self, idx: u16) -> &str {
        self.strings.get(idx as usize).map(|s| s.as_str()).unwrap_or("")
    }
    pub fn side_of(&self, p: Pid, round: u16) -> Option<Side> {
        self.round(round).and_then(|r| r.sides.get(p as usize).copied().flatten())
    }
    /// Deaths of the round itself. A player who reconnects during freeze time "dies" and respawns: such
    /// deaths stay in `events.kills` (FACEIT counts them in K/D) but nobody was missing in the round.
    pub fn kills_of<'a>(&'a self, r: &'a Round) -> impl Iterator<Item = &'a Kill> {
        self.events.kills.iter().filter(|k| k.round == r.num && k.tick >= r.freeze_end)
    }
    /// What the player really bought for this round and kept. The purchase list in the demo is re-sent
    /// now and then, and the parser turns every copy into new purchases: those come several on one tick
    /// or after the buy time, and repeat what was already bought.
    pub fn purchases_of(&self, p: Pid, r: &Round) -> Vec<&Purchase> {
        const BUY_SECS: f32 = 20.0;
        let all: Vec<&Purchase> = self.events.purchases.iter().filter(|x| x.round == r.num && x.player == p && r.secs(x.tick) <= BUY_SECS).collect();
        let mut out: Vec<&Purchase> = vec![];
        for (i, x) in all.iter().enumerate() {
            let again = all[..i].iter().any(|y| y.tick < x.tick && y.item == x.item);
            let batch = all.iter().filter(|y| y.tick == x.tick).count() > 1;
            let low = x.item.to_lowercase();
            // one per player, cannot be dropped to a teammate
            let single = low.contains("defus") || low.contains("kevlar");
            if x.sold || again && (batch || single) {
                continue;
            }
            out.push(x);
        }
        out
    }
    /// Final score [team A, team B].
    pub fn score(&self) -> [u16; 2] {
        self.rounds.last().map(|r| r.score_after).unwrap_or([0, 0])
    }
    pub fn team_players(&self, team: Team) -> Vec<Pid> {
        self.players.iter().enumerate().filter(|(_, p)| p.team == Some(team)).map(|(i, _)| i as Pid).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(num: u16, freeze_end: i32, end: i32) -> Round {
        Round {
            num,
            freeze_end,
            end,
            window_end: end + 64,
            winner: None,
            reason: String::new(),
            sides: vec![Some(Side::T), Some(Side::CT)],
            score_after: [0, 0],
            equip: vec![0; 2],
            money: vec![0; 2],
        }
    }
    fn kill(tick: i32, round: u16, attacker: Pid, victim: Pid) -> Kill {
        Kill {
            tick,
            round,
            attacker: Some(attacker),
            victim,
            assister: None,
            weapon: "ak47".into(),
            headshot: false,
            penetrated: false,
            noscope: false,
            thrusmoke: false,
            attacker_blind: false,
            flash_assist: false,
            attacker_snap: None,
            victim_snap: None,
            victim_weapon: None,
            victim_inventory: vec![],
        }
    }
    fn hurt(tick: i32, round: u16, dmg: i32, after: i32) -> Hurt {
        Hurt { tick, round, attacker: Some(0), victim: 1, weapon: "ak47".into(), dmg_health: dmg, dmg: 0, dmg_armor: 0, health_after: after, hitgroup: HitGroup::Chest }
    }

    #[test]
    fn the_tail_of_a_round_goes_back_to_it() {
        let rounds = vec![round(1, 1000, 5000), round(2, 7000, 12000)];
        let mut m = MatchData { rounds: rounds.clone(), ..Default::default() };
        // killed after the round was over, but written down to the next one; then hit again in round 2
        m.events.kills = vec![kill(5600, 2, 0, 1), kill(9000, 2, 0, 1)];
        m.events.hurts = vec![hurt(5600, 2, 115, 0), hurt(8900, 2, 30, 70), hurt(9000, 2, 115, 0)];
        // a reconnect in freeze time stays where it was
        m.events.kills.push(kill(6500, 2, 1, 1));
        m.events.settle(&rounds);
        m.events.settle(&rounds);
        assert_eq!(m.events.kills.iter().map(|k| k.round).collect::<Vec<_>>(), [1, 2, 2]);
        assert_eq!(m.events.hurts.iter().map(|h| (h.round, h.dmg)).collect::<Vec<_>>(), [(1, 100), (2, 30), (2, 70)]);
        // and it is not one of the round's deaths
        assert_eq!(m.kills_of(&rounds[1]).map(|k| k.tick).collect::<Vec<_>>(), [9000]);
    }
}
