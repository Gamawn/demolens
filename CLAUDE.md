# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

demolens: a Windows desktop app (Rust, egui) that finds a player's FACEIT CS2 matches, picks up their demos, parses them at 64 Hz and shows what the player does well and badly. UI strings, log lines and user-facing errors are in Russian; code and comments are in English.

## Commands

```powershell
cargo build --release                         # target\release\demolens.exe (GUI) and demolens-cli.exe
cargo test                                    # all tests; unit tests inside crates/core, plus a headless egui menu test in crates/app/src/trends.rs
cargo test -p demolens_core track_roundtrip   # one test by name
cargo clippy -p demolens_core -p demolens -p demolens-cli --all-targets --no-deps   # expected clean; skips the vendored parser
```

Dev builds already optimise the parser and dependencies (see profiles in `Cargo.toml`), so a debug build can parse real demos.

Checking on a real demo (no demos are in the repo):

```powershell
cargo run -p demolens-cli -- analyze <demo.dem> --nick <nick>           # report; --json <file> dumps the analysis, --store checks the save/load round trip
cargo run -p demolens-cli -- dump <demo.dem> --nick <nick>              # debug output: deaths, duels, sensitivity, hits
cargo run -p demolens-cli -- export <demo.dem or match id> --nick <nick>  # without a source: summary of all analysed matches; --since <date> compares them with the earlier ones
cargo run -p demolens -- --shots <dir>                                  # GUI self-check: saves a PNG of every screen, then exits; needs an analysed match
```

With a FACEIT API key configured, `analyze` also compares K/D/A and ADR with FACEIT's official numbers.

### `tools/dev.ps1`: checks on the user's real matches

Use it instead of building a sandbox by hand. It works on a copy of the real library in `.demolens-dev\home` (no API key, empty watched folder) and on debug builds, so it neither touches the user's data nor needs their running app closed.

```powershell
.\tools\dev.ps1 check      # encoding scan, clippy with warnings as errors, all tests (~30 s)
.\tools\dev.ps1 baseline   # BEFORE touching the analysis: refresh the copy and remember the current results
.\tools\dev.ps1 compare    # AFTER: recompute and list every number that moved; fails if VERSION was not bumped
.\tools\dev.ps1 faceit     # recompute and compare K/D/A and ADR with the FACEIT numbers kept in library.json; needs no key
.\tools\dev.ps1 export     # export all matches and the series, cross-check the files; they stay in .demolens-dev\home\exports
.\tools\dev.ps1 shots      # PNG of every screen in .demolens-dev\shots
.\tools\dev.ps1 home       # only refresh the copy of the library
```

Stored analysis results are not under version control, so `baseline` is the only way to see what an analysis change did: run it first. Give the first call a long timeout (a cold build takes minutes).

Skills with the full procedures: `verify-change` (before calling a change done), `add-metric` (a new number through all layers), `check-claim` (a pasted conclusion of a chat model). Agents: `ui-reviewer` looks at the screenshots, `export-auditor` reads export files; both keep bulky material out of the main context.

### Data directory

Everything lives in `%APPDATA%\demolens`, which is the user's real library. For any run of the app or CLI, set `DEMOLENS_HOME` (or pass `--data-dir`) to a scratch folder. An empty folder is not isolated: with no `config.json` there, `Config::load` imports the nick and API key from the old `%APPDATA%\cs2demo\config.json` (or `FACEIT_API_KEY`), and the GUI then calls FACEIT and watches the real Downloads folder. Put a `config.json` with an empty `api_key` and `watch_dirs` there first.

## Architecture

- `crates/core` (`demolens_core`): everything without a GUI. `crates/app` (`demolens`) and `crates/cli` (`demolens-cli`) are thin front ends over it.
- `vendor/demoparser`: LaihoE/demoparser with `build.rs` removed, so neither git nor protoc is needed. Read `VENDORED.md` there before changing or updating it.

Data flow: demo file → `demo::source` (unpacks .zst/.gz, memory-maps) → `demo::parse` → `MatchData` → `analysis::analyze` → `Analysis` → `store` → GUI views, `report` (plain text), `export` (JSON for an LLM).

**Parsing** (`demo/parse.rs`) is the only code that touches the vendored parser. It runs up to four passes over the demo (events, per-tick props, grenades, optional inputs). Buttons and mouse data may be missing (`timeline.has_inputs`, empty `Track::buttons`), so code that uses them must handle that.

**Model** (`demo/model.rs`):
- `Pid` is an index into `MatchData::players`, and also into `Round::sides`, `Timeline::tracks` and so on.
- A *frame* is an index into `Timeline::ticks`, which covers only round windows. Convert with `frame_at` / `frame_near` / `frame_range`; never treat a tick as a frame.
- `Team` A/B is fixed for the match; `Side` T/CT changes at half-time. Use `side_of(pid, round)`.
- Use `Hurt::dmg` (capped by remaining health) for statistics, not `dmg_health`.
- Use `kills_of(round)` for round logic: `events.kills` also has freeze-time reconnect deaths, which count only towards K/D. Use `purchases_of` instead of raw `purchases`, which contain duplicates.
- `Events::settle` moves events after the round end back to their round. It runs after parsing and on every load, so it must stay idempotent.

