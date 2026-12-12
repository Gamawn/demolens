//! Background work: find new matches on FACEIT, wait for (or download) their demos, parse, analyse,
//! store. Two worker threads: "net" (FACEIT API, downloads, watching the Downloads folder) and "cpu"
//! (parsing and analysis, one demo at a time). The library is shared with the GUI behind a lock.

use crate::analysis::{self, Analysis};
use crate::config::{Config, Paths, sanitize};
use crate::demo::{self, MatchData, Team};
use crate::faceit::{self, Client, DownloadError, MatchInfo};
use crate::store::{self, Entry, Library, Stage, Summary, SummaryLine};
use crate::watcher::{Found, Watcher};
use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum Job {
    /// Look for new matches of the configured nick.
    Discover,
    /// Refresh FACEIT details of one match.
    FetchInfo(String),
    /// Download via the Downloads API.
    Download(String),
    /// Parse and analyse the entry's demo.
    Process(String),
    /// Add a demo file from disk and process it.
    Import(PathBuf),
    /// Recompute the analysis from the stored match (no re-parse).
    Reanalyze(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct LogLine {
    pub at: chrono::DateTime<chrono::Local>,
    pub level: Level,
    pub text: String,
}

pub type Waker = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct Shared {
    pub paths: Paths,
    pub cfg: Arc<RwLock<Config>>,
    pub lib: Arc<RwLock<Library>>,
    pub log: Arc<Mutex<Vec<LogLine>>>,
    waker: Waker,
}

impl Shared {
    pub fn log(&self, level: Level, text: impl Into<String>) {
        let text = text.into();
        eprintln!("[{level:?}] {text}");
        let mut l = self.log.lock().unwrap();
        l.push(LogLine { at: chrono::Local::now(), level, text });
        let n = l.len();
        if n > 500 {
            l.drain(0..n - 500);
        }
        drop(l);
        (self.waker)();
    }
    pub fn wake(&self) {
        (self.waker)();
    }
    pub fn cfg(&self) -> Config {
        self.cfg.read().unwrap().clone()
    }
    fn edit<R>(&self, key: &str, f: impl FnOnce(&mut Entry) -> R) -> Option<R> {
        let mut lib = self.lib.write().unwrap();
        let r = lib.get_mut(key).map(f);
        if r.is_some() {
            let _ = lib.save(&self.paths);
        }
        drop(lib);
        self.wake();
        r
    }
    fn set_progress(&self, key: &str, frac: f32, label: &str) {
        if let Some(e) = self.lib.write().unwrap().get_mut(key) {
            e.progress = Some((frac, label.to_string()));
        }
        self.wake();
    }
}

pub struct Pipeline {
    pub shared: Shared,
    net: Sender<Job>,
    cpu: Sender<Job>,
}

impl Pipeline {
    pub fn start(paths: Paths, waker: Waker) -> Pipeline {
        let cfg = Config::load(&paths);
        let lib = Library::load(&paths);
        let shared = Shared {
            paths,
            cfg: Arc::new(RwLock::new(cfg)),
            lib: Arc::new(RwLock::new(lib)),
            log: Arc::new(Mutex::new(vec![])),
            waker,
        };
        let (net_tx, net_rx) = unbounded::<Job>();
        let (cpu_tx, cpu_rx) = unbounded::<Job>();
        {
            let s = shared.clone();
            let cpu = cpu_tx.clone();
            let net = net_tx.clone();
            std::thread::Builder::new().name("net".into()).spawn(move || net_worker(s, net_rx, net, cpu)).expect("net thread");
        }
        {
            let s = shared.clone();
            let net = net_tx.clone();
            std::thread::Builder::new().name("cpu".into()).spawn(move || cpu_worker(s, cpu_rx, net)).expect("cpu thread");
        }
        // demos that were found but not parsed when the app closed
        let pending: Vec<String> = shared.lib.read().unwrap().entries.iter().filter(|e| e.stage == Stage::Ready).map(|e| e.key.clone()).collect();
        for k in pending {
            let _ = cpu_tx.send(Job::Process(k));
        }
        // matches analysed by an earlier version: the list must show the same numbers as the match itself
        let outdated: Vec<String> = shared
            .lib
            .read()
            .unwrap()
            .entries
            .iter()
            .filter(|e| e.stage == Stage::Done && e.summary.as_ref().is_some_and(|s| s.version != analysis::VERSION))
            .map(|e| e.key.clone())
            .collect();
        for k in outdated {
            let _ = cpu_tx.send(Job::Reanalyze(k));
        }
        let p = Pipeline { shared, net: net_tx, cpu: cpu_tx };
        p.send(Job::Discover);
        p
    }

    pub fn send(&self, job: Job) {
        let _ = match job {
            Job::Discover | Job::FetchInfo(_) | Job::Download(_) => self.net.send(job),
            Job::Process(_) | Job::Import(_) | Job::Reanalyze(_) => self.cpu.send(job),
        };
    }

    pub fn save_config(&self, cfg: Config) {
        let _ = cfg.save(&self.shared.paths);
        *self.shared.cfg.write().unwrap() = cfg;
    }

    /// Add matches by FACEIT room links / ids pasted by the user.
    pub fn add_links(&self, text: &str) -> usize {
        let ids = crate::watcher::match_id_in(text);
        for id in &ids {
            {
                let mut lib = self.shared.lib.write().unwrap();
                let e = lib.upsert(id);
                if e.stage == Stage::Failed {
                    e.stage = Stage::New;
                }
                lib.sort();
                let _ = lib.save(&self.shared.paths);
            }
            self.send(Job::FetchInfo(id.clone()));
        }
        self.shared.wake();
        ids.len()
    }

    pub fn set_focus(&self, key: &str, nick: Option<String>) {
        self.shared.edit(key, |e| e.focus = nick);
    }

    pub fn remove(&self, key: &str, delete_files: bool) {
        let mut lib = self.shared.lib.write().unwrap();
        lib.entries.retain(|e| e.key != key);
        let _ = lib.save(&self.shared.paths);
        drop(lib);
        if delete_files {
            let _ = std::fs::remove_dir_all(self.shared.paths.match_dir(key));
        }
        self.shared.wake();
    }

    /// Load the stored match and its analysis (recomputing the analysis if it is outdated).
    pub fn load(&self, key: &str) -> Result<(MatchData, Analysis)> {
        load(&self.shared.paths, key)
    }
}

pub fn load(paths: &Paths, key: &str) -> Result<(MatchData, Analysis)> {
    let dir = paths.match_dir(key);
    let m = store::load_match(&dir)?;
    let a = match store::load_analysis(&dir) {
        Ok(a) => a,
        Err(_) => {
            let a = analysis::analyze(&m);
            let _ = store::save_analysis(&dir, &a);
            a
        }
    };
    Ok((m, a))
}

pub fn open_url(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).creation_flags(CREATE_NO_WINDOW).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// Show a file in the system file manager, selected where that is possible.
pub fn reveal(path: &std::path::Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // explorer parses its command line itself: the quotes go around the path only
        let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path.parent().unwrap_or(path)).spawn();
    }
}

