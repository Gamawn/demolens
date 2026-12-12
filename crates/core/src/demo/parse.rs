//! Adapter over the vendored LaihoE parser: demo bytes -> `MatchData`.
//!
//! The parser does game events and per-tick props in separate runs (asking for events makes it
//! skip entity collection), so a demo is read in up to four passes:
//! 1. events (+ a few player props attached to them) -> players, rounds, kills, hurts, ...
//! 2. per-tick player props, every tick inside the round windows (multi-threaded)
//! 3. grenade projectiles (flight paths)
//! 4. optional: buttons and mouse deltas from user commands (single-threaded, slower)

use super::model::*;
use ahash::AHashMap;
use anyhow::{Context, Result, anyhow};
use parser::first_pass::parser_settings::{ParserInputs, rm_user_friendly_names};
use parser::parse_demo::{DemoOutput, Parser, ParsingMode};
use parser::second_pass::game_events::GameEvent;
use parser::second_pass::parser_settings::create_huffman_lookup_table;
use parser::second_pass::variants::{VarVec, Variant};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct ParseOptions {
    /// Run the user-command pass (buttons, mouse deltas).
    pub inputs: bool,
    /// Seconds of timeline kept after each round end.
    pub post_round_secs: f32,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self { inputs: true, post_round_secs: 4.0 }
    }
}

pub type Progress<'a> = &'a (dyn Fn(f32, &str) + Sync);

const EVENTS: &[&str] = &[
    "player_death",
    "player_hurt",
    "weapon_fire",
    "player_blind",
    "hegrenade_detonate",
    "flashbang_detonate",
    "smokegrenade_detonate",
    "smokegrenade_expired",
    "inferno_startburn",
    "inferno_expire",
    "decoy_started",
    "bomb_pickup",
    "bomb_dropped",
    "bomb_beginplant",
    "bomb_planted",
    "bomb_begindefuse",
    "bomb_defused",
    "bomb_exploded",
    "item_purchase",
    "round_start",
    "round_freeze_end",
    "round_end",
    "begin_new_match",
];

const EVENT_PLAYER_PROPS: &[&str] = &["X", "Y", "Z", "pitch", "yaw", "active_weapon_name", "team_num", "inventory"];
const EVENT_OTHER_PROPS: &[&str] = &["is_warmup_period", "total_rounds_played", "team_clan_name"];

const TICK_PROPS: &[&str] = &[
    "X",
    "Y",
    "Z",
    "yaw",
    "pitch",
    "health",
    "armor_value",
    "is_alive",
    "team_num",
    "active_weapon_name",
    "last_place_name",
    "is_scoped",
    "is_airborne",
    "is_walking",
    "ducking",
    "has_helmet",
    "has_defuser",
    "spotted",
    "is_defusing",
    "duck_amount",
    "flash_duration",
    "aim_punch_angle",
    "accuracy_penalty",
    "shots_fired",
    "active_weapon_ammo",
    "approximate_spotted_by",
    "balance",
    "current_equip_value",
];
/// Fallback if a demo lacks some of the props above.
const TICK_PROPS_MIN: &[&str] = &["X", "Y", "Z", "yaw", "pitch", "health", "is_alive", "team_num", "active_weapon_name"];

const INPUT_PROPS: &[&str] = &[
    "FORWARD",
    "BACK",
    "LEFT",
    "RIGHT",
    "FIRE",
    "JUMP",
    "DUCK",
    "usercmd_mouse_dx",
    "usercmd_mouse_dy",
];

fn inputs<'a>(
    huf: &'a Vec<(u8, u8)>,
    player_props: &[&str],
    other_props: &[&str],
    events: &[&str],
    ticks: Vec<i32>,
    projectiles: bool,
) -> ParserInputs<'a> {
    let pp: Vec<String> = player_props.iter().map(|s| s.to_string()).collect();
    let op: Vec<String> = other_props.iter().map(|s| s.to_string()).collect();
    let real_pp = rm_user_friendly_names(&pp).unwrap_or_else(|_| pp.clone());
    let real_op = rm_user_friendly_names(&op).unwrap_or_else(|_| op.clone());
    let mut real_name_to_og_name = AHashMap::default();
    for (r, f) in real_pp.iter().zip(&pp).chain(real_op.iter().zip(&op)) {
        real_name_to_og_name.insert(r.clone(), f.clone());
    }
    ParserInputs {
        real_name_to_og_name,
        wanted_players: vec![],
        wanted_player_props: real_pp,
        wanted_other_props: real_op,
        wanted_prop_states: AHashMap::default(),
        wanted_ticks: ticks,
        wanted_events: events.iter().map(|s| s.to_string()).collect(),
        parse_ents: true,
        parse_projectiles: projectiles,
        parse_grenades: false,
        parse_weapons: false,
        vector_props_as_lists: projectiles,
        only_header: false,
        only_convars: false,
        huffman_lookup_table: huf,
        order_by_steamid: false,
        list_props: false,
        fallback_bytes: None,
    }
}

fn run(input: ParserInputs, mode: ParsingMode, bytes: &[u8]) -> Result<DemoOutput> {
    Parser::new(input, mode).parse_demo(bytes).map_err(|e| anyhow!("парсер: {e}"))
}

// ------------------------------------------------------------------ column access

struct Cols<'o> {
    out: &'o DemoOutput,
    ids: AHashMap<String, u32>,
}

