# demolens

[Русская версия](README.ru.md)

**demolens** is a Windows desktop application (Rust, egui) that tracks a player's FACEIT Counter-Strike 2 matches, picks up their demo files, parses them at 64 Hz, and highlights what the player does well and where they lose rounds and duels.

The user interface, log messages, and CLI output are in Russian only.

## Disclaimer

This project is not affiliated with, endorsed by, or sponsored by Valve Corporation or FACEIT. Counter-Strike and FACEIT are trademarks of their respective owners.

## Features

- **Main pages:** **Матчи** (match library and pipeline status), **Тренды** (metrics across matches with a moving average and "before and after" comparisons), and **Настройки** (FACEIT, watched folders, parsing, and mouse settings).
- **Match analysis tabs:** **Обзор** (overview and automatic findings), **Карта** (heatmaps and positions), **Повтор** (2D replay), **Дуэли** (duel breakdown), **Мувмент** (counter-strafing and first-shot accuracy), **Аим** (crosshair placement, reaction time, spray, and hitgroups), and **Гранаты** (smokes, flashes, HE, and molotovs).
- **«Для нейросети» (LLM export):** exports a single match or a pooled series of matches as a self-contained JSON file (or copies it to the clipboard) with built-in coaching instructions and reading rules ready to paste into a chat model.
- **Drag-and-drop:** drop `.dem`, `.dem.zst`, or `.dem.gz` files directly onto the window to import and analyse them.
- **CLI (`demolens-cli`):**
  - `demolens-cli analyze <demo.dem> --nick <nick>` — parse a demo and print a text report (`--json <file>`, `--store`, `--no-inputs`).
  - `demolens-cli dump <demo.dem> --nick <nick>` — debug output (deaths, duels, sensitivity estimate, hits).
  - `demolens-cli export [source] --nick <nick>` — export a demo file, a match id from the library, or a pooled summary of analysed matches (`--map`, `--last`, `--since`, `--out`).
  - `demolens-cli matches --nick <nick>` — list recent FACEIT matches (`--limit`).

## Requirements and Build

- Windows 10 or Windows 11.
- Rust with the MSVC toolchain and Visual Studio C++ Build Tools (built and tested with Rust `1.100.1`).
- No prebuilt binaries are provided, and `protoc` is not required: the vendored parser uses pre-generated protobuf code.

Build release executables:

```powershell
cargo build --release
```

This produces `target\release\demolens.exe` (GUI) and `target\release\demolens-cli.exe` (CLI).

## FACEIT Setup

1. Create a **Server side** Data API key at `developers.faceit.com` (`developers.faceit.com → API keys → Server side`).
2. Open **Настройки** in demolens, enter your FACEIT nickname and API key, click **«Проверить»**, and then **«Сохранить»**.
3. The **Downloads API** token is optional. Without it, click **«Комната»** on a match row to open the match room in your browser and download the demo manually; demolens watches `%USERPROFILE%\Downloads` (configurable in settings) and picks up files whose name contains the match id.
4. FACEIT keeps demo files available for roughly 30 days.
5. Supported demo formats: `.dem`, `.dem.zst`, and `.dem.gz`.

## Data and Privacy

- All local data is stored in `%APPDATA%\demolens` by default, or in the directory specified by the `DEMOLENS_HOME` environment variable or `--data-dir`:
  - `config.json` — settings (including your FACEIT API key and optional Downloads API token in plain text: **never share this file**).
  - `library.json` — match list, stages, and summaries.
  - `matches\` — parsed match data and cached analyses.
  - `maps\` — downloaded radar images and map metadata.
  - `exports\` — saved JSON exports for chat models.
  - `demos\` — demos downloaded via the Downloads API.
  - `tmp\` — temporary files created while unpacking compressed demos.
- On the first start without a `config.json`, demolens imports settings from `%APPDATA%\cs2demo\config.json` (an older companion tool) if present, and reads `FACEIT_API_KEY` from the environment if the key is still empty.
- **Network requests:**
  - `open.faceit.com` (FACEIT Data API v4 and Downloads API v2).
  - The signed demo download URL returned by FACEIT (when using the Downloads API).
  - GitHub releases of `pnxenopoulos/awpy-data` to fetch map radar images and metadata (~3 MB, downloaded once).
- **LLM exports:** exports never include API keys, tokens, SteamIDs, or local file paths. They do include the focused player's nickname; single-match exports also include the in-game nicknames of the other players in that match, while multi-match series exports include only the focused player's nickname.

## Limitations

- Windows only.
- Russian UI only.
- Designed around FACEIT CS2 matches (local demo files can still be imported via drag-and-drop or the CLI).
- Counter-Strike 2 updates can break demo parsing until the vendored parser is updated (see [`vendor/demoparser/VENDORED.md`](vendor/demoparser/VENDORED.md)).
- The mouse-sensitivity estimate shown on the **Аим** tab is labelled experimental.

## Development

Run the self-contained check suite (encoding scan, clippy with warnings as errors, and all tests) on a fresh checkout:

```powershell
powershell -ExecutionPolicy Bypass -File .\tools\dev.ps1 check
```

Or invoke Cargo directly:

```powershell
cargo clippy -p demolens_core -p demolens -p demolens-cli --all-targets --no-deps
cargo test
```

The other `tools\dev.ps1` commands (`home`, `baseline`, `compare`, `faceit`, `export`, `shots`) work against a copy of your own analysed library in `%APPDATA%\demolens`; `compare`, `faceit` and `export` also require Python.

`CLAUDE.md` and `.claude/` contain instructions, skills, and agent prompts used during AI-assisted development.

## Third-Party Components

- **`vendor/demoparser`:** modified copy of [LaihoE/demoparser](https://github.com/LaihoE/demoparser) under the MIT License; see [`vendor/demoparser/VENDORED.md`](vendor/demoparser/VENDORED.md) and [`vendor/demoparser/LICENSE`](vendor/demoparser/LICENSE).
- **Map radar images:** property of Valve Corporation, downloaded at run time from [awpy-data](https://github.com/pnxenopoulos/awpy-data) releases and not distributed in this repository.
- **Embedded fonts:** egui's default fonts (`epaint_default_fonts`) are embedded in the binary under the SIL Open Font License 1.1 and the Ubuntu Font Licence.
- **Other Rust dependencies:** run `cargo tree` to inspect the full dependency tree.

## License

MIT License — see [`LICENSE`](LICENSE).
