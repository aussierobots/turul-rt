#!/usr/bin/env python3
"""`report.py [rows-pool4.tsv]`: paired ratios with 95% intervals from rows.tsv, and median figures, one block a comparison.

A measure passes when its whole interval is at or within the limit, fails when wholly beyond it, and is otherwise
inconclusive. Held-stream delivery is timed from when an event was due."""
import collections
import math
import pathlib
import statistics
import sys

T = [12.71, 4.30, 3.18, 2.78, 2.57, 2.45, 2.36, 2.31, 2.26]
LABELS = ("send", "poll", "call", "list", "notify", "control", "stream", "progress", "live_due", "release")

rows = {}
for line in open(pathlib.Path(__file__).parent / (sys.argv[1] if sys.argv[1:] else "rows.tsv")):
    row = dict(x.split("=", 1) for x in line.rstrip("\n").split("\t") if "=" in x)
    rows[row["case"], row["server"], row["run"]] = row
cases = sorted({c for c, _, _ in rows})


def ratio(case, a, b, metric):
    logs = [math.log(float(v[metric]) / float(rows[case, b, k][metric]))
            for (c, s, k), v in rows.items() if c == case and s == a]
    mean = statistics.fmean(logs)
    half = T[len(logs) - 2] * statistics.stdev(logs) / math.sqrt(len(logs))
    return math.exp(mean), math.exp(mean - half), math.exp(mean + half)


def metrics(case):
    row = next(v for (c, _, _), v in rows.items() if c == case)
    return [f"{l}_{p}_us" for l in LABELS for p in ("p50", "p99") if f"{l}_{p}_us" in row] + ["cpu_us_per_op"]


def median(case, server, metric):
    return statistics.median(float(v[metric]) for (c, s, _), v in rows.items() if c == case and s == server)


bad = sum(int(v["failures"]) + int(v["stranded"]) + abs(int(v["leaked"])) + int(v.get("live_failures", 0))
          for v in rows.values())
print(f"failures, stranded and leaked {bad}; lowest achieved over offered {min(float(v['rate_ratio']) for v in rows.values())}")
present = {s for _, s, _ in rows}
pairs = (("native-default", "tokio-default"), ("native", "tokio"), ("native", "tokio-cap"), ("native-pool", "tokio-pool"),
         ("native-pool", "tokio-cap-pool"), ("native", "tokio-pool"), ("native", "tokio-cap-pool"),
         ("native-default", "tokio-pool"), ("native", "tokio-pool4"), ("native", "tokio-cap-pool4"),
         ("native-default", "tokio-pool4"))
for a, b in (p for p in pairs if present.issuperset(p)):
    print(f"== {a} / {b}: pass/fail/inconclusive, then ratios (* interval excludes 1)")
    for case in cases:
        counts = collections.Counter()
        for metric in metrics(case):
            _, low, high = ratio(case, a, b, metric)
            limit = 1.03 if metric.startswith("cpu") else 1.05
            counts["pass" if high <= limit else "fail" if low > limit else "inconclusive"] += 1
        shown = []
        for metric in ("control_p99_us", "poll_p99_us", "send_p99_us", "stream_p99_us", "call_p99_us",
                       "live_due_p99_us", "cpu_us_per_op"):
            if metric in metrics(case):
                value, low, high = ratio(case, a, b, metric)
                shown.append(f"{metric.removesuffix('_us_per_op').removesuffix('_us')}={value:.2f}"
                             f"{'*' if low > 1 or high < 1 else ''}")
        print(f"  {case:22}{counts['pass']}/{counts['fail']}/{counts['inconclusive']}  {' '.join(shown)}")

print("== medians of the rounds, µs")
for case in cases:
    shown = [m for m in ("control_p99_us", "poll_p99_us", "stream_p99_us", "call_p99_us", "tool_p99_us", "busy_p99_us")
             if any(c == case and m in v for (c, _, _), v in rows.items())]
    print(f"  {case}: {' '.join(m.removesuffix('_us') for m in shown)}")
    for server in ("native-default", "tokio-default", "native", "tokio", "tokio-cap", "native-pool", "tokio-pool",
                   "tokio-cap-pool", "tokio-pool4", "tokio-cap-pool4"):
        if server not in present:
            continue
        print(f"    {server:16}" + " ".join(f"{median(case, server, m):8.0f}" for m in shown))
