"""Our numbers against FACEIT's official ones: python -I check_faceit.py <data dir>

Offline: library.json keeps the statistics that came with the match details. K/D/A must be equal for all ten
players; ADR may differ by up to ADR_TOLERANCE.
"""
import json
import pathlib
import sys

ADR_TOLERANCE = 1.5

root = pathlib.Path(sys.argv[1])
entries = json.loads((root / "library.json").read_text(encoding="utf-8"))["entries"]
problems, gaps, matches = [], [], 0
for e in entries:
    stats = (e.get("faceit") or {}).get("stats") or []
    path = root / "matches" / e["key"] / "analysis.json"
    if e["stage"] != "Done" or not stats or not path.exists():
        continue
    matches += 1
    ours = {p["name"].lower(): p["basic"] for p in json.loads(path.read_text(encoding="utf-8"))["players"]}
    for s in stats:
        who = f"{e['key'][:10]} {s['nickname']}"
        b = ours.get(s["nickname"].lower())
        if b is None:
            problems.append(f"{who}: not in our analysis")
            continue
        mine, theirs = ([x["kills"], x["deaths"], x["assists"]] for x in (b, s))
        if mine != theirs:
            problems.append(f"{who}: K/D/A {mine}, FACEIT {theirs}")
        if s.get("adr") is not None:
            gaps.append(b["adr"] - s["adr"])
            if abs(gaps[-1]) > ADR_TOLERANCE:
                problems.append(f"{who}: ADR {b['adr']:.1f}, FACEIT {s['adr']:.1f}")
if not gaps:
    sys.exit("no FACEIT statistics in the library: nothing was compared")
print(f"FACEIT: matches {matches}, players {len(gaps)}, ADR difference on average {sum(gaps) / len(gaps):+.2f}, at most {max(map(abs, gaps)):.2f}")
if problems:
    print(f"FAILED, {len(problems)} mismatches:", *problems, sep="\n  ")
    sys.exit(1)
print("K/D/A of all players are equal")
