---
name: verify-change
description: Verify a demolens change on the user's real matches before calling it done - tests, clippy, what moved in the analysis, exports, screenshots, release build. Use after any change to the Rust code, and when asked to run, start, check or screenshot the app («проверь», «запусти», «покажи, как выглядит», «собери»).
---

# Verify a demolens change

Everything runs through `tools/dev.ps1`, on a copy of the user's library. Never point a test run at `%APPDATA%\demolens`.

## Before the change

If it can alter analysis results (`crates/core/src/analysis`, `demo/model.rs`, `Events::settle`), run this on the untouched code first:

```powershell
.\tools\dev.ps1 baseline
```

Stored results are not in git, so the old results cannot be recovered later. If the code is already changed and there is no baseline, say so and compare with the user's stored results by eye; do not present `compare` against a fresh baseline as evidence.

## After the change

1. Always: `.\tools\dev.ps1 check`.
2. Then by what was touched:

| Touched | Run | Look at |
|---|---|---|
| `analysis/`, `demo/model.rs` | `compare`, then `faceit` if kills, damage or rounds are involved | Only the intended fields moved. Every other line in the list needs an explanation or is a bug. `VERSION` is bumped. |
| `demo/parse.rs`, `demo/source.rs` | `.\target\debug\demolens-cli.exe analyze <demo> --store --data-dir .demolens-dev\home` on 2-3 demos from Downloads, then `faceit` | Warnings, the `хранилище:` line with equal counts, no FACEIT mismatch. `--store` puts the newly parsed match into the copy. The other stored matches do not go through the parser again, so `compare` proves nothing for them. |
| `export/` | `export` | No contradictions, and then read one file as the model would: agent `export-auditor`. |
| `crates/app` | `shots` | Every changed screen: one or two PNGs with Read, all of them with the agent `ui-reviewer`. Menus and clicks need a headless test, `--shots` does not open them. |
| `store.rs`, types inside `MatchData` | `home`, then `export` | Old matches still load. If not, `FORMAT` must be bumped and the user warned that the demos are needed again. |

3. `docs/screenshots` is refreshed from `.demolens-dev\shots` only when the look of a screen changed. The folder is local only (ignored by git): the images show real nicks.
4. Last, the build the user runs: `cargo build --release`. On "access denied" or LNK1104 their app is open: ask them to close it, do not stop it.

## Report

In Russian: what changed for the user, what was checked on how many matches, which numbers moved and why, what was not checked. If a number shown earlier was wrong, say so plainly. If the app is open, tell them to restart it.