impl<'o> Cols<'o> {
    fn new(out: &'o DemoOutput) -> Self {
        let mut ids = AHashMap::default();
        for p in &out.prop_controller.prop_infos {
            ids.insert(p.prop_friendly_name.clone(), p.id);
        }
        Cols { out, ids }
    }
    fn get(&self, name: &str) -> Option<&'o VarVec> {
        let id = self.ids.get(name)?;
        self.out.df.get(id)?.data.as_ref()
    }
}

fn len_of(v: &VarVec) -> usize {
    match v {
        VarVec::U32(x) => x.len(),
        VarVec::Bool(x) => x.len(),
        VarVec::U64(x) => x.len(),
        VarVec::F32(x) => x.len(),
        VarVec::I32(x) => x.len(),
        VarVec::String(x) => x.len(),
        VarVec::StringVec(x) => x.len(),
        VarVec::U64Vec(x) => x.len(),
        VarVec::U32Vec(x) => x.len(),
        VarVec::XYVec(x) => x.len(),
        VarVec::XYZVec(x) => x.len(),
        VarVec::List(x) => x.len(),
        VarVec::StrDict(d) => d.codes.len(),
        _ => 0,
    }
}

fn f64_at(v: &VarVec, i: usize) -> Option<f64> {
    match v {
        VarVec::F32(x) => x.get(i).copied().flatten().map(|v| v as f64),
        VarVec::I32(x) => x.get(i).copied().flatten().map(|v| v as f64),
        VarVec::U32(x) => x.get(i).copied().flatten().map(|v| v as f64),
        VarVec::U64(x) => x.get(i).copied().flatten().map(|v| v as f64),
        VarVec::Bool(x) => x.get(i).copied().flatten().map(|v| if v { 1.0 } else { 0.0 }),
        VarVec::String(x) => x.get(i).and_then(|s| s.as_ref()).and_then(|s| s.parse().ok()),
        VarVec::StrDict(d) if i < d.codes.len() => d.get(i).and_then(|s| s.parse().ok()),
        _ => None,
    }
}

fn u64_at(v: &VarVec, i: usize) -> Option<u64> {
    match v {
        VarVec::U64(x) => x.get(i).copied().flatten(),
        VarVec::String(x) => x.get(i).and_then(|s| s.as_ref()).and_then(|s| s.parse().ok()),
        VarVec::StrDict(d) if i < d.codes.len() => d.get(i).and_then(|s| s.parse().ok()),
        _ => f64_at(v, i).map(|f| f as u64),
    }
}

fn bool_at(v: &VarVec, i: usize) -> bool {
    match v {
        VarVec::Bool(x) => x.get(i).copied().flatten().unwrap_or(false),
        _ => f64_at(v, i).is_some_and(|f| f != 0.0),
    }
}

fn str_at(v: &VarVec, i: usize) -> Option<&str> {
    match v {
        VarVec::String(x) => x.get(i).and_then(|s| s.as_deref()),
        VarVec::StrDict(d) if i < d.codes.len() => d.get(i),
        _ => None,
    }
}

fn vec2_at(v: &VarVec, i: usize) -> Option<(f32, f32)> {
    match v {
        VarVec::XYZVec(x) => x.get(i).copied().flatten().map(|a| (a[0], a[1])),
        VarVec::XYVec(x) => x.get(i).copied().flatten().map(|a| (a[0], a[1])),
        VarVec::List(x) => {
            let l = x.get(i)?;
            let f = |v: &Variant| match v {
                Variant::F32(f) => Some(*f),
                _ => None,
            };
            Some((f(l.first()?)?, f(l.get(1)?)?))
        }
        _ => None,
    }
}

fn u64s_at(v: &VarVec, i: usize) -> &[u64] {
    match v {
        VarVec::U64Vec(x) => x.get(i).map(|v| v.as_slice()).unwrap_or(&[]),
        _ => &[],
    }
}

// ------------------------------------------------------------------ event access

struct Ev<'e> {
    tick: i32,
    f: AHashMap<&'e str, &'e Variant>,
}

impl<'e> Ev<'e> {
    fn new(e: &'e GameEvent) -> Self {
        let mut f = AHashMap::default();
        for fld in &e.fields {
            if let Some(d) = &fld.data {
                f.insert(fld.name.as_str(), d);
            }
        }
        Ev { tick: e.tick, f }
    }
    fn f64(&self, k: &str) -> Option<f64> {
        match self.f.get(k)? {
            Variant::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Variant::U32(v) => Some(*v as f64),
            Variant::I32(v) => Some(*v as f64),
            Variant::F32(v) => Some(*v as f64),
            Variant::U64(v) => Some(*v as f64),
            Variant::String(s) => s.parse().ok(),
            _ => None,
        }
    }
    fn str(&self, k: &str) -> Option<&str> {
        match self.f.get(k)? {
            Variant::String(s) => Some(s.as_str()),
            _ => None,
        }
    }
    fn string(&self, k: &str) -> String {
        match self.f.get(k) {
            Some(Variant::String(s)) => s.clone(),
            Some(v) => format!("{v:?}"),
            None => String::new(),
        }
    }
    fn bool(&self, k: &str) -> bool {
        self.f64(k).is_some_and(|v| v != 0.0)
    }
    fn strings(&self, k: &str) -> Vec<String> {
        match self.f.get(k) {
            Some(Variant::StringVec(v)) => v.clone(),
            _ => vec![],
        }
    }
    fn steamid(&self, k: &str) -> Option<u64> {
        match self.f.get(k)? {
            Variant::String(s) => s.parse().ok().filter(|v| *v != 0),
            Variant::U64(v) => Some(*v).filter(|v| *v != 0),
            _ => None,
        }
    }
    fn vec3(&self, prefix: &str) -> Option<Vec3> {
        let v = Vec3::new(
            self.f64(&format!("{prefix}X"))? as f32,
            self.f64(&format!("{prefix}Y"))? as f32,
            self.f64(&format!("{prefix}Z"))? as f32,
        );
        v.is_valid().then_some(v)
    }
    fn xyz(&self) -> Option<Vec3> {
        let v = Vec3::new(self.f64("x")? as f32, self.f64("y")? as f32, self.f64("z")? as f32);
        v.is_valid().then_some(v)
    }
    fn snap(&self, prefix: &str) -> Option<PlayerSnap> {
        Some(PlayerSnap {
            pos: self.vec3(&format!("{prefix}_"))?,
            yaw: self.f64(&format!("{prefix}_yaw")).unwrap_or(f64::NAN) as f32,
            pitch: self.f64(&format!("{prefix}_pitch")).unwrap_or(f64::NAN) as f32,
        })
    }
}

