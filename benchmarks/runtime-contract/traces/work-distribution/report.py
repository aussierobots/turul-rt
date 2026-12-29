#!/usr/bin/env python3
"""`report.py`: the median of each arm on each load, and the streamed replies against native's default, run by run."""
import pathlib
import statistics
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
import score

ARMS = ("native", "steal-half", "owned-lending", "tokio-default", "tokio-e7")

rows = score.load(HERE / "rows.tsv")
print("medians of ten runs: CPU us/op, then p50/p99 us of call, release (cancellation) and progress (streaming)")
for case in score.cases(rows):
    print(case)
    for arm in ARMS:
        mine = [row for (c, s, _), row in rows.items() if (c, s) == (case, arm)]
        median = lambda key: statistics.median(float(row[key]) for row in mine)
        shown = " ".join(f"{o}={median(o + '_p50_us'):.0f}/{median(o + '_p99_us'):.0f}"
                         for o in ("call", "send", "release", "progress") if o + "_p99_us" in mine[0] and mine[0][o + "_p99_us"] not in ("", "-"))
        print(f"  {arm:14} cpu={median('cpu_us_per_op'):.1f} {shown}")

lines = (HERE / "stream.tsv").read_text().splitlines()
head = lines[0].split("\t")
stream = [dict(zip(head, line.split("\t"))) for line in lines[1:]]
print("streamed replies (tools-call-stream): medians of ten runs; runs of ten in which the arm was lower than native's default")
for rate in sorted({r["rate"] for r in stream}, key=float):
    print(rate)
    of = lambda arm: {r["run"]: r for r in stream if r["rate"] == rate and r["server"] == arm}
    base = of("native")
    for arm in ARMS:
        mine = of(arm)
        median = lambda key: statistics.median(float(r[key]) for r in mine.values())
        lower = " ".join(f"{k.split('_')[0]}={sum(float(mine[n][k]) < float(base[n][k]) for n in mine)}"
                         for k in ("cpu_us_per_op", "p50_us", "p99_us"))
        print(f"  {arm:14} served={median('achieved_per_s'):.0f} cpu={median('cpu_us_per_op'):.1f} "
              f"p50={median('p50_us'):.0f} p99={median('p99_us'):.0f}  lower: {lower if arm != 'native' else '-'}")
