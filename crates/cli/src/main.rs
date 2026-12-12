use anyhow::{Result, anyhow};
use clap::{Parser, Subcommand};
use demolens_core::config::{Config, Paths};
use demolens_core::{analysis, demo, export, faceit, pipeline, report, store};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "demolens-cli", about = "Разбор демок CS2 без GUI")]
struct Cli {
    /// Папка данных (по умолчанию DEMOLENS_HOME или %APPDATA%\demolens)
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Разобрать демку и напечатать отчёт
    Analyze {
        demo: PathBuf,
        /// Ник игрока для подробного отчёта (по умолчанию — ник из настроек)
        #[arg(short, long)]
        nick: Option<String>,
        /// Без прохода клавиш и мыши
        #[arg(long)]
        no_inputs: bool,
        /// Записать анализ в JSON
        #[arg(long)]
        json: Option<PathBuf>,
        /// Сохранить матч в библиотеку и проверить, что он читается обратно
        #[arg(long)]
        store: bool,
    },
    /// Отладка: смерти игрока и оценка чувствительности всех игроков
    Dump {
        demo: PathBuf,
        #[arg(short, long)]
        nick: String,
    },
    /// Выгрузить JSON для разбора нейросетью: один матч или сводку по нескольким
    Export {
        /// Файл демки или ID матча из библиотеки; без него — сводка по матчам библиотеки
        source: Option<String>,
        /// Ник игрока (по умолчанию — ник из настроек)
        #[arg(short, long)]
        nick: Option<String>,
        /// Сводка: только эта карта, например de_mirage
        #[arg(long)]
        map: Option<String>,
        /// Сводка: только столько последних матчей
        #[arg(long)]
        last: Option<usize>,
        /// Сводка «до и после»: матчи с этой даты рядом с более ранними, например 2026-12-31 или "2026-12-31 18:30"
        #[arg(long, conflicts_with = "source")]
        since: Option<String>,
        /// Куда записать (по умолчанию — папка exports в папке данных)
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Последние матчи игрока на FACEIT
    Matches {
        #[arg(short, long)]
        nick: Option<String>,
        #[arg(short, long, default_value_t = 10)]
        limit: u32,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let paths = Paths::resolve(cli.data_dir.as_deref());
    let cfg = Config::load(&paths);
    match cli.cmd {
        Cmd::Analyze { demo: path, nick, no_inputs, json, store: do_store } => {
            let t0 = std::time::Instant::now();
            let bytes = demo::source::open(&path, &paths.tmp(), &|_| {})?;
            let opts = demo::parse::ParseOptions { inputs: !no_inputs, ..Default::default() };
            let progress = |f: f32, s: &str| eprintln!("  {:>3.0}% {s}  ({:.1} с)", f * 100.0, t0.elapsed().as_secs_f32());
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
            let m = demo::parse::parse(bytes.bytes(), &name, &opts, &progress)?;
            drop(bytes);
            let ta = std::time::Instant::now();
            let a = analysis::analyze(&m);
            eprintln!("  анализ {:.2} с, дуэлей {}", ta.elapsed().as_secs_f32(), a.duels.len());
            print!("{}", report::scoreboard(&m, &a));
            let nick = nick.or_else(|| pipeline::pick_focus(&cfg, &m.players.iter().map(|p| p.name.clone()).collect::<Vec<_>>()));
            if let Some(n) = &nick {
                match m.pid_by_name(n) {
                    Some(p) => print!("{}", report::player(&m, &a, p)),
                    None => println!("игрока '{n}' нет в демке"),
                }
            }
            for w in &m.meta.warnings {
                println!("! {w}");
            }
            if let Some(j) = json {
                std::fs::write(&j, serde_json::to_string_pretty(&a)?)?;
                eprintln!("анализ записан в {}", j.display());
            }
            // cross-check with FACEIT
            if let (Some(id), false) = (&m.meta.match_id, cfg.api_key.is_empty()) {
                match faceit::Client::new(&cfg.api_key).match_info(id) {
                    Ok(info) => {
                        let sum = pipeline::summary(&m, &a);
                        let diff = pipeline::verify(&info, &sum);
                        if diff.is_empty() && !info.stats.is_empty() {
                            println!("FACEIT: K/D/A всех {} игроков совпадают", info.stats.len());
                        }
                        for d in diff {
                            println!("FACEIT расхождение: {d}");
                        }
                        for st in &info.stats {
                            if let (Some(l), Some(adr)) = (sum.line(&st.nickname), st.adr)
                                && (l.adr - adr).abs() > 1.5 {
                                    println!("FACEIT ADR {}: у нас {:.1}, у FACEIT {:.1}", st.nickname, l.adr, adr);
                                }
                        }
                    }
                    Err(e) => println!("FACEIT недоступен: {e}"),
                }
            }
            if do_store {
                let key = m.meta.match_id.clone().unwrap_or_else(|| "local-test".into());
                let dir = paths.match_dir(&key);
                let ts = std::time::Instant::now();
                store::save_match(&dir, &m)?;
                store::save_analysis(&dir, &a)?;
                let size = std::fs::metadata(dir.join("match.bin.zst"))?.len();
                let back = store::load_match(&dir)?;
                let a2 = analysis::analyze(&back);
                println!(
                    "хранилище: {} КБ, запись+чтение {:.1} с, кадров {} = {}, убийств {} = {}, дуэлей {} = {}",
                    size / 1024,
                    ts.elapsed().as_secs_f32(),
                    back.timeline.ticks.len(),
                    m.timeline.ticks.len(),
                    back.events.kills.len(),
                    m.events.kills.len(),
                    a2.duels.len(),
                    a.duels.len()
                );
            }
        }
        Cmd::Dump { demo: path, nick } => {
            let bytes = demo::source::open(&path, &paths.tmp(), &|_| {})?;
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
            let m = demo::parse::parse(bytes.bytes(), &name, &Default::default(), &|_, _| {})?;
            let a = analysis::analyze(&m);
            let p = m.pid_by_name(&nick).ok_or_else(|| anyhow!("нет игрока {nick}"))?;
            println!("смерти {}:", m.players[p as usize].name);
            for k in m.events.kills.iter().filter(|k| k.victim == p) {
                let r = m.round(k.round).unwrap();
                println!(
                    "  р{:>2} {:>6.1}с после конца раунда {:>5.1}с  от {:<14} {:<12} hs {}",
                    k.round,
                    r.secs(k.tick),
                    (k.tick - r.end) as f32 / 64.0,
                    k.attacker.map(|x| m.players[x as usize].name.as_str()).unwrap_or("—"),
                    k.weapon,
                    k.headshot
                );
            }
            println!("чувствительность (deg/count, sens, отсчётов, разброс):");
            for r in &a.players {
                match &r.aim.sens {
                    Some(s) => println!("  {:<16} {:.5} {:.2} {:>6} {:.0}%", r.name, s.deg_per_count, s.sensitivity, s.samples, s.spread * 100.0),
                    None => println!("  {:<16} —", r.name),
                }
            }
            let mut fired: std::collections::BTreeMap<&str, usize> = Default::default();
            for s in m.events.shots.iter().filter(|s| s.shooter == p) {
                *fired.entry(s.weapon.as_str()).or_default() += 1;
            }
            let mut hurt: std::collections::BTreeMap<&str, usize> = Default::default();
            for h in m.events.hurts.iter().filter(|h| h.attacker == Some(p)) {
                *hurt.entry(h.weapon.as_str()).or_default() += 1;
            }
            println!("weapon_fire: {fired:?}");
            println!("player_hurt: {hurt:?}");
            // totals and positions for a check against cs2_demo_full.py (its t = seconds since freeze end)
            println!("всего: смертей {}, попаданий {}, выстрелов {}", m.events.kills.len(), m.events.hurts.len(), m.events.shots.len());
            if let Some(r) = m.rounds.first() {
                for secs in [4.438f32, 10.0, 20.0] {
                    let tick = r.freeze_end + (secs * 64.0).round() as i32;
                    if let Some(f) = m.timeline.frame_at(tick) {
                        let pos: Vec<String> = m
                            .players
                            .iter()
                            .enumerate()
                            .map(|(i, pl)| {
                                let t = &m.timeline.tracks[i];
                                let v = t.pos(f);
                                format!("{} ({:.0}, {:.0}, {:.0}, yaw {:.1})", pl.name, v.x, v.y, v.z, t.yaw[f])
                            })
                            .collect();
                        println!("кадр р1 +{secs} с (тик {}): {}", m.timeline.ticks[f], pos.join("; "));
                    }
                }
            }
            println!("движение по игрокам (точных 1-х %, остановка мс, задержка мс, клавиша %):");
            for r in &a.players {
                let mv = &r.movement;
                println!("  {:<16} {:>5.1} {:?} {:?} {:?} first={}", r.name, mv.accurate_first_pct, mv.decel_ms_median, mv.delay_ms_median, mv.counter_key_pct, mv.first_shots);
            }
            println!("кто увидел первым (да / нет / ничья) и попадания по оружию:");
            for (i, r) in a.players.iter().enumerate() {
                let ds: Vec<_> = a.duels.iter().filter(|d| d.player as usize == i).collect();
                let cnt = |v: Option<bool>| ds.iter().filter(|d| d.saw_first == v).count();
                let w: Vec<String> = r.basic.weapons.iter().map(|w| format!("{} {}/{}", w.weapon, w.hits, w.shots)).collect();
                println!("  {:<16} {}/{}/{}  {}", r.name, cnt(Some(true)), cnt(Some(false)), cnt(None), w.join(", "));
            }
            for d in a.duels.iter().filter(|d| d.player == p) {
                println!(
                    "  duel r{} t{} vs {} spot={} saw_first={:?} {:?} react={:?}",
                    d.round, d.contact_tick, m.players[d.enemy as usize].name, d.contact_from_spotting, d.saw_first, d.outcome, d.reaction_ms
                );
            }
            let t = &m.timeline.tracks[p as usize];
            let mut shown = 0;
            println!("пример: тик, Δyaw, mouse_dx (-2..+2)");
            for f in 1000..t.len() {
                if t.mouse_dx[f].abs() > 8 && t.alive(f) && shown < 12 {
                    let d = demolens_core::analysis::geom::angle_diff(t.yaw[f], t.yaw[f - 1]);
                    println!("  {} {:+.3} {:?}", m.timeline.ticks[f], d, &t.mouse_dx[f - 2..=f + 2]);
                    shown += 1;
                }
            }
        }
        Cmd::Export { source, nick, map, last, since, out } => {
            let lib = store::Library::load(&paths);
            let (name, text) = match source {
                Some(src) => {
                    let file = PathBuf::from(&src);
                    let (m, a, time) = if file.is_file() {
                        let bytes = demo::source::open(&file, &paths.tmp(), &|_| {})?;
                        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
                        let m = demo::parse::parse(bytes.bytes(), &name, &Default::default(), &|f, s| eprintln!("  {:>3.0}% {s}", f * 100.0))?;
                        let a = analysis::analyze(&m);
                        let time = m.meta.match_id.as_deref().and_then(|id| lib.get(id)).and_then(|e| e.played_at());
                        (m, a, time)
                    } else {
                        let e = lib.get(&src).ok_or_else(|| anyhow!("'{src}' — не файл и не матч из библиотеки"))?;
                        let (m, a) = pipeline::load(&paths, &src)?;
                        (m, a, e.played_at())
                    };
                    let names: Vec<String> = m.players.iter().map(|p| p.name.clone()).collect();
                    let focus = nick
                        .or_else(|| m.meta.match_id.as_deref().and_then(|id| lib.get(id)).and_then(|e| e.focus.clone()))
                        .or_else(|| pipeline::pick_focus(&cfg, &names))
                        .ok_or_else(|| anyhow!("укажи --nick, в демке играли: {}", names.join(", ")))?;
                    let p = m.pid_by_name(&focus).ok_or_else(|| anyhow!("игрока '{focus}' нет в демке, есть: {}", names.join(", ")))?;
                    (export::match_file_name(&m, &m.players[p as usize].name, time), export::match_text(&m, &a, p, time)?)
                }
                None => {
                    let since = since.as_deref().map(export::parse_since).transpose()?;
                    let picked = export::pick(&lib, &cfg, nick.as_deref(), map.as_deref(), last).ok_or_else(|| anyhow!("в библиотеке нет подходящих разобранных матчей"))?;
                    let total = picked.matches.len();
                    let (text, n, failed) = export::series_from_library(&paths, &picked, since, &|i| eprintln!("  матч {} из {total}", i + 1))?;
                    for f in failed {
                        eprintln!("не вошёл {f}");
                    }
                    (export::series_file_name(&picked.nick, map.as_deref(), n, since), text)
                }
            };
            let path = match out {
                Some(o) => {
                    std::fs::write(&o, &text)?;
                    o
                }
                None => export::save(&paths, &name, &text)?,
            };
            println!("{} — {} КБ, примерно {} тыс. токенов", path.display(), text.len() / 1024, export::tokens(&text).div_ceil(1000));
        }
        Cmd::Matches { nick, limit } => {
            let nick = nick.unwrap_or(cfg.nick.clone());
            if nick.is_empty() {
                return Err(anyhow!("укажи --nick или задай ник в настройках"));
            }
            let c = faceit::Client::new(&cfg.api_key);
            let (id, canon) = c.player_id(&nick)?;
            println!("{canon} ({id})");
            for m in c.history(&id, limit)? {
                let t = m.started_at.and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|d| d.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
                let sc = m.score_for(&canon).map(|(a, b, _)| format!("{a}:{b}")).unwrap_or_else(|| "?".into());
                println!("{t}  {}  {sc:>5}  {}", m.match_id, m.competition.unwrap_or_default());
            }
        }
    }
    Ok(())
}