fn winner_side(v: &str) -> Option<Side> {
    match v.trim().to_ascii_uppercase().as_str() {
        "T" | "2" | "TERRORIST" => Some(Side::T),
        "CT" | "3" => Some(Side::CT),
        _ => None,
    }
}

// ------------------------------------------------------------------ players

#[derive(Default)]
struct Registry {
    by_sid: AHashMap<u64, Pid>,
    players: Vec<Player>,
}

impl Registry {
    fn add(&mut self, sid: u64, name: Option<&str>) -> Option<Pid> {
        if sid == 0 {
            return None;
        }
        if let Some(&p) = self.by_sid.get(&sid) {
            if let Some(n) = name.filter(|n| !n.is_empty()) {
                self.players[p as usize].name = n.to_string();
            }
            return Some(p);
        }
        if self.players.len() >= 32 {
            return None;
        }
        let p = self.players.len() as Pid;
        self.players.push(Player { steamid: sid, name: name.unwrap_or("?").to_string(), team: None });
        self.by_sid.insert(sid, p);
        Some(p)
    }
    fn get(&self, sid: Option<u64>) -> Option<Pid> {
        sid.and_then(|s| self.by_sid.get(&s).copied())
    }
}

#[derive(Default)]
struct Strings {
    list: Vec<String>,
    idx: AHashMap<String, u16>,
}

impl Strings {
    fn id(&mut self, s: Option<&str>) -> u16 {
        let Some(s) = s.filter(|s| !s.is_empty()) else { return u16::MAX };
        if let Some(&i) = self.idx.get(s) {
            return i;
        }
        if self.list.len() >= u16::MAX as usize - 1 {
            return u16::MAX;
        }
        let i = self.list.len() as u16;
        self.list.push(s.to_string());
        self.idx.insert(s.to_string(), i);
        i
    }
}

// ------------------------------------------------------------------ main entry

