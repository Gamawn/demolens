"""Which numbers of the analysis moved: python -I compare_analysis.py <old matches dir> <new matches dir>

Both folders hold <match>/analysis.json. Fields are grouped by path, so a change that should touch one metric
and moves ten others is visible at once. Exit code 1: the results differ but analysis::VERSION is the same.
"""
import collections
import json
import pathlib
import sys

EXAMPLES = 3


def load(root):
    return {p.parent.name: json.loads(p.read_text(encoding="utf-8")) for p in sorted(pathlib.Path(root).glob("*/analysis.json"))}


def diff(path, a, b, out):
    """Appends (path, old, new) for every leaf that differs."""
    if isinstance(a, dict) and isinstance(b, dict):
        for k in [*a, *(k for k in b if k not in a)]:
            if k not in a or k not in b:
                out.append((f"{path}.{k}", "(no field)" if k not in a else "...", "(no field)" if k not in b else "..."))
            else:
                diff(f"{path}.{k}", a[k], b[k], out)
    elif isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            out.append((f"{path} (count)", len(a), len(b)))
        else:
            for x, y in zip(a, b):
                diff(f"{path}[]", x, y, out)
    elif isinstance(a, float) or isinstance(b, float):
        if a is None or b is None or abs(a - b) > 1e-4 * max(1.0, abs(a), abs(b)):
            out.append((path, a, b))
    elif a != b:
        out.append((path, a, b))


def show(v):
    return f"{v:.2f}" if isinstance(v, float) else str(v)[:60]


old, new = load(sys.argv[1]), load(sys.argv[2])
common = [k for k in old if k in new]
if not common:
    sys.exit("no common matches")
versions = [sorted({a["version"] for a in side.values()}) for side in (old, new)]
print(f"matches compared: {len(common)}, analysis::VERSION {versions[0]} -> {versions[1]}")

groups = collections.defaultdict(list)
findings = collections.Counter()
for key in common:
    a, b = old[key], new[key]
    out = []
    diff("duels", a["duels"], b["duels"], out)
    groups_here = [(p, x, y, key[:10]) for p, x, y in out]
    after = {p["name"]: p for p in b["players"]}
    for p in a["players"]:
        q = after.get(p["name"])
        if q is None:
            groups_here.append(("players", p["name"], "(gone)", key[:10]))
            continue
        out = []
        diff("player", {k: v for k, v in p.items() if k != "insights"}, {k: v for k, v in q.items() if k != "insights"}, out)
        groups_here += [(path, x, y, f"{key[:10]} {p['name']}") for path, x, y in out]
        before, now = (collections.Counter(i["title"] for i in r["insights"]) for r in (p, q))
        findings.update({f"- {t}": n for t, n in (before - now).items()})
        findings.update({f"+ {t}": n for t, n in (now - before).items()})
        if p["insights"] != q["insights"]:
            groups_here.append(("player.insights", len(p["insights"]), len(q["insights"]), f"{key[:10]} {p['name']}"))
    for path, x, y, who in groups_here:
        groups[path].append((x, y, who))

for path, rows in sorted(groups.items(), key=lambda g: -len(g[1])):
    print(f"{path}: {len(rows)} changed")
    for x, y, who in rows[:EXAMPLES]:
        print(f"    {who}: {show(x)} -> {show(y)}")
if findings:
    print("findings that appeared (+) or went away (-), players x matches:")
    for t, n in findings.most_common(30):
        print(f"    {t}: {n}")
if not groups:
    print("no differences")
elif versions[0] == versions[1]:
    print("FAILED: the results changed, but analysis::VERSION did not: stored matches would keep the old numbers")
    sys.exit(1)
