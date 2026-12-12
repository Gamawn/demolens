---
name: check-claim
description: Check a statement about the user's play that a chat model made from a demolens export, and fix whatever misled it. Use when the user pastes lines with numbers or advice about their matches («из 123 пиков ни один…», «файл не показывает…», «нейросеть говорит, что…») or doubts a number in the app.
---

# Check a pasted claim

The user exports matches («Для нейросети»), gives the file to a chat model and pastes parts of its answer here. The text is that model's conclusion, not a fact and not a specification.

1. **Where is it from?** Grep the code for a distinctive phrase. Found: it is a finding of the app, check its rule. Not found: it is the chat model's.
2. **Get the data.** `.\tools\dev.ps1 home`, then `.\tools\dev.ps1 export`. The files in `.demolens-dev\home\exports` cover all analysed matches; the claim may come from fewer, so compare the number of matches and dates first.
3. **Recompute** with a small script in the scratchpad (`python -I -X utf8`), over all match files. Do not load whole files into the context.
4. **Check the source too.** If the export itself may be wrong or ambiguous, compare with `.demolens-dev\home\matches\*\analysis.json` and the code that fills the field.
5. **Decide which case it is:**
   - *The model misread good data*: make the export harder to misread, with a ready-made link or count instead of raw values to match up, or a line in `how_to_read`.
   - *The data is missing*: add it to `crates/core/src/export`.
   - *Our number is wrong*: fix the analysis, with a test (skill `verify-change`), and tell the user what was wrong before.
   - *The claim is right*: say so with the numbers, change nothing.
6. **Answer in Russian** with the recomputed number, the number of cases, and whether the difference is more than chance.

## Export fields that mislead

Match files are `demolens_de_*.json`, the summary is `demolens_series_*.json`. The player is called `me`. Events are in `rounds[].events[]`, told apart by `type` (`kill`, `duel`, `my_grenade`, `mate_grenade`, `bomb_planted`, `positions`, ...).

- Flags (`headshot`, `trade`, `after_round_end`, ...) exist only when true: use `.get`.
- `t` counts from the end of the buy time. For a grenade it is the throw; `went_off` is the moment it works. Flash and peek are already linked in `duel.team_flash`.
- Win rates leave out `result: "draw"`.
- `bomb_planted` with `after_round_end` is not a plant of the round.
- `bought` includes weapons and grenades bought for teammates.
- `positions` shows everyone alive; the player saw only some of them.
- With few cases nearly any difference is noise: `verdict` in the tables already accounts for it (`export/noise.rs`), a share computed by hand does not.
