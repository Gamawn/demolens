//! FACEIT Data API v4 (match discovery, scores, official stats) and the Downloads API (signed demo URLs).
//! Only official endpoints are used. Without a Downloads-scoped token the demo is fetched by the user in
//! the browser and picked up from the Downloads folder (see `watcher`).

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const API: &str = "https://open.faceit.com/data/v4";
const DOWNLOADS_API: &str = "https://open.faceit.com/download/v2/demos/download";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TeamInfo {
    pub name: String,
    pub players: Vec<String>,
    pub score: Option<u16>,
    pub won: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlayerLine {
    pub nickname: String,
    pub kills: u32,
    pub deaths: u32,
    pub assists: u32,
    pub headshots: u32,
    pub adr: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MatchInfo {
    pub match_id: String,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub status: String,
    pub map: Option<String>,
    pub competition: Option<String>,
    pub teams: Vec<TeamInfo>,
    pub demo_urls: Vec<String>,
    /// Official per-player stats (after the match), for cross-checking our numbers.
    pub stats: Vec<PlayerLine>,
}

impl MatchInfo {
    pub fn players(&self) -> impl Iterator<Item = &String> {
        self.teams.iter().flat_map(|t| t.players.iter())
    }
    pub fn has_player(&self, nick: &str) -> bool {
        let l = nick.to_lowercase();
        self.players().any(|p| p.to_lowercase() == l)
    }
    /// (own score, enemy score, team index) for the team of `nick`.
    pub fn score_for(&self, nick: &str) -> Option<(u16, u16, usize)> {
        let l = nick.to_lowercase();
        let i = self.teams.iter().position(|t| t.players.iter().any(|p| p.to_lowercase() == l))?;
        let own = self.teams[i].score?;
        let other = self.teams.get(1 - i.min(1))?.score?;
        Some((own, other, i))
    }
}

#[derive(Debug, Clone)]
pub struct Client {
    agent: ureq::Agent,
    key: String,
}

fn as_u32(v: &Value) -> u32 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0) as u32,
        Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0) as u32,
        _ => 0,
    }
}

fn as_f32(v: &Value) -> Option<f32> {
    match v {
        Value::Number(n) => n.as_f64().map(|f| f as f32),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn agent(timeout: Option<Duration>) -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(timeout)
        .user_agent("demolens/0.1")
        .build();
    ureq::Agent::new_with_config(cfg)
}

impl Client {
    pub fn new(key: &str) -> Self {
        Client { agent: agent(Some(Duration::from_secs(30))), key: key.trim().to_string() }
    }

    fn get(&self, path_and_query: &str) -> Result<Value> {
        if self.key.is_empty() {
            bail!("нет API-ключа FACEIT (Настройки → API-ключ)");
        }
        let mut resp = self
            .agent
            .get(format!("{API}{path_and_query}"))
            .header("Authorization", format!("Bearer {}", self.key))
            .header("Accept", "application/json")
            .call()
            .map_err(|e| anyhow!("FACEIT недоступен: {e}"))?;
        let status = resp.status().as_u16();
        match status {
            200 => Ok(resp.body_mut().read_json::<Value>()?),
            401 | 403 => bail!("API-ключ FACEIT не подходит ({status})"),
            404 => bail!("не найдено (404)"),
            429 => bail!("FACEIT ограничил частоту запросов (429), попробую позже"),
            s => bail!("FACEIT ответил {s}"),
        }
    }

    pub fn player_id(&self, nickname: &str) -> Result<(String, String)> {
        let v = self.get(&format!("/players?nickname={}&game=cs2", urlenc(nickname)))?;
        let id = v["player_id"].as_str().ok_or_else(|| anyhow!("игрок {nickname} не найден"))?.to_string();
        let nick = v["nickname"].as_str().unwrap_or(nickname).to_string();
        Ok((id, nick))
    }

    /// Recent CS2 matches of a player, newest first (only ids, teams, score, time).
    pub fn history(&self, player_id: &str, limit: u32) -> Result<Vec<MatchInfo>> {
        let mut out = vec![];
        let mut offset = 0;
        while out.len() < limit as usize {
            let page = (limit as usize - out.len()).min(100);
            let v = self.get(&format!("/players/{player_id}/history?game=cs2&offset={offset}&limit={page}"))?;
            let items = v["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                break;
            }
            for it in &items {
                let mut m = MatchInfo {
                    match_id: it["match_id"].as_str().unwrap_or_default().to_string(),
                    started_at: it["started_at"].as_i64(),
                    finished_at: it["finished_at"].as_i64(),
                    status: it["status"].as_str().unwrap_or_default().to_string(),
                    competition: it["competition_name"].as_str().map(String::from),
                    ..Default::default()
                };
                let winner = it["results"]["winner"].as_str().unwrap_or_default();
                for fk in ["faction1", "faction2"] {
                    let t = &it["teams"][fk];
                    if t.is_null() {
                        continue;
                    }
                    m.teams.push(TeamInfo {
                        name: t["nickname"].as_str().or(t["name"].as_str()).unwrap_or(fk).to_string(),
                        players: t["players"]
                            .as_array()
                            .map(|a| a.iter().filter_map(|p| p["nickname"].as_str().map(String::from)).collect())
                            .unwrap_or_default(),
                        score: it["results"]["score"][fk].as_u64().map(|s| s as u16),
                        won: if winner.is_empty() { None } else { Some(winner == fk) },
                    });
                }
                if !m.match_id.is_empty() {
                    out.push(m);
                }
            }
            offset += items.len();
            if items.len() < page {
                break;
            }
        }
        Ok(out)
    }

    /// Full match info: map, demo URL, rosters, and the official stats once the match is over.
    pub fn match_info(&self, match_id: &str) -> Result<MatchInfo> {
        let v = self.get(&format!("/matches/{match_id}"))?;
        let mut m = MatchInfo {
            match_id: match_id.to_string(),
            started_at: v["started_at"].as_i64().or(v["configured_at"].as_i64()),
            finished_at: v["finished_at"].as_i64(),
            status: v["status"].as_str().unwrap_or_default().to_string(),
            competition: v["competition_name"].as_str().map(String::from),
            map: v["voting"]["map"]["pick"].as_array().and_then(|a| a.first()).and_then(|x| x.as_str()).map(String::from),
            demo_urls: v["demo_url"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            ..Default::default()
        };
        let winner = v["results"]["winner"].as_str().unwrap_or_default();
        for fk in ["faction1", "faction2"] {
            let t = &v["teams"][fk];
            if t.is_null() {
                continue;
            }
            let roster = t["roster"].as_array().or(t["players"].as_array());
            m.teams.push(TeamInfo {
                name: t["name"].as_str().unwrap_or(fk).to_string(),
                players: roster.map(|a| a.iter().filter_map(|p| p["nickname"].as_str().map(String::from)).collect()).unwrap_or_default(),
                score: v["results"]["score"][fk].as_u64().map(|s| s as u16),
                won: if winner.is_empty() { None } else { Some(winner == fk) },
            });
        }
        if m.status.eq_ignore_ascii_case("FINISHED")
            && let Ok(st) = self.get(&format!("/matches/{match_id}/stats")) {
                let r = &st["rounds"][0];
                if m.map.is_none() {
                    m.map = r["round_stats"]["Map"].as_str().map(String::from);
                }
                for t in r["teams"].as_array().cloned().unwrap_or_default() {
                    let nicks: Vec<String> =
                        t["players"].as_array().map(|a| a.iter().filter_map(|p| p["nickname"].as_str().map(String::from)).collect()).unwrap_or_default();
                    let final_score = as_f32(&t["team_stats"]["Final Score"]).map(|f| f as u16);
                    if let Some(team) = m.teams.iter_mut().find(|x| x.players.iter().any(|p| nicks.contains(p)))
                        && final_score.is_some() {
                            team.score = final_score;
                        }
                    for p in t["players"].as_array().cloned().unwrap_or_default() {
                        let s = &p["player_stats"];
                        m.stats.push(PlayerLine {
                            nickname: p["nickname"].as_str().unwrap_or_default().to_string(),
                            kills: as_u32(&s["Kills"]),
                            deaths: as_u32(&s["Deaths"]),
                            assists: as_u32(&s["Assists"]),
                            headshots: as_u32(&s["Headshots"]),
                            adr: as_f32(&s["ADR"]),
                        });
                    }
                }
            }
        Ok(m)
    }
}

pub fn urlenc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

// ------------------------------------------------------------------ Downloads API

#[derive(Debug)]
pub enum DownloadError {
    /// The token lacks the Downloads scope or is invalid: switch to browser mode.
    Rejected(String),
    Other(anyhow::Error),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::Rejected(s) => write!(f, "токен Downloads API не принят: {s}"),
            DownloadError::Other(e) => write!(f, "{e}"),
        }
    }
}

