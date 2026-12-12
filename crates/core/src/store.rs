//! Persistence: the match library index (`library.json`) and per-match files
//! (`matches/<key>/match.bin.zst` with the parsed match, `analysis.json`).
//!
//! The 64 Hz timeline is quantised (positions 1/16 unit, angles 0.001°), delta-coded and zstd-compressed:
//! about 5–10 MB per match instead of ~150 MB raw.

use crate::analysis::Analysis;
use crate::config::{Paths, write_atomic};
use crate::demo::model::*;
use crate::faceit::MatchInfo;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// ------------------------------------------------------------------ library

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    /// Known from FACEIT, details not fetched yet.
    New,
    /// Waiting for the demo file (click "Watch demo" in the room).
    NeedDemo,
    Downloading,
    /// Demo file found, waiting to be parsed.
    Ready,
    Processing,
    Done,
    Failed,
    /// Match not finished / no demo on FACEIT.
    NoDemo,
}

impl Stage {
    pub fn label_ru(self) -> &'static str {
        match self {
            Stage::New => "новый",
            Stage::NeedDemo => "ждёт демку",
            Stage::Downloading => "качается",
            Stage::Ready => "скачано",
            Stage::Processing => "разбор",
            Stage::Done => "готово",
            Stage::Failed => "ошибка",
            Stage::NoDemo => "нет демки",
        }
    }
    pub fn busy(self) -> bool {
        matches!(self, Stage::Downloading | Stage::Processing)
    }
}

/// One player's line in the match summary (computed for everyone, shown for the focus).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SummaryLine {
    pub name: String,
    pub team_a: bool,
    pub kills: u32,
    pub deaths: u32,
    pub assists: u32,
    pub adr: f32,
    pub hs_pct: f32,
    pub kast: f32,
    pub rating: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Summary {
    /// `analysis::VERSION` the numbers come from; 0 = written before this was recorded.
    #[serde(default)]
    pub version: u32,
    pub map: String,
    pub rounds: u16,
    /// [team A, team B]
    pub score: [u16; 2],
    pub lines: Vec<SummaryLine>,
    pub has_inputs: bool,
    pub parse_secs: f32,
}

impl Summary {
    pub fn line(&self, nick: &str) -> Option<&SummaryLine> {
        let l = nick.to_lowercase();
        self.lines.iter().find(|x| x.name.to_lowercase() == l)
    }
    /// (own, enemy, won) from the point of view of `nick`'s team.
    pub fn score_for(&self, nick: &str) -> Option<(u16, u16)> {
        let line = self.line(nick)?;
        Some(if line.team_a { (self.score[0], self.score[1]) } else { (self.score[1], self.score[0]) })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// FACEIT match id, or `local-<file stem>` for other demos.
    pub key: String,
    pub faceit: Option<MatchInfo>,
    pub demo_path: Option<PathBuf>,
    pub stage: Stage,
    pub error: Option<String>,
    /// Player in focus for this match (defaults to the configured nick or a party member).
    pub focus: Option<String>,
    pub added_at: i64,
    pub processed_at: Option<i64>,
    pub summary: Option<Summary>,
    #[serde(skip)]
    pub progress: Option<(f32, String)>,
}

impl Entry {
    pub fn new(key: &str) -> Self {
        Entry {
            key: key.to_string(),
            faceit: None,
            demo_path: None,
            stage: Stage::New,
            error: None,
            focus: None,
            added_at: chrono::Utc::now().timestamp(),
            processed_at: None,
            summary: None,
            progress: None,
        }
    }
    pub fn is_faceit(&self) -> bool {
        self.key.starts_with("1-")
    }
    pub fn map(&self) -> Option<&str> {
        self.summary.as_ref().map(|s| s.map.as_str()).or(self.faceit.as_ref().and_then(|f| f.map.as_deref()))
    }
    pub fn time(&self) -> i64 {
        self.played_at().unwrap_or(self.added_at)
    }
    /// When the match was really played; unknown for demos outside FACEIT.
    pub fn played_at(&self) -> Option<i64> {
        self.faceit.as_ref().and_then(|f| f.started_at)
    }
    /// FACEIT removes demos after about 30 days.
    pub fn demo_expires_in_days(&self) -> Option<i64> {
        let t = self.faceit.as_ref()?.finished_at.or(self.faceit.as_ref()?.started_at)?;
        Some(30 - (chrono::Utc::now().timestamp() - t) / 86400)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Library {
    pub entries: Vec<Entry>,
}

impl Library {
    pub fn load(paths: &Paths) -> Library {
        let mut lib: Library =
            std::fs::read_to_string(paths.library()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        for e in lib.entries.iter_mut() {
            // work interrupted by closing the app starts over
            match e.stage {
                Stage::Processing => e.stage = Stage::Ready,
                Stage::Downloading => e.stage = Stage::NeedDemo,
                _ => {}
            }
        }
        lib.sort();
        lib
    }
    pub fn save(&self, paths: &Paths) -> Result<()> {
        write_atomic(&paths.library(), serde_json::to_string_pretty(self)?.as_bytes())
    }
    pub fn get(&self, key: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.key == key)
    }
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.key == key)
    }
    pub fn upsert(&mut self, key: &str) -> &mut Entry {
        if let Some(i) = self.entries.iter().position(|e| e.key == key) {
            return &mut self.entries[i];
        }
        self.entries.push(Entry::new(key));
        self.entries.last_mut().unwrap()
    }
    pub fn sort(&mut self) {
        self.entries.sort_by_key(|e| std::cmp::Reverse(e.time()));
    }
}

// ------------------------------------------------------------------ match files

const MATCH_FILE: &str = "match.bin.zst";
const ANALYSIS_FILE: &str = "analysis.json";
const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize)]
struct StoredMatch {
    format: u32,
    data: MatchData,
    tick_deltas: Vec<i32>,
    tracks: Vec<PackedTrack>,
}