/// Who to focus on in a match: the configured nick, else the first party member who played.
pub fn pick_focus(cfg: &Config, players: &[String]) -> Option<String> {
    let find = |n: &str| players.iter().find(|p| p.to_lowercase() == n.to_lowercase()).cloned();
    if !cfg.nick.is_empty()
        && let Some(p) = find(&cfg.nick) {
            return Some(p);
        }
    cfg.party.iter().find_map(|n| find(n))
}

// ------------------------------------------------------------------ net worker

fn net_worker(s: Shared, rx: Receiver<Job>, net: Sender<Job>, cpu: Sender<Job>) {
    let mut watcher = Watcher::default();
    let mut player: Option<(String, String)> = None; // (nick asked, player id)
    let mut last_discover = Instant::now();
    loop {
        let job = rx.recv_timeout(Duration::from_millis(1500));
        match job {
            Ok(Job::Discover) => {
                last_discover = Instant::now();
                if let Err(e) = discover(&s, &mut player, &net) {
                    s.log(Level::Error, format!("поиск матчей: {e}"));
                }
            }
            Ok(Job::FetchInfo(key)) => {
                if let Err(e) = fetch_info(&s, &key, &net) {
                    s.log(Level::Warn, format!("{}: {e}", short(&key)));
                    s.edit(&key, |e| {
                        if e.stage == Stage::New {
                            e.stage = Stage::NeedDemo;
                        }
                    });
                }
            }
            Ok(Job::Download(key)) => download(&s, &key, &cpu),
            Ok(_) => {}
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                scan(&s, &mut watcher, &cpu);
                let mins = s.cfg.read().unwrap().poll_minutes;
                if mins > 0 && last_discover.elapsed() > Duration::from_secs(mins as u64 * 60) {
                    let _ = net.send(Job::Discover);
                    last_discover = Instant::now();
                }
            }
        }
    }
}