pub fn parse(bytes: &[u8], source_file: &str, opts: &ParseOptions, progress: Progress) -> Result<MatchData> {
    let t0 = Instant::now();
    let huf = create_huffman_lookup_table();
    let mut warnings: Vec<String> = vec![];

    // ---------------- pass 1: events
    progress(0.02, "события");
    let ev_out = run(
        inputs(&huf, EVENT_PLAYER_PROPS, EVENT_OTHER_PROPS, EVENTS, vec![], false),
        ParsingMode::Normal,
        bytes,
    )
    .context("проход событий")?;
    let header = ev_out.header.clone().unwrap_or_default();
    let map = header.get("map_name").cloned().unwrap_or_default();

    let mut reg = Registry::default();
    for p in &ev_out.roster {
        if matches!(p.team_number, Some(2) | Some(3))
            && let Some(sid) = p.steamid {
                reg.add(sid, p.name.as_deref());
            }
    }
    // players seen fighting are players, whatever the roster says
    for e in &ev_out.game_events {
        if matches!(e.name.as_str(), "player_death" | "player_hurt" | "weapon_fire") {
            let ev = Ev::new(e);
            for pre in ["user", "attacker"] {
                let team = ev.f64(&format!("{pre}_team_num")).unwrap_or(0.0) as i64;
                if (team == 2 || team == 3)
                    && let Some(sid) = ev.steamid(&format!("{pre}_steamid")) {
                        reg.add(sid, ev.str(&format!("{pre}_name")));
                    }
            }
        }
    }

    // ---------------- rounds
    let mut by_name: AHashMap<&str, Vec<Ev>> = AHashMap::default();
    for e in &ev_out.game_events {
        by_name.entry(e.name.as_str()).or_default().push(Ev::new(e));
    }
    for v in by_name.values_mut() {
        v.sort_by_key(|e| e.tick);
    }
    let evs = |n: &str| by_name.get(n).map(|v| v.as_slice()).unwrap_or(&[]);

    let last_new_match = evs("begin_new_match").iter().map(|e| e.tick).max().unwrap_or(i32::MIN);
    let freeze_ends: Vec<i32> = evs("round_freeze_end").iter().map(|e| e.tick).collect();
    let post = (opts.post_round_secs * TICKRATE) as i32;

    struct RawRound {
        freeze_end: i32,
        end: i32,
        winner: Option<Side>,
        reason: String,
    }
    let mut raw_rounds: Vec<RawRound> = vec![];
    for e in evs("round_end") {
        if e.bool("is_warmup_period") {
            continue;
        }
        let Some(&fe) = freeze_ends.iter().filter(|&&t| t < e.tick).max() else { continue };
        if fe < last_new_match && last_new_match < e.tick {
            // the round that was running when the match (re)started
            continue;
        }
        if raw_rounds.last().is_some_and(|r| r.freeze_end == fe) {
            continue;
        }
        raw_rounds.push(RawRound {
            freeze_end: fe,
            end: e.tick,
            winner: e.str("winner").and_then(winner_side).or_else(|| e.f64("winner").and_then(|w| Side::from_team_num(w as i64))),
            reason: e.string("reason"),
        });
    }
    // drop everything before the last match (re)start, if the restart happened between rounds
    if last_new_match > i32::MIN {
        let before = raw_rounds.len();
        raw_rounds.retain(|r| r.freeze_end > last_new_match);
        if raw_rounds.len() < before {
            warnings.push(format!("отброшено раундов до старта матча: {}", before - raw_rounds.len()));
        }
    }
    if raw_rounds.is_empty() {
        return Err(anyhow!("в демке не найдено ни одного раунда"));
    }

    // knife round: every kill of round 1 with a knife
    let knife = {
        let r = &raw_rounds[0];
        let kills: Vec<&Ev> = evs("player_death").iter().filter(|k| k.tick > r.freeze_end && k.tick <= r.end).collect();
        !kills.is_empty() && kills.iter().all(|k| k.string("weapon").contains("knife") || k.string("weapon").contains("bayonet"))
    };
    if knife {
        raw_rounds.remove(0);
        if raw_rounds.is_empty() {
            return Err(anyhow!("в демке только ножевой раунд"));
        }
    }

    // windows: [freeze_end, end + post], but never into the next round
    let mut windows: Vec<(i32, i32)> = vec![];
    for (i, r) in raw_rounds.iter().enumerate() {
        let next = raw_rounds.get(i + 1).map(|n| n.freeze_end - 64 * 3).unwrap_or(i32::MAX);
        windows.push((r.freeze_end, (r.end + post).min(next).max(r.end)));
    }
    // event ownership: (previous window end, own window end]; first round from its round_start
    let round_starts: Vec<i32> = evs("round_start").iter().map(|e| e.tick).collect();
    let first_lo = round_starts
        .iter()
        .filter(|&&t| t <= raw_rounds[0].freeze_end)
        .max()
        .copied()
        .unwrap_or(raw_rounds[0].freeze_end - 64 * 20)
        .max(raw_rounds[0].freeze_end - 64 * 60);
    // the last round owns nothing after its end: the match is over and the scoreboard is frozen
    // (e.g. a bomb exploding after the final round_end does not count as a death)
    let last = windows.len() - 1;
    let bounds: Vec<(i32, i32)> = windows
        .iter()
        .enumerate()
        .map(|(i, w)| (if i == 0 { first_lo } else { windows[i - 1].1 + 1 }, if i == last { raw_rounds[i].end } else { w.1 }))
        .collect();
    let round_of = |tick: i32| -> Option<u16> {
        let i = bounds.partition_point(|b| b.1 < tick);
        (i < bounds.len() && tick >= bounds[i].0).then_some(i as u16 + 1)
    };

    // ---------------- events -> model
    progress(0.18, "события → модель");
    let mut events = Events::default();
    for e in evs("player_death") {
        let Some(round) = round_of(e.tick) else { continue };
        let Some(victim) = reg.get(e.steamid("user_steamid")) else { continue };
        events.kills.push(Kill {
            tick: e.tick,
            round,
            attacker: reg.get(e.steamid("attacker_steamid")),
            victim,
            assister: reg.get(e.steamid("assister_steamid")),
            weapon: e.string("weapon"),
            headshot: e.bool("headshot"),
            penetrated: e.f64("penetrated").unwrap_or(0.0) > 0.0,
            noscope: e.bool("noscope"),
            thrusmoke: e.bool("thrusmoke"),
            attacker_blind: e.bool("attackerblind"),
            flash_assist: e.bool("assistedflash"),
            attacker_snap: e.snap("attacker"),
            victim_snap: e.snap("user"),
            victim_weapon: e.str("user_active_weapon_name").map(|s| s.to_string()),
            victim_inventory: e.strings("user_inventory"),
        });
    }
    for e in evs("player_hurt") {
        let Some(round) = round_of(e.tick) else { continue };
        let Some(victim) = reg.get(e.steamid("user_steamid")) else { continue };
        // player_hurt names the base weapon (M4A1-S → "m4a1", USP-S → "hkp2000"): take the exact one
        // from the attacker's hands when it is of the same family
        let raw = e.string("weapon");
        let weapon = match e.str("attacker_active_weapon_name") {
            Some(held) if crate::analysis::weapons::hit_key(held) == crate::analysis::weapons::hit_key(&raw) => held.to_string(),
            _ => raw,
        };
        events.hurts.push(Hurt {
            tick: e.tick,
            round,
            attacker: reg.get(e.steamid("attacker_steamid")),
            victim,
            weapon,
            dmg_health: e.f64("dmg_health").unwrap_or(0.0) as i32,
            dmg: 0, // see Events::settle
            dmg_armor: e.f64("dmg_armor").unwrap_or(0.0) as i32,
            health_after: e.f64("health").unwrap_or(0.0) as i32,
            hitgroup: e.str("hitgroup").map(HitGroup::from_name).unwrap_or_else(|| HitGroup::from_raw(e.f64("hitgroup").unwrap_or(0.0) as i64)),
        });
    }
    for e in evs("weapon_fire") {
        let Some(round) = round_of(e.tick) else { continue };
        let Some(shooter) = reg.get(e.steamid("user_steamid")) else { continue };
        events.shots.push(Shot { tick: e.tick, round, shooter, weapon: e.string("weapon") });
    }
    for e in evs("player_blind") {
        let Some(round) = round_of(e.tick) else { continue };
        let Some(victim) = reg.get(e.steamid("user_steamid")) else { continue };
        events.blinds.push(Blind {
            tick: e.tick,
            round,
            attacker: reg.get(e.steamid("attacker_steamid")),
            victim,
            duration: e.f64("blind_duration").unwrap_or(0.0) as f32,
        });
    }
    for (name, kind, phase) in [
        ("hegrenade_detonate", GrenadeKind::He, UtilPhase::Detonate),
        ("flashbang_detonate", GrenadeKind::Flash, UtilPhase::Detonate),
        ("smokegrenade_detonate", GrenadeKind::Smoke, UtilPhase::Detonate),
        ("smokegrenade_expired", GrenadeKind::Smoke, UtilPhase::Expire),
        ("inferno_startburn", GrenadeKind::Molotov, UtilPhase::Detonate),
        ("inferno_expire", GrenadeKind::Molotov, UtilPhase::Expire),
        ("decoy_started", GrenadeKind::Decoy, UtilPhase::Detonate),
    ] {
        for e in evs(name) {
            let Some(round) = round_of(e.tick) else { continue };
            let Some(pos) = e.xyz() else { continue };
            events.utility.push(UtilEvent {
                tick: e.tick,
                round,
                kind,
                phase,
                thrower: reg.get(e.steamid("user_steamid")),
                pos,
                entity_id: e.f64("entityid").map(|v| v as i32),
            });
        }
    }
    events.utility.sort_by_key(|u| u.tick);
    for (name, action) in [
        ("bomb_pickup", BombAction::Pickup),
        ("bomb_dropped", BombAction::Drop),
        ("bomb_beginplant", BombAction::BeginPlant),
        ("bomb_planted", BombAction::Planted),
        ("bomb_begindefuse", BombAction::BeginDefuse),
        ("bomb_defused", BombAction::Defused),
        ("bomb_exploded", BombAction::Exploded),
    ] {
        for e in evs(name) {
            let Some(round) = round_of(e.tick) else { continue };
            events.bomb.push(BombEvent { tick: e.tick, round, action, player: reg.get(e.steamid("user_steamid")), pos: e.vec3("user_") });
        }
    }
    events.bomb.sort_by_key(|b| b.tick);
    for e in evs("item_purchase") {
        let Some(round) = round_of(e.tick) else { continue };
        let Some(player) = reg.get(e.steamid("steamid")) else { continue };
        events.purchases.push(Purchase {
            tick: e.tick,
            round,
            player,
            item: e.string("item_name"),
            cost: e.f64("cost").unwrap_or(0.0) as i32,
            sold: e.bool("was_sold"),
        });
    }
    let team_names_raw: [Option<String>; 2] = {
        // [T, CT] clan names at the end of the first real round (not a discarded pre-match one,
        // where the teams may have been on the other sides)
        let ends = evs("round_end");
        let e = ends.iter().find(|e| e.tick == raw_rounds[0].end).or(ends.first());
        [
            e.and_then(|e| e.str("t_team_clan_name")).filter(|s| !s.is_empty()).map(|s| s.to_string()),
            e.and_then(|e| e.str("ct_team_clan_name")).filter(|s| !s.is_empty()).map(|s| s.to_string()),
        ]
    };
    drop(by_name);
    drop(ev_out);

    // ---------------- pass 2: ticks
    progress(0.25, "позиции и прицел (64 тика/с)");
    let mut wanted: Vec<i32> = vec![];
    for &(a, b) in &windows {
        wanted.extend(a..=b);
    }
    let tick_out = match run(inputs(&huf, TICK_PROPS, &[], &[], wanted.clone(), false), ParsingMode::Normal, bytes) {
        Ok(o) => o,
        Err(e) => {
            warnings.push(format!("полный набор полей не прочитался ({e}), беру минимальный"));
            run(inputs(&huf, TICK_PROPS_MIN, &[], &[], wanted.clone(), false), ParsingMode::Normal, bytes).context("проход тиков")?
        }
    };
    progress(0.6, "сборка таймлайна");
    let mut strings = Strings::default();
    let mut timeline = Timeline { ticks: wanted.clone(), tracks: vec![], has_inputs: false };
    let n_frames = timeline.ticks.len();
    let mut team_at: Vec<Vec<Option<Side>>> = vec![vec![]; raw_rounds.len()];
    {
        let c = Cols::new(&tick_out);
        let tick_c = c.get("tick").ok_or_else(|| anyhow!("нет столбца tick"))?;
        let sid_c = c.get("steamid").ok_or_else(|| anyhow!("нет столбца steamid"))?;
        let name_c = c.get("name");
        let n_rows = len_of(tick_c);
        // players that only show up here (e.g. joined late and never fought)
        let team_c = c.get("team_num");
        for i in 0..n_rows {
            let team = team_c.and_then(|t| f64_at(t, i)).unwrap_or(0.0) as i64;
            if (team == 2 || team == 3)
                && let Some(sid) = u64_at(sid_c, i)
                    && !reg.by_sid.contains_key(&sid) {
                        reg.add(sid, name_c.and_then(|n| str_at(n, i)));
                    }
        }
        let n_players = reg.players.len();
        timeline.tracks = (0..n_players).map(|_| Track::with_len(n_frames, false)).collect();
        for r in team_at.iter_mut() {
            *r = vec![None; n_players];
        }
        let get = |n: &str| c.get(n);
        let (x, y, z, yaw, pitch) = (get("X"), get("Y"), get("Z"), get("yaw"), get("pitch"));
        let (health, armor, alive, weapon, place) =
            (get("health"), get("armor_value"), get("is_alive"), get("active_weapon_name"), get("last_place_name"));
        let flag_cols: Vec<(u16, Option<&VarVec>)> = vec![
            (flag::SCOPED, get("is_scoped")),
            (flag::AIRBORNE, get("is_airborne")),
            (flag::WALKING, get("is_walking")),
            (flag::DUCKING, get("ducking")),
            (flag::HELMET, get("has_helmet")),
            (flag::DEFUSER, get("has_defuser")),
            (flag::SPOTTED, get("spotted")),
            (flag::DEFUSING, get("is_defusing")),
        ];
        let (duck, flash, punch, accp, shots, ammo, spotted_by, balance, equip) = (
            get("duck_amount"),
            get("flash_duration"),
            get("aim_punch_angle"),
            get("accuracy_penalty"),
            get("shots_fired"),
            get("active_weapon_ammo"),
            get("approximate_spotted_by"),
            get("balance"),
            get("current_equip_value"),
        );
        let mut money_at: Vec<Vec<(u16, u16)>> = vec![vec![(0, 0); n_players]; raw_rounds.len()];
        let mut last_frame = 0usize;
        for i in 0..n_rows {
            let Some(tick) = f64_at(tick_c, i).map(|t| t as i32) else { continue };
            let Some(p) = reg.get(u64_at(sid_c, i)) else { continue };
            // rows come sorted by tick; keep a cursor instead of searching every row
            let f = if timeline.ticks.get(last_frame) == Some(&tick) {
                last_frame
            } else {
                match timeline.ticks.binary_search(&tick) {
                    Ok(f) => f,
                    Err(_) => continue,
                }
            };
            last_frame = f;
            let t = &mut timeline.tracks[p as usize];
            let fv = |c: Option<&VarVec>| c.and_then(|c| f64_at(c, i));
            t.x[f] = fv(x).unwrap_or(f64::NAN) as f32;
            t.y[f] = fv(y).unwrap_or(f64::NAN) as f32;
            t.z[f] = fv(z).unwrap_or(f64::NAN) as f32;
            t.yaw[f] = fv(yaw).unwrap_or(f64::NAN) as f32;
            t.pitch[f] = fv(pitch).unwrap_or(f64::NAN) as f32;
            t.health[f] = fv(health).unwrap_or(0.0).clamp(0.0, 255.0) as u8;
            t.armor[f] = fv(armor).unwrap_or(0.0).clamp(0.0, 255.0) as u8;
            t.weapon[f] = strings.id(weapon.and_then(|c| str_at(c, i)));
            t.place[f] = strings.id(place.and_then(|c| str_at(c, i)));
            let mut fl = flag::PRESENT;
            if alive.map(|c| bool_at(c, i)).unwrap_or(t.health[f] > 0) {
                fl |= flag::ALIVE;
            }
            for (bit, col) in &flag_cols {
                if col.is_some_and(|c| bool_at(c, i)) {
                    fl |= bit;
                }
            }
            t.flags[f] = fl;
            t.duck[f] = (fv(duck).unwrap_or(0.0).clamp(0.0, 1.0) * 255.0) as u8;
            t.flash[f] = fv(flash).unwrap_or(0.0) as f32;
            if let Some((pp, py)) = punch.and_then(|c| vec2_at(c, i)) {
                t.punch_pitch[f] = pp;
                t.punch_yaw[f] = py;
            }
            t.acc_penalty[f] = fv(accp).unwrap_or(0.0) as f32;
            t.shots_fired[f] = fv(shots).unwrap_or(0.0).clamp(0.0, 65535.0) as u16;
            t.ammo[f] = fv(ammo).unwrap_or(-1.0).clamp(-1.0, 32000.0) as i16;
            if let Some(sb) = spotted_by {
                let mut mask = 0u32;
                for sid in u64s_at(sb, i) {
                    if let Some(q) = reg.by_sid.get(sid) {
                        mask |= 1 << q;
                    }
                }
                t.spotted_by[f] = mask;
            }
            // side and money: at the first frame of each round
            if let Ok(ri) = windows.binary_search_by(|w| w.0.cmp(&tick)) {
                if let Some(side) = team_c.and_then(|c| f64_at(c, i)).and_then(|v| Side::from_team_num(v as i64)) {
                    team_at[ri][p as usize] = Some(side);
                }
                money_at[ri][p as usize] = (
                    fv(balance).unwrap_or(0.0).clamp(0.0, 65535.0) as u16,
                    fv(equip).unwrap_or(0.0).clamp(0.0, 65535.0) as u16,
                );
            }
        }
        // build rounds (sides missing on a round's first frame are filled from its fights in `finish`)
        let mut rounds = vec![];
        for (i, r) in raw_rounds.iter().enumerate() {
            rounds.push(Round {
                num: i as u16 + 1,
                freeze_end: r.freeze_end,
                end: r.end,
                window_end: windows[i].1,
                winner: r.winner,
                reason: r.reason.clone(),
                sides: team_at[i].clone(),
                score_after: [0, 0],
                money: money_at[i].iter().map(|m| m.0).collect(),
                equip: money_at[i].iter().map(|m| m.1).collect(),
            });
        }
        // the rest of the function needs `rounds`
        drop(c);
        drop(tick_out);
        finish(FinishArgs {
            bytes,
            huf: &huf,
            opts,
            progress,
            map,
            header,
            source_file,
            knife,
            team_names_raw,
            reg,
            strings,
            timeline,
            rounds,
            events,
            windows,
            wanted,
            warnings,
            t0,
        })
    }
}

