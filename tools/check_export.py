"""Cross-checks of the LLM exports: python -I check_export.py <exports dir>

The chronology of every match is recounted and compared with the tables of the same file, and the series with
the sum of the matches. Expects one file per match plus one series over all of them (tools/dev.ps1 export).
"""
import collections
import json
import pathlib
import re
import sys

exports = pathlib.Path(sys.argv[1])
problems = []
PRIVATE = re.compile(r"[A-Z]:\\\\|api[_-]?key|7656119\d{10}|steamid|Bearer", re.I)


def check(cond, what):
    if not cond:
        problems.append(what)


files = sorted(exports.glob("demolens_*.json"))
texts = {p.name: p.read_text(encoding="utf-8") for p in files}
for name, text in texts.items():
    hit = PRIVATE.search(text)
    check(not hit, f"{name}: private data? {hit and hit.group(0)}")
docs = {name: json.loads(text) for name, text in texts.items()}
matches = {n: d for n, d in docs.items() if "match" in d}
series = [d for d in docs.values() if "summary" in d]
if not matches or len(series) != 1:
    sys.exit(f"expected match files and one series in {exports}, found {len(matches)} and {len(series)}")

for name, d in matches.items():
    me = next(x for x in d["players"] if x["name"] == "me")
    R = d["rounds"]
    evs = [(r, e) for r in R for e in r["events"]]
    kills = [e for _, e in evs if e["type"] == "kill"]
    mk = sum(e.get("killer") == "me" and e["victim_team"] == "enemy" for e in kills)
    check(mk == me["kills"] == sum(r["me"]["kills"] for r in R), f"{name}: my kills {mk}, table {me['kills']}")
    adr = sum(r["me"]["damage"] for r in R) / len(R)
    check(abs(adr - me["adr"]) <= 0.5, f"{name}: adr from rounds {adr:.1f}, table {me['adr']}")
    for pl in d["players"]:
        n = pl["name"]
        k = sum(e.get("killer") == n and not e.get("team_kill") and e["victim"] != n for e in kills)
        dd = sum(e["victim"] == n for e in kills)
        # the table also counts deaths of a reconnect in freeze time, which no round has
        check(k == pl["kills"] and 0 <= pl["deaths"] - dd <= 1, f"{name}: {n} K/D in rounds {k}/{dd}, table {pl['kills']}/{pl['deaths']}")
        ok = sum(bool(e.get("first_kill_of_round")) and e.get("killer") == n for e in kills)
        check(ok == pl["opening_kills"], f"{name}: {n} openings {ok}, table {pl['opening_kills']}")
        tr = sum(bool(e.get("trade")) and e.get("killer") == n for e in kills)
        check(tr == pl["trade_kills"], f"{name}: {n} trades {tr}, table {pl['trade_kills']}")
    for r in R:
        ts = [e["t"] for e in r["events"]]
        check(ts == sorted(ts), f"{name} r{r['round']}: events out of order")
        for e in r["events"]:
            if e["type"] == "kill":
                a, b = map(int, e["alive_my_vs_enemy"].split("v"))
                check(0 <= a <= 5 and 0 <= b <= 5, f"{name} r{r['round']}: alive {a}v{b}")
    won = sum(r["won"] for r in R)
    s = d["match"]["score_my_enemy"]
    check(s == f"{won}:{len(R) - won}", f"{name}: score {s}, won rounds {won} of {len(R)}")
    sit = {x["situation"]: x for x in d["situations"]}
    check(sit["за T"]["won"] + sit["за CT"]["won"] == sit["все раунды"]["won"] == won, f"{name}: situations do not add up")
    duels = collections.Counter(e["result"] for _, e in evs if e["type"] == "duel")
    print(f"{name}: {s}, events {len(evs)}, my K/D {me['kills']}/{me['deaths']}, duels {dict(duels)}, {len(texts[name]) // 1024} K chars")

total = series[0]["summary"]["matches"]
check(total == len(matches), f"series: {total} matches, files {len(matches)}")
tot = collections.Counter()
for d in matches.values():
    for x in d["situations"]:
        tot[x["situation"], "rounds"] += x["rounds"]
        tot[x["situation"], "won"] += x["won"]
for x in series[0]["situations"]:
    want = (tot[x["situation"], "rounds"], tot[x["situation"], "won"])
    check((x["rounds"], x["won"]) == want, f"series: {x['situation']} {x['rounds']}/{x['won']}, matches add up to {want}")
lost = sum(len(m["lost_rounds"]) for m in series[0]["matches_newest_first"])
check(lost == tot["все раунды", "rounds"] - tot["все раунды", "won"], f"series: lost rounds {lost}")

if problems:
    print(f"FAILED, {len(problems)} contradictions:", *problems, sep="\n  ")
    sys.exit(1)
print("no contradictions")