fn short(key: &str) -> String {
    key.chars().take(12).collect::<String>() + "…"
}

fn discover(s: &Shared, player: &mut Option<(String, String)>, net: &Sender<Job>) -> Result<()> {
    let cfg = s.cfg();
    if cfg.api_key.is_empty() {
        s.log(Level::Warn, "нет API-ключа FACEIT — матчи не ищутся. Добавь его в настройках или перетащи демку в окно.");
        return Ok(());
    }
    if cfg.nick.is_empty() {
        s.log(Level::Warn, "не задан ник — укажи его в настройках");
        return Ok(());
    }
    let client = Client::new(&cfg.api_key);
    let pid = match player {
        Some((n, id)) if *n == cfg.nick => id.clone(),
        _ => {
            let (id, _) = client.player_id(&cfg.nick)?;
            *player = Some((cfg.nick.clone(), id.clone()));
            id
        }
    };
    let hist = client.history(&pid, cfg.history_limit.max(1))?;
    let mut new = 0;
    {
        let mut lib = s.lib.write().unwrap();
        for m in hist {
            let exists = lib.get(&m.match_id).is_some();
            let e = lib.upsert(&m.match_id);
            if !exists {
                new += 1;
            }
            if e.faceit.is_none() {
                e.focus = pick_focus(&cfg, &m.players().cloned().collect::<Vec<_>>());
                e.faceit = Some(m);
            }
        }
        lib.sort();
        let _ = lib.save(&s.paths);
    }
    s.wake();
    s.log(Level::Info, if new > 0 { format!("новых матчей: {new}") } else { "новых матчей нет".into() });
    let need: Vec<String> = s
        .lib
        .read()
        .unwrap()
        .entries
        .iter()
        .filter(|e| e.is_faceit() && (e.stage == Stage::New || (e.stage == Stage::NeedDemo && e.faceit.as_ref().is_some_and(|f| f.map.is_none()))))
        .map(|e| e.key.clone())
        .collect();
    for k in need {
        let _ = net.send(Job::FetchInfo(k));
    }
    Ok(())
}