struct FinishArgs<'a> {
    bytes: &'a [u8],
    huf: &'a Vec<(u8, u8)>,
    opts: &'a ParseOptions,
    progress: Progress<'a>,
    map: String,
    header: AHashMap<String, String>,
    source_file: &'a str,
    knife: bool,
    team_names_raw: [Option<String>; 2],
    reg: Registry,
    strings: Strings,
    timeline: Timeline,
    rounds: Vec<Round>,
    events: Events,
    windows: Vec<(i32, i32)>,
    wanted: Vec<i32>,
    warnings: Vec<String>,
    t0: Instant,
}

fn finish(a: FinishArgs) -> Result<MatchData> {
    let FinishArgs {
        bytes,
        huf,
        opts,
        progress,
        map,
        header,
        source_file,
        knife,
        team_names_raw,
        mut reg,
        strings,
        mut timeline,
        mut rounds,
        mut events,
        windows,
        wanted,
        mut warnings,
        t0,
    } = a;
    let n_players = reg.players.len();
    events.settle(&rounds);

    // fill sides missing on a round's first frame from kills/hurts of that round
    for r in rounds.iter_mut() {
        for e in events.hurts.iter().filter(|h| h.round == r.num) {
            if let (Some(a), Some(vs)) = (e.attacker, r.sides.get(e.victim as usize).copied().flatten())
                && r.sides[a as usize].is_none() && a != e.victim {
                    r.sides[a as usize] = Some(vs.other());
                }
        }
    }

    // ---------------- teams and score
    if let Some(first) = rounds.iter().find(|r| r.sides.iter().any(|s| s.is_some())) {
        let first_sides = first.sides.clone();
        for (p, pl) in reg.players.iter_mut().enumerate() {
            pl.team = match first_sides.get(p).copied().flatten() {
                Some(Side::CT) => Some(Team::A),
                Some(Side::T) => Some(Team::B),
                None => None,
            };
        }
        // late joiners: infer from the side they played vs. team A's side that round
        for p in 0..n_players {
            if reg.players[p].team.is_some() {
                continue;
            }
            for r in &rounds {
                let Some(s) = r.sides[p] else { continue };
                let a_side = (0..n_players).find_map(|q| (reg.players[q].team == Some(Team::A)).then(|| r.sides[q]).flatten());
                if let Some(a_side) = a_side {
                    reg.players[p].team = Some(if s == a_side { Team::A } else { Team::B });
                    break;
                }
            }
        }
    }
    let mut score = [0u16, 0u16];
    for r in rounds.iter_mut() {
        let a_side = (0..n_players).find_map(|q| (reg.players[q].team == Some(Team::A)).then(|| r.sides[q]).flatten());
        if let (Some(a_side), Some(w)) = (a_side, r.winner) {
            score[if w == a_side { 0 } else { 1 }] += 1;
        }
        r.score_after = score;
    }
    // team names: clan names were [T, CT] in the first round -> A was CT
    let team_names = [team_names_raw[1].clone(), team_names_raw[0].clone()];

    // ---------------- pass 3: grenade flight paths
    progress(0.65, "гранаты");
    let mut grenades = vec![];
    match run(inputs(huf, &[], &[], &[], wanted.clone(), true), ParsingMode::Normal, bytes) {
        Ok(g) => grenades = grenade_paths(&g, &reg, &windows),
        Err(e) => warnings.push(format!("траектории гранат: {e}")),
    }

    // ---------------- pass 4: inputs
    if opts.inputs {
        progress(0.72, "клавиши и мышь (медленный проход)");
        match run(inputs(huf, INPUT_PROPS, &[], &[], wanted.clone(), false), ParsingMode::Normal, bytes) {
            Ok(o) => {
                let filled = fill_inputs(&o, &reg, &mut timeline);
                if filled > 0 {
                    timeline.has_inputs = true;
                } else {
                    warnings.push("в демке нет данных клавиш/мыши".into());
                    for t in timeline.tracks.iter_mut() {
                        t.buttons.clear();
                        t.mouse_dx.clear();
                        t.mouse_dy.clear();
                    }
                }
            }
            Err(e) => warnings.push(format!("клавиши и мышь: {e}")),
        }
    }

    progress(0.97, "готово");
    let match_id = regex::Regex::new(r"(?i)1-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
        .ok()
        .and_then(|re| re.find(source_file).map(|m| m.as_str().to_lowercase()));
    Ok(MatchData {
        meta: MatchMeta {
            map,
            match_id,
            source_file: source_file.to_string(),
            server: header.get("server_name").cloned(),
            demo_build: header.get("demo_version_name").or_else(|| header.get("patch_version")).cloned(),
            knife_round: knife,
            team_names,
            parse_secs: t0.elapsed().as_secs_f32(),
            warnings,
        },
        players: reg.players,
        rounds,
        events,
        grenades,
        timeline,
        strings: strings.list,
    })
}

fn grenade_paths(out: &DemoOutput, reg: &Registry, windows: &[(i32, i32)]) -> Vec<GrenadePath> {
    let c = Cols::new(out);
    let (Some(tick_c), Some(x), Some(y), Some(z)) = (c.get("tick"), c.get("x"), c.get("y"), c.get("z")) else {
        return vec![];
    };
    let id_c = c.get("grenade_entity_id").or_else(|| c.get("entity_id"));
    let type_c = c.get("grenade_type");
    let sid_c = c.get("steamid");
    // entity id -> rows (tick, position, kind, thrower steamid)
    type Row = (i32, Vec3, Option<GrenadeKind>, Option<u64>);
    let mut by_id: AHashMap<i64, Vec<Row>> = AHashMap::default();
    for i in 0..len_of(tick_c) {
        let Some(tick) = f64_at(tick_c, i) else { continue };
        let pos = Vec3::new(
            f64_at(x, i).unwrap_or(f64::NAN) as f32,
            f64_at(y, i).unwrap_or(f64::NAN) as f32,
            f64_at(z, i).unwrap_or(f64::NAN) as f32,
        );
        if !pos.is_valid() {
            continue;
        }
        let ty = type_c.and_then(|t| str_at(t, i));
        if ty.is_some_and(|t| t.to_lowercase().contains("inferno")) {
            continue;
        }
        let id = id_c.and_then(|c| f64_at(c, i)).unwrap_or(-1.0) as i64;
        by_id.entry(id).or_default().push((tick as i32, pos, ty.and_then(GrenadeKind::from_name), sid_c.and_then(|s| u64_at(s, i))));
    }
    let round_of = |tick: i32| -> Option<u16> {
        let i = windows.partition_point(|w| w.1 < tick);
        (i < windows.len() && tick >= windows[i].0 - 64 * 2).then_some(i as u16 + 1)
    };
    let mut paths = vec![];
    for (_, mut rows) in by_id {
        rows.sort_by_key(|r| r.0);
        // one entity id is reused for different grenades: split on gaps
        let mut seg: Vec<(i32, Vec3, Option<GrenadeKind>, Option<u64>)> = vec![];
        let mut flush = |seg: &mut Vec<(i32, Vec3, Option<GrenadeKind>, Option<u64>)>| {
            if seg.len() >= 2
                && let (Some(kind), Some(round)) = (seg.iter().find_map(|r| r.2), round_of(seg[0].0)) {
                    let mut points: Vec<(i32, Vec3)> = vec![];
                    for (k, r) in seg.iter().enumerate() {
                        if k == 0 || k == seg.len() - 1 || points.last().is_some_and(|l| r.0 - l.0 >= 4) {
                            points.push((r.0, r.1));
                        }
                    }
                    paths.push(GrenadePath {
                        round,
                        kind,
                        thrower: reg.get(seg.iter().find_map(|r| r.3)),
                        start_tick: seg[0].0,
                        end_tick: seg[seg.len() - 1].0,
                        points,
                    });
                }
            seg.clear();
        };
        for r in rows {
            if seg.last().is_some_and(|l| r.0 - l.0 > 32) {
                flush(&mut seg);
            }
            seg.push(r);
        }
        flush(&mut seg);
    }
    paths.sort_by_key(|p| p.start_tick);
    paths
}

fn fill_inputs(out: &DemoOutput, reg: &Registry, tl: &mut Timeline) -> usize {
    let c = Cols::new(out);
    let (Some(tick_c), Some(sid_c)) = (c.get("tick"), c.get("steamid")) else { return 0 };
    let n = tl.ticks.len();
    for t in tl.tracks.iter_mut() {
        t.buttons = vec![0; n];
        t.mouse_dx = vec![0; n];
        t.mouse_dy = vec![0; n];
    }
    let bits: Vec<(u8, Option<&VarVec>)> = vec![
        (button::FORWARD, c.get("FORWARD")),
        (button::BACK, c.get("BACK")),
        (button::LEFT, c.get("LEFT")),
        (button::RIGHT, c.get("RIGHT")),
        (button::FIRE, c.get("FIRE")),
        (button::JUMP, c.get("JUMP")),
        (button::DUCK, c.get("DUCK")),
    ];
    let (dx, dy) = (c.get("usercmd_mouse_dx"), c.get("usercmd_mouse_dy"));
    let mut filled = 0usize;
    let mut last_frame = 0usize;
    for i in 0..len_of(tick_c) {
        let Some(tick) = f64_at(tick_c, i).map(|t| t as i32) else { continue };
        let Some(p) = reg.get(u64_at(sid_c, i)) else { continue };
        let f = if tl.ticks.get(last_frame) == Some(&tick) {
            last_frame
        } else {
            match tl.ticks.binary_search(&tick) {
                Ok(f) => f,
                Err(_) => continue,
            }
        };
        last_frame = f;
        let t = &mut tl.tracks[p as usize];
        let mut b = 0u8;
        for (bit, col) in &bits {
            if col.is_some_and(|c| bool_at(c, i)) {
                b |= bit;
            }
        }
        let mx = dx.and_then(|c| f64_at(c, i)).unwrap_or(0.0);
        let my = dy.and_then(|c| f64_at(c, i)).unwrap_or(0.0);
        if b != 0 || mx != 0.0 || my != 0.0 {
            filled += 1;
        }
        t.buttons[f] = b;
        t.mouse_dx[f] = mx.clamp(-32000.0, 32000.0) as i16;
        t.mouse_dy[f] = my.clamp(-32000.0, 32000.0) as i16;
    }
    filled
}