#[derive(Serialize, Deserialize, Default)]
struct PackedTrack {
    x: Vec<i32>,
    y: Vec<i32>,
    z: Vec<i32>,
    yaw: Vec<i32>,
    pitch: Vec<i32>,
    health: Vec<i32>,
    armor: Vec<i32>,
    weapon: Vec<i32>,
    place: Vec<i32>,
    flags: Vec<i32>,
    duck: Vec<i32>,
    flash: Vec<i32>,
    punch_pitch: Vec<i32>,
    punch_yaw: Vec<i32>,
    acc_penalty: Vec<i32>,
    shots_fired: Vec<i32>,
    ammo: Vec<i32>,
    spotted_by: Vec<i32>,
    buttons: Vec<i32>,
    mouse_dx: Vec<i32>,
    mouse_dy: Vec<i32>,
}

fn delta(vals: impl Iterator<Item = i64>) -> Vec<i32> {
    let mut prev = 0i64;
    vals.map(|v| {
        let d = (v - prev) as i32;
        prev = v;
        d
    })
    .collect()
}

fn undelta(d: &[i32]) -> impl Iterator<Item = i64> + '_ {
    let mut acc = 0i64;
    d.iter().map(move |&x| {
        acc += x as i64;
        acc
    })
}

/// Quantise floats; non-finite values repeat the previous one (restored as NaN from the PRESENT flag).
fn qf(v: &[f32], scale: f32) -> Vec<i32> {
    let mut prev = 0i64;
    delta(v.iter().map(|&x| {
        if x.is_finite() {
            prev = (x * scale).round() as i64;
        }
        prev
    }))
}

fn uf(d: &[i32], scale: f32) -> Vec<f32> {
    undelta(d).map(|v| v as f32 / scale).collect()
}

fn pack(t: &Track) -> PackedTrack {
    let qi = |v: &mut dyn Iterator<Item = i64>| delta(v);
    PackedTrack {
        x: qf(&t.x, 16.0),
        y: qf(&t.y, 16.0),
        z: qf(&t.z, 16.0),
        yaw: qf(&t.yaw, 1000.0),
        pitch: qf(&t.pitch, 1000.0),
        health: qi(&mut t.health.iter().map(|&v| v as i64)),
        armor: qi(&mut t.armor.iter().map(|&v| v as i64)),
        weapon: qi(&mut t.weapon.iter().map(|&v| v as i64)),
        place: qi(&mut t.place.iter().map(|&v| v as i64)),
        flags: qi(&mut t.flags.iter().map(|&v| v as i64)),
        duck: qi(&mut t.duck.iter().map(|&v| v as i64)),
        flash: qf(&t.flash, 100.0),
        punch_pitch: qf(&t.punch_pitch, 1000.0),
        punch_yaw: qf(&t.punch_yaw, 1000.0),
        acc_penalty: qf(&t.acc_penalty, 100000.0),
        shots_fired: qi(&mut t.shots_fired.iter().map(|&v| v as i64)),
        ammo: qi(&mut t.ammo.iter().map(|&v| v as i64)),
        spotted_by: qi(&mut t.spotted_by.iter().map(|&v| v as i64)),
        buttons: qi(&mut t.buttons.iter().map(|&v| v as i64)),
        mouse_dx: qi(&mut t.mouse_dx.iter().map(|&v| v as i64)),
        mouse_dy: qi(&mut t.mouse_dy.iter().map(|&v| v as i64)),
    }
}