**Analysis** (`analysis/`): each module computes one area for all ten players, on top of the shared `Ctx` lookups. `duels` and `movement::shots` come first and feed the rest; `insights` runs last because it compares players with each other.

**Pipeline** (`pipeline.rs`): two threads fed by `Job`s. "net" does the FACEIT API, downloads and folder scanning; "cpu" parses and analyses one demo at a time. The state is in `Shared` (`Arc<RwLock<Library>>`, config, log). `Entry::stage` is the state machine of a match, and stages interrupted by closing the app are reset in `Library::load`. Change entries through `Shared::edit`, which saves `library.json` and wakes the GUI.

**GUI** (`crates/app`): `App` in `app.rs` owns the pages; matches load on a background thread into `Loaded`. `views::MatchView` holds per-tab state and the focused player, and a tab returns `Nav` to jump to a replay moment or a duel. A new tab goes into `Tab::ALL`, the dispatch in `MatchView::ui`, and `Step::name` in `app.rs` (for `--shots`). egui/eframe are pinned to 0.31, so current docs mislead: `ui.selectable_label` (no `Button::selectable`), `egui_plot::Line::new(points)` with one argument, `Frame::new()`, `ComboBox::from_id_salt`. Test menus and clicks headless with `egui::Context::run` (example in `trends.rs`), not by clicking in a real window: a covered window stops repainting.

**FACEIT**: official Data API and Downloads API only. Without a Downloads token the user downloads the demo in the browser and `watcher` finds it by the match id in the file name.

## What CS2 demos get wrong

Most of these have already produced a wrong number once. Check new code against the list:

- **Weapon names depend on the source.** `player_hurt` names the base weapon (M4A1-S → `m4a1`, USP-S → `hkp2000`), `weapon_fire` the exact one, props the display name. Match by `weapons::hit_key`, show with `weapons::display`.
- **Scope drops on the shot tick** of a bolt-action rifle: look up to 3 frames back, or every AWP shot becomes a no-scope.
- **Radar "spotted" is symmetric**, so it does not tell who saw whom first; `duels::noticed` adds the view angle.
- **First-bullet accuracy and stops** only make sense for `weapons::needs_stop` weapons. Running with a Glock is not a mistake.
- **Rounds before the real match start** (warm-up, restarts) are dropped in `parse.rs`, and the last round owns nothing after its end: FACEIT does not count it.
- **Draws are not losses.** Win rates use decided duels only. The same goes for a bomb planted after the round was decided: it is not a plant of that round.
- **A flash works when it pops**, not when it is thrown. Link it to a peek through `Duel::team_flash`.
- **Some events are missing**, such as bomb pickups right after the buy time; `demo/bomb.rs` restores them.

When our numbers differ from FACEIT's, suspect ours first. On 2026-12-12 K/D/A matched for all 150 players of 15 matches and ADR was within 1.4; a larger gap is new.

## Rules that are easy to miss

- Bump `analysis::VERSION` on any change to analysis results. Stored analyses of the same version are reused, so without a bump the change never shows up for already analysed matches. A bump recomputes them at the next start, without the demo.
- `match.bin.zst` is postcard, which is not self-describing: any change to the fields of `MatchData` or the types inside it, or to `PackedTrack`, breaks stored matches, and `#[serde(default)]` does not help. Bump `FORMAT` in `store.rs` and expect every match to need its demo again (FACEIT keeps demos for about 30 days). Prefer computing new things in the analysis. New `Track` fields also have to be added to `PackedTrack`, `pack` and `unpack`.
- An LLM export metric needs both an entry in `DEFS` and a value in `Pool::of` (`export/metrics.rs`); a test checks that they match. Store raw counts or samples there, not averages, so that matches pool exactly. Exports must not contain API keys, tokens, SteamIDs or local paths.
- Source files are UTF-8 without BOM and full of Cyrillic. Windows PowerShell 5.1 `Get-Content`/`Set-Content` corrupts them, so edit them with the Edit/Write tools. `tools/*.ps1` must stay pure ASCII for the same reason.
- The repository is public. Never put real nicks, match ids, SteamIDs, local paths or screenshots of real matches into tracked files; `.demolens-dev` and `docs/screenshots` are ignored for that reason.

## Working on this machine

- The user runs `target\release\demolens.exe` for real. A running `demolens` process may be theirs: never stop one you did not start. While it is open, `cargo build --release` fails with "access denied" or LNK1104; that is the lock, not the code. Check on debug builds, and ask the user to close the app for the final release build, because they only see a change after it.
- The user writes in Russian; answer in Russian.
- Never print the API key or the token, not even from a config dump.
- FACEIT's internal web endpoint for demos sits behind a Cloudflare check and stays off-limits, also as a "temporary" workaround.
- If a command finds nothing or prints nothing, look at its stderr before trusting the silence: hidden errors have cost time here.
