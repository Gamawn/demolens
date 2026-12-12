---
name: add-metric
description: Add or change a metric, statistic or automatic finding in demolens and carry it through all layers - analysis, findings, screens, trends, text report, LLM export. Use when asked to count, measure or show something new about a player («добавь метрику», «посчитай», «показывай ещё», «новый вывод»).
---

# Add a metric

Run `.\tools\dev.ps1 baseline` before the first edit (see the skill `verify-change`).

## 1. Define it in one sentence

Write down the numerator, the denominator and what is excluded. Most past mistakes were here, not in the code:

- draws, team kills, reconnect deaths in freeze time, events after the round end;
- weapons the metric makes no sense for;
- what happens with 0 cases: `None`, not 0 % and not 100 %.

Go through "What CS2 demos get wrong" in `CLAUDE.md`.

Check whether an existing field already answers it. A value that can be derived from stored data needs no new demo pass.

## 2. Layers

| Layer | Where | Note |
|---|---|---|
| Computation | the module in `crates/core/src/analysis/` for its area, for all ten players | A struct field there, on top of `Ctx`. Put the threshold in a named constant. |
| Version | `analysis::VERSION` | Bump it. |
| Finding | `analysis/insights.rs`, `compute` | Only when there is something to do about it. Needs a minimum number of cases, a comparison with the others in the match, and moments to jump to. |
| Screen | `crates/app/src/views/` (`stats.rs` for movement, aim, grenades; `overview.rs`) | With a hint on what is counted. |
| Trends | `METRICS` and `value` in `crates/app/src/trends.rs` | The array length is part of its type; the index in `value` must match. Return `None` below a sensible number of cases. |
| Text report | `crates/core/src/report.rs` | Optional. |
| LLM export | an entry in `DEFS` and a value in `Pool::of` (`export/metrics.rs`) | Raw counts (`ratio`), sum with per-case values (`mean`) or samples (`samples`), never a ready average. The `what` text must be clear without the code. |

Not every metric belongs in every layer. Say which ones you left out.

Do not add fields to `MatchData` for it: that makes every stored match unreadable until its demo is fetched again.

## 3. Check

1. A unit test for the rule, including the zero and the excluded cases.
2. `.\tools\dev.ps1 compare`: the new field appears as "(no field)" on the old side, and nothing else moves.
3. Read the values of all players over all matches from `.demolens-dev\home\matches\*\analysis.json`. 0 % or 100 % for everybody, or the user being the best or worst every time, means a wrong definition.
4. Pick two cases and follow them by hand to the events (the replay moment, or the events in the export).
5. Then finish with the skill `verify-change`.