/// Ask the Downloads API for a short-lived signed URL of `resource_url` (a match's `demo_url`).
pub fn signed_demo_url(token: &str, resource_url: &str) -> Result<String, DownloadError> {
    let a = agent(Some(Duration::from_secs(30)));
    let mut resp = a
        .post(DOWNLOADS_API)
        .header("Authorization", format!("Bearer {}", token.trim()))
        .header("Accept", "application/json")
        .send_json(serde_json::json!({ "resource_url": resource_url }))
        .map_err(|e| DownloadError::Other(anyhow!("Downloads API недоступен: {e}")))?;
    let status = resp.status().as_u16();
    let body: Value = resp.body_mut().read_json().unwrap_or(Value::Null);
    match status {
        200 => body["payload"]["download_url"]
            .as_str()
            .or(body["payload"]["downloadUrl"].as_str())
            .map(String::from)
            .ok_or_else(|| DownloadError::Other(anyhow!("в ответе нет download_url"))),
        401 | 403 => Err(DownloadError::Rejected(format!("{status} {}", body["errors"][0]["message"].as_str().unwrap_or("")))),
        s => Err(DownloadError::Other(anyhow!("Downloads API ответил {s}"))),
    }
}

/// Stream `url` into `dir`, named after the match; `progress(done, total)`.
pub fn download(url: &str, dir: &Path, match_id: &str, progress: &dyn Fn(u64, Option<u64>)) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let a = agent(None);
    let resp = a.get(url).call().map_err(|e| anyhow!("загрузка: {e}"))?;
    if resp.status().as_u16() != 200 {
        bail!("загрузка: сервер ответил {}", resp.status());
    }
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok());
    let path_part = url.split('?').next().unwrap_or(url).to_lowercase();
    let ext = if path_part.ends_with(".gz") {
        "dem.gz"
    } else if path_part.ends_with(".dem") {
        "dem"
    } else {
        "dem.zst"
    };
    let dst = dir.join(format!("{match_id}-1-1.{ext}"));
    let part = dst.with_extension("part");
    let mut reader = resp.into_body().into_reader();
    let mut out = std::io::BufWriter::new(std::fs::File::create(&part)?);
    let mut buf = vec![0u8; 1 << 16];
    let mut done = 0u64;
    let mut last = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        done += n as u64;
        if done - last > 1 << 20 {
            progress(done, total);
            last = done;
        }
    }
    out.flush()?;
    drop(out);
    std::fs::rename(&part, &dst)?;
    progress(done, total);
    Ok(dst)
}