fn fetch_info(s: &Shared, key: &str, net: &Sender<Job>) -> Result<()> {
    let cfg = s.cfg();
    if cfg.api_key.is_empty() {
        s.edit(key, |e| {
            if e.stage == Stage::New {
                e.stage = Stage::NeedDemo;
            }
        });
        return Ok(());
    }
    let info = Client::new(&cfg.api_key).match_info(key)?;
    let finished = info.status.eq_ignore_ascii_case("FINISHED");
    let has_demo = !info.demo_urls.is_empty();
    let players: Vec<String> = info.players().cloned().collect();
    let mut want_download = false;
    let mut open_room = false;
    s.edit(key, |e| {
        let started = e.faceit.as_ref().and_then(|f| f.started_at);
        let mut info = info.clone();
        if info.started_at.is_none() {
            info.started_at = started;
        }
        if e.focus.is_none() {
            e.focus = pick_focus(&cfg, &players);
        }
        e.faceit = Some(info);
        if matches!(e.stage, Stage::New | Stage::NeedDemo | Stage::NoDemo) {
            e.stage = if !finished || !has_demo {
                Stage::NoDemo
            } else {
                Stage::NeedDemo
            };
            if e.stage == Stage::NeedDemo {
                want_download = cfg.downloads_usable();
                let fresh = e.demo_expires_in_days().is_some_and(|d| d >= 28);
                open_room = !want_download && cfg.auto_open_room && fresh && e.demo_path.is_none();
            }
        }
    });
    if want_download {
        let _ = net.send(Job::Download(key.to_string()));
    } else if open_room {
        open_url(&cfg.room_url(key));
    }
    Ok(())
}

fn download(s: &Shared, key: &str, cpu: &Sender<Job>) {
    let cfg = s.cfg();
    let url = s.lib.read().unwrap().get(key).and_then(|e| e.faceit.as_ref()).and_then(|f| f.demo_urls.first().cloned());
    let Some(url) = url else {
        s.log(Level::Warn, format!("{}: у матча нет demo_url", short(key)));
        return;
    };
    if !cfg.downloads_usable() {
        return;
    }
    s.edit(key, |e| e.stage = Stage::Downloading);
    let signed = match faceit::signed_demo_url(&cfg.downloads_token, &url) {
        Ok(u) => u,
        Err(DownloadError::Rejected(msg)) => {
            s.log(Level::Warn, format!("Downloads API отказал ({msg}) — переключаюсь на скачивание через браузер"));
            let mut c = s.cfg.write().unwrap();
            c.downloads_token_rejected = Some(c.downloads_token.clone());
            let _ = c.save(&s.paths);
            drop(c);
            s.edit(key, |e| e.stage = Stage::NeedDemo);
            return;
        }
        Err(e) => {
            s.log(Level::Warn, format!("{}: {e}", short(key)));
            s.edit(key, |e| e.stage = Stage::NeedDemo);
            return;
        }
    };
    let res = faceit::download(&signed, &s.paths.downloads(), key, &|done, total| {
        let frac = total.map(|t| done as f32 / t.max(1) as f32).unwrap_or(0.0);
        s.set_progress(key, frac, &format!("{} МБ", done / 1_048_576));
    });
    match res {
        Ok(path) => {
            s.edit(key, |e| {
                e.demo_path = Some(path);
                e.stage = Stage::Ready;
                e.progress = None;
            });
            let _ = cpu.send(Job::Process(key.to_string()));
        }
        Err(e) => {
            s.log(Level::Error, format!("{}: загрузка не удалась: {e}", short(key)));
            s.edit(key, |en| {
                en.stage = Stage::NeedDemo;
                en.progress = None;
            });
        }
    }
}

