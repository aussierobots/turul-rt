#!/usr/bin/env python3
"""`report.py`: the confirmation's comparison of the tuned arms of each load, native against Tokio, and their medians."""
import pathlib
import statistics
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
import score

PAIRS = {
    "mcp-long": ("mixed-compute", "tokio-e7-inplace"),
    "a2a-live": ("short-shared", "tokio-e7-global"),
    "combined": ("short-shared", "tokio-e7-inplace"),
}
SHOWN = ("control", "call", "poll", "send", "stream", "progress", "live_due", "release", "tool")

rows = score.load(HERE / "confirm.tsv")
for case in score.cases(rows):
    native, tokio = PAIRS[case.rsplit("-", 1)[0]]
    try:
        found = score.standing(rows, score.compare(rows, case, native, tokio))
    except score.Refused as refused:
        print(f"{case}: {native} / {tokio}: not compared, {refused}")
        continue
    passed, failed, unsettled = score.counts(found)
    print(f"{case}: {native} / {tokio}: pass/fail/inconclusive {passed}/{failed}/{unsettled}")
    print("  fails: " + " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if r.verdict == "fail"))
    print("  wins:  " + " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if score.wins(r)))
    for server in (native, tokio):
        mine = [row for (c, s, _), row in rows.items() if (c, s) == (case, server)]
        median = lambda key: statistics.median(float(row[key]) for row in mine)
        shown = " ".join(f"{o}={median(o + '_p99_us'):.0f}" for o in SHOWN if o + "_p99_us" in mine[0])
        print(f"  {server:17} p99 us: {shown} cores={median('server_cores'):.2f}")
