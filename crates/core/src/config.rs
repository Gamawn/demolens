//! Settings and data locations.
//!
//! Data dir: `DEMOLENS_HOME` if set, else `%APPDATA%\demolens`. On first start the nick, party, API key
//! and downloads folder are imported from the old Python tool (`%APPDATA%\cs2demo\config.json`).

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Your FACEIT nickname: whose matches are discovered and who is in focus.
    pub nick: String,
    /// Friends: if `nick` is not in a match, the first of these who is becomes the focus.
    pub party: Vec<String>,
    /// FACEIT Data API key (server side) from developers.faceit.com.
    pub api_key: String,
    /// Token with the "Downloads API" scope. Empty = browser-assisted downloads.
    pub downloads_token: String,
    /// Folders watched for demos downloaded from the match room.
    pub watch_dirs: Vec<PathBuf>,
    /// Open the match room in the browser as soon as a new match needs its demo.
    pub auto_open_room: bool,
    /// Check FACEIT for new matches every N minutes (0 = only on demand).
    pub poll_minutes: u32,
    /// How many recent matches to list.
    pub history_limit: u32,
    /// Read buttons and mouse deltas (slower parse).
    pub parse_inputs: bool,
    /// Delete the demo file after a successful parse.
    pub delete_demo_after: bool,
    /// Mouse DPI, for cm/360 (0 = unknown).
    pub mouse_dpi: u32,
    /// In-game sensitivity, if known (0 = estimate from the demo).
    pub sensitivity: f32,
    /// FACEIT site language for room links.
    pub lang: String,
    /// The Downloads API refused the token: don't try again until it changes.
    pub downloads_token_rejected: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            nick: String::new(),
            party: vec![],
            api_key: String::new(),
            downloads_token: String::new(),
            watch_dirs: vec![default_downloads()],
            auto_open_room: false,
            poll_minutes: 10,
            history_limit: 30,
            parse_inputs: true,
            delete_demo_after: false,
            mouse_dpi: 0,
            sensitivity: 0.0,
            lang: "ru".into(),
            downloads_token_rejected: None,
        }
    }
}

pub fn default_downloads() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("Downloads")
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    pub fn resolve(explicit: Option<&Path>) -> Self {
        let root = explicit
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("DEMOLENS_HOME").map(PathBuf::from))
            .unwrap_or_else(|| appdata().join("demolens"));
        Paths { root }
    }
    pub fn config(&self) -> PathBuf {
        self.root.join("config.json")
    }
    pub fn library(&self) -> PathBuf {
        self.root.join("library.json")
    }
    pub fn matches(&self) -> PathBuf {
        self.root.join("matches")
    }
    pub fn match_dir(&self, key: &str) -> PathBuf {
        self.matches().join(sanitize(key))
    }
    pub fn maps(&self) -> PathBuf {
        self.root.join("maps")
    }
    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }
    pub fn downloads(&self) -> PathBuf {
        self.root.join("demos")
    }
    pub fn exports(&self) -> PathBuf {
        self.root.join("exports")
    }
}

fn appdata() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect()
}

impl Config {
    pub fn load(paths: &Paths) -> Config {
        if let Ok(text) = std::fs::read_to_string(paths.config())
            && let Ok(c) = serde_json::from_str::<Config>(&text) {
                return c;
            }
        let mut c = Config::default();
        c.import_legacy();
        if std::env::var("FACEIT_API_KEY").is_ok_and(|k| !k.is_empty()) && c.api_key.is_empty() {
            c.api_key = std::env::var("FACEIT_API_KEY").unwrap_or_default();
        }
        let _ = c.save(paths);
        c
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        write_atomic(&paths.config(), serde_json::to_string_pretty(self)?.as_bytes())
    }

    /// Pull nick, party, key and downloads folder from the old cs2q.py config.
    fn import_legacy(&mut self) {
        let p = appdata().join("cs2demo").join("config.json");
        let Ok(text) = std::fs::read_to_string(p) else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return };
        if let Some(s) = v.get("nick").and_then(|x| x.as_str()) {
            self.nick = s.to_string();
        }
        if let Some(a) = v.get("party").and_then(|x| x.as_array()) {
            self.party = a.iter().filter_map(|x| x.as_str().map(String::from)).collect();
        }
        if let Some(s) = v.get("api_key").and_then(|x| x.as_str()) {
            self.api_key = s.to_string();
        }
        if let Some(s) = v.get("downloads").and_then(|x| x.as_str()) {
            let d = PathBuf::from(s);
            if !self.watch_dirs.contains(&d) {
                self.watch_dirs.insert(0, d);
            }
        }
        if let Some(b) = v.get("auto_open").and_then(|x| x.as_bool()) {
            self.auto_open_room = b;
        }
        if let Some(s) = v.get("lang").and_then(|x| x.as_str()) {
            self.lang = s.to_string();
        }
    }

    pub fn room_url(&self, match_id: &str) -> String {
        let lang = if self.lang.is_empty() { "en" } else { self.lang.as_str() };
        format!("https://www.faceit.com/{lang}/cs2/room/{match_id}")
    }

    pub fn downloads_usable(&self) -> bool {
        !self.downloads_token.is_empty() && self.downloads_token_rejected.as_deref() != Some(self.downloads_token.as_str())
    }
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