/// Look in the watched folders for demos of matches that are waiting for one.
fn scan(s: &Shared, w: &mut Watcher, cpu: &Sender<Job>) {
    let dirs = s.cfg.read().unwrap().watch_dirs.clone();
    let waiting: Vec<(String, Stage)> = s
        .lib
        .read()
        .unwrap()
        .entries
        .iter()
        .filter(|e| e.is_faceit() && matches!(e.stage, Stage::New | Stage::NeedDemo | Stage::NoDemo | Stage::Downloading) && e.demo_path.is_none())
        .map(|e| (e.key.clone(), e.stage))
        .collect();
    for (key, stage) in waiting {
        match w.check(&key, &dirs) {
            Some(Found::Ready { path, size }) => {
                s.log(Level::Ok, format!("найдена демка {} ({} МБ)", path.file_name().and_then(|n| n.to_str()).unwrap_or(""), size / 1_048_576));
                s.edit(&key, |e| {
                    e.demo_path = Some(path.clone());
                    e.stage = Stage::Ready;
                    e.progress = None;
                });
                let _ = cpu.send(Job::Process(key));
            }
            Some(Found::Partial { size, .. }) => {
                if stage != Stage::Downloading || s.lib.read().unwrap().get(&key).and_then(|e| e.progress.clone()).map(|p| p.1) != Some(format!("{} МБ", size / 1_048_576)) {
                    s.edit(&key, |e| {
                        e.stage = Stage::Downloading;
                        e.progress = Some((0.0, format!("{} МБ", size / 1_048_576)));
                    });
                }
            }
            None => {
                if stage == Stage::Downloading {
                    s.edit(&key, |e| {
                        e.stage = Stage::NeedDemo;
                        e.progress = None;
                    });
                }
            }
        }
    }
}

// ------------------------------------------------------------------ cpu worker

fn cpu_worker(s: Shared, rx: Receiver<Job>, net: Sender<Job>) {
    while let Ok(job) = rx.recv() {
        match job {
            Job::Process(key) => {
                if let Err(e) = process(&s, &key) {
                    s.log(Level::Error, format!("{}: {e:#}", short(&key)));
                    s.edit(&key, |en| {
                        en.stage = Stage::Failed;
                        en.error = Some(format!("{e:#}"));
                        en.progress = None;
                    });
                }
            }
            Job::Import(path) => match import(&s, &path) {
                Ok(key) => {
                    if key.starts_with("1-") {
                        let _ = net.send(Job::FetchInfo(key.clone()));
                    }
                    if let Err(e) = process(&s, &key) {
                        s.log(Level::Error, format!("{}: {e:#}", short(&key)));
                        s.edit(&key, |en| {
                            en.stage = Stage::Failed;
                            en.error = Some(format!("{e:#}"));
                            en.progress = None;
                        });
                    }
                }
                Err(e) => s.log(Level::Error, format!("{}: {e}", path.display())),
            },
            Job::Reanalyze(key) => {
                let dir = s.paths.match_dir(&key);
                match store::load_match(&dir) {
                    Ok(m) => {
                        let a = analysis::analyze(&m);
                        let _ = store::save_analysis(&dir, &a);
                        let sum = summary(&m, &a);
                        s.edit(&key, |e| e.summary = Some(sum));
                        s.log(Level::Ok, format!("{}: анализ пересчитан", short(&key)));
                    }
                    Err(e) => s.log(Level::Error, format!("{}: {e}", short(&key))),
                }
            }
            _ => {}
        }
    }
}

fn import(s: &Shared, path: &Path) -> Result<String> {
    let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| anyhow!("плохое имя файла"))?;
    if !demo::source::is_demo_name(name) {
        return Err(anyhow!("это не демка (.dem / .dem.zst / .dem.gz)"));
    }
    let key = crate::watcher::match_id_in(name)
        .into_iter()
        .next()
        .unwrap_or_else(|| format!("local-{}", sanitize(name.split('.').next().unwrap_or(name))));
    let mut lib = s.lib.write().unwrap();
    let e = lib.upsert(&key);
    e.demo_path = Some(path.to_path_buf());
    e.stage = Stage::Ready;
    e.error = None;
    if !e.is_faceit() {
        e.added_at = std::fs::metadata(path).and_then(|m| m.modified()).ok().map(|t| chrono::DateTime::<chrono::Utc>::from(t).timestamp()).unwrap_or(e.added_at);
    }
    lib.sort();
    let _ = lib.save(&s.paths);
    drop(lib);
    s.wake();
    Ok(key)
}

