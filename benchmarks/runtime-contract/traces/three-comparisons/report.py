#!/usr/bin/env python3
"""`report.py`: the three comparisons of each load from `rows.tsv`, and each server's medians."""
import pathlib
import statistics
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
import score

# (native default, profile, tuned native, tuned Tokio) of each load family.
ARMS = {
    "mcp-long": ("native-default", "mixed-compute", "mixed-compute", "tokio-e7-inplace"),
    "a2a-live": ("native-default", "io-responsive", "short-shared", "tokio-e7-global"),
    "combined": ("native-default", "mixed-compute", "short-shared", "tokio-e7-inplace"),
    "mcp-stream": ("native-default", "io-responsive", "short-shared", "tokio-e7-global"),
}
SHOWN = ("control", "call", "poll", "send", "stream", "progress", "live_due", "release", "tool")

rows = score.load(HERE / "rows.tsv")
for case in score.cases(rows):
    default, profile, tuned, tokio = ARMS[case.rsplit("-", 1)[0]]
    print(case)
    for which, native, other in (("default", default, "tokio-default"), ("profile", profile, "tokio-default"), ("tuned", tuned, tokio)):
        try:
            found = score.standing(rows, score.compare(rows, case, native, other))
        except score.Refused as refused:
            print(f"  {which}: {native} / {other}: not compared, {refused}")
            continue
        passed, failed, unsettled = score.counts(found)
        print(f"  {which}: {native} / {other}: {passed}/{failed}/{unsettled}")
        print("    fails: " + " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if r.verdict == "fail"))
        print("    wins:  " + " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if score.wins(r)))
    for server in dict.fromkeys((default, profile, tuned, "tokio-default", tokio)):
        mine = [row for (c, s, _), row in rows.items() if (c, s) == (case, server)]
        median = lambda key: statistics.median(float(row[key]) for row in mine)
        shown = " ".join(f"{o}={median(o + '_p50_us'):.0f}/{median(o + '_p99_us'):.0f}" for o in SHOWN if o + "_p99_us" in mine[0])
        print(f"  {server:17} {shown} cores={median('server_cores'):.2f}")