fn unpack(p: &PackedTrack) -> Track {
    let flags: Vec<u16> = undelta(&p.flags).map(|v| v as u16).collect();
    let mut t = Track {
        x: uf(&p.x, 16.0),
        y: uf(&p.y, 16.0),
        z: uf(&p.z, 16.0),
        yaw: uf(&p.yaw, 1000.0),
        pitch: uf(&p.pitch, 1000.0),
        health: undelta(&p.health).map(|v| v as u8).collect(),
        armor: undelta(&p.armor).map(|v| v as u8).collect(),
        weapon: undelta(&p.weapon).map(|v| v as u16).collect(),
        place: undelta(&p.place).map(|v| v as u16).collect(),
        flags,
        duck: undelta(&p.duck).map(|v| v as u8).collect(),
        flash: uf(&p.flash, 100.0),
        punch_pitch: uf(&p.punch_pitch, 1000.0),
        punch_yaw: uf(&p.punch_yaw, 1000.0),
        acc_penalty: uf(&p.acc_penalty, 100000.0),
        shots_fired: undelta(&p.shots_fired).map(|v| v as u16).collect(),
        ammo: undelta(&p.ammo).map(|v| v as i16).collect(),
        spotted_by: undelta(&p.spotted_by).map(|v| v as u32).collect(),
        buttons: undelta(&p.buttons).map(|v| v as u8).collect(),
        mouse_dx: undelta(&p.mouse_dx).map(|v| v as i16).collect(),
        mouse_dy: undelta(&p.mouse_dy).map(|v| v as i16).collect(),
    };
    for f in 0..t.flags.len() {
        if t.flags[f] & flag::PRESENT == 0 {
            t.x[f] = f32::NAN;
            t.y[f] = f32::NAN;
            t.z[f] = f32::NAN;
            t.yaw[f] = f32::NAN;
            t.pitch[f] = f32::NAN;
        }
    }
    t
}

pub fn save_match(dir: &Path, m: &MatchData) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut data = m.clone();
    let tracks: Vec<PackedTrack> = m.timeline.tracks.iter().map(pack).collect();
    let tick_deltas = delta(m.timeline.ticks.iter().map(|&t| t as i64));
    data.timeline.tracks.clear();
    data.timeline.ticks.clear();
    let stored = StoredMatch { format: FORMAT, data, tick_deltas, tracks };
    let raw = postcard::to_stdvec(&stored).context("сериализация матча")?;
    let packed = zstd::bulk::compress(&raw, 9)?;
    write_atomic(&dir.join(MATCH_FILE), &packed)
}

pub fn load_match(dir: &Path) -> Result<MatchData> {
    let packed = std::fs::read(dir.join(MATCH_FILE)).with_context(|| format!("нет файла матча в {}", dir.display()))?;
    let raw = zstd::stream::decode_all(&packed[..])?;
    let stored: StoredMatch = postcard::from_bytes(&raw).context("файл матча повреждён или старого формата")?;
    if stored.format != FORMAT {
        bail!("файл матча старого формата, нужен повторный разбор");
    }
    let mut m = stored.data;
    m.timeline.ticks = undelta(&stored.tick_deltas).map(|v| v as i32).collect();
    m.timeline.tracks = stored.tracks.iter().map(unpack).collect();
    // matches stored by earlier versions have the tail of a round in the next one
    m.events.settle(&m.rounds);
    Ok(m)
}

pub fn has_match(dir: &Path) -> bool {
    dir.join(MATCH_FILE).exists()
}

pub fn save_analysis(dir: &Path, a: &Analysis) -> Result<()> {
    write_atomic(&dir.join(ANALYSIS_FILE), serde_json::to_string(a)?.as_bytes())
}

pub fn load_analysis(dir: &Path) -> Result<Analysis> {
    let t = std::fs::read_to_string(dir.join(ANALYSIS_FILE))?;
    let a: Analysis = serde_json::from_str(&t).context("analysis.json старого формата")?;
    if a.version != crate::analysis::VERSION {
        bail!("анализ старой версии");
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_roundtrip() {
        let mut t = Track::with_len(5, true);
        for f in 0..5 {
            t.x[f] = 100.0 + f as f32 * 1.5;
            t.y[f] = -2000.25;
            t.z[f] = 11700.0;
            t.yaw[f] = -179.5 + f as f32 * 90.0;
            t.pitch[f] = 12.345;
            t.flags[f] = flag::PRESENT | flag::ALIVE;
            t.mouse_dx[f] = -5;
            t.acc_penalty[f] = 0.0123;
        }
        t.flags[2] = 0;
        t.x[2] = f32::NAN;
        let u = unpack(&pack(&t));
        assert!((u.x[4] - 106.0).abs() < 0.07);
        assert!(u.x[2].is_nan());
        assert!((u.yaw[3] - 90.5).abs() < 0.001);
        assert!((u.acc_penalty[1] - 0.0123).abs() < 0.00002);
        assert_eq!(u.mouse_dx[0], -5);
        assert_eq!(u.flags[1], flag::PRESENT | flag::ALIVE);
    }
}
