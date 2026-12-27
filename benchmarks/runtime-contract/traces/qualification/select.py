#!/usr/bin/env python3
"""`select.py screen.tsv`: for each case and each side, the candidate the rule written in README.md picks."""
import math
import pathlib
import statistics
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2]))
import score  # noqa: E402

rows = score.load(sys.argv[1])
for row in rows.values():
    score.check(row)
for case in score.cases(rows):
    for side in ("native", "tokio"):
        servers = [s for s in dict.fromkeys(s for c, s, _ in rows if c == case) if s.startswith(side)]
        figures = {s: [r for (c, server, _), r in rows.items() if c == case and server == s] for s in servers}
        median = {s: {m: statistics.median(float(r[m]) for r in found) for m in score.measures(found[0])}
                  for s, found in figures.items()}
        base = f"{side}-default" if f"{side}-default" in median else f"{side}-preset"
        lowest = min(m[score.CPU] for m in median.values())
        scored = {}
        for server, found in median.items():
            ratios = [math.log(found[m] / median[base][m]) for m in found if m != score.CPU]
            scored[server] = (math.exp(statistics.fmean(ratios)), found[score.CPU] / lowest)
        eligible = {s: v for s, v in scored.items() if v[1] <= score.CPU_LIMIT}
        chosen = min(eligible, key=lambda s: eligible[s][0])
        print(f"{case} {side}: {chosen}")
        for server, (latency, cpu) in sorted(scored.items(), key=lambda item: item[1][0]):
            print(f"    {server:24} latency {latency:.3f} of {base}, cpu {cpu:.3f} of the side's lowest"
                  f"{'' if server in eligible else '  left out'}")