fn process(s: &Shared, key: &str) -> Result<()> {
    let cfg = s.cfg();
    let path = s.lib.read().unwrap().get(key).and_then(|e| e.demo_path.clone()).ok_or_else(|| anyhow!("нет файла демки"))?;
    if !path.exists() {
        s.edit(key, |e| {
            e.demo_path = None;
            e.stage = Stage::NeedDemo;
        });
        return Err(anyhow!("файл пропал: {}", path.display()));
    }
    s.edit(key, |e| {
        e.stage = Stage::Processing;
        e.error = None;
    });
    s.log(Level::Info, format!("разбор {}", path.file_name().and_then(|n| n.to_str()).unwrap_or("")));
    let t0 = Instant::now();
    let bytes = demo::source::open(&path, &s.paths.tmp(), &|f| s.set_progress(key, f * 0.05, "распаковка"))?;
    let opts = demo::parse::ParseOptions { inputs: cfg.parse_inputs, ..Default::default() };
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let progress = |f: f32, label: &str| s.set_progress(key, 0.05 + f * 0.85, label);
    let m = demo::parse::parse(bytes.bytes(), name, &opts, &progress)?;
    drop(bytes);
    s.set_progress(key, 0.92, "анализ");
    let a = analysis::analyze(&m);
    s.set_progress(key, 0.97, "сохранение");
    let dir = s.paths.match_dir(key);
    store::save_match(&dir, &m)?;
    store::save_analysis(&dir, &a)?;
    let sum = summary(&m, &a);
    let players: Vec<String> = m.players.iter().map(|p| p.name.clone()).collect();
    s.edit(key, |e| {
        e.summary = Some(sum);
        e.stage = Stage::Done;
        e.processed_at = Some(chrono::Utc::now().timestamp());
        e.progress = None;
        if e.focus.is_none() {
            e.focus = pick_focus(&cfg, &players);
        }
    });
    for w in &m.meta.warnings {
        s.log(Level::Warn, format!("{}: {w}", short(key)));
    }
    s.log(Level::Ok, format!("готово: {} {}:{} за {:.0} с", m.meta.map, m.score()[0], m.score()[1], t0.elapsed().as_secs_f32()));
    if cfg.delete_demo_after {
        let _ = std::fs::remove_file(&path);
        s.edit(key, |e| e.demo_path = None);
    }
    Ok(())
}

pub fn summary(m: &MatchData, a: &Analysis) -> Summary {
    Summary {
        version: a.version,
        map: m.meta.map.clone(),
        rounds: m.rounds.len() as u16,
        score: m.score(),
        has_inputs: m.timeline.has_inputs,
        parse_secs: m.meta.parse_secs,
        lines: a
            .players
            .iter()
            .map(|r| SummaryLine {
                name: r.name.clone(),
                team_a: m.players[r.pid as usize].team == Some(Team::A),
                kills: r.basic.kills as u32,
                deaths: r.basic.deaths as u32,
                assists: r.basic.assists as u32,
                adr: r.basic.adr,
                hs_pct: r.basic.hs_pct,
                kast: r.basic.kast,
                rating: r.basic.rating,
            })
            .collect(),
    }
}

/// Cross-check our numbers with FACEIT's official ones: list of mismatches (empty = all equal).
pub fn verify(info: &MatchInfo, sum: &Summary) -> Vec<String> {
    let mut out = vec![];
    for st in &info.stats {
        match sum.line(&st.nickname) {
            None => out.push(format!("{}: нет в демке", st.nickname)),
            Some(l) => {
                if l.kills != st.kills || l.deaths != st.deaths || l.assists != st.assists {
                    out.push(format!(
                        "{}: K/D/A {}/{}/{} у нас против {}/{}/{} у FACEIT",
                        st.nickname, l.kills, l.deaths, l.assists, st.kills, st.deaths, st.assists
                    ));
                }
            }
        }
    }
    out
}
