#!/usr/bin/env python3
"""`report.py [rows-pool4.tsv]`: paired ratios with 95% intervals from rows.tsv, and median figures, one block a comparison.

A measure passes when its whole interval is at or within the limit, fails when wholly beyond it, and is otherwise
inconclusive. Held-stream delivery is timed from when an event was due."""
import pathlib
import statistics
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2]))
import score  # noqa: E402

rows = score.load(pathlib.Path(__file__).parent / (sys.argv[1] if sys.argv[1:] else "rows.tsv"))
cases = score.cases(rows)


def metrics(case):
    return score.measures(next(v for (c, _, _), v in rows.items() if c == case))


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
        found = score.compare(rows, case, a, b)
        shown = []
        for metric in ("control_p99_us", "poll_p99_us", "send_p99_us", "stream_p99_us", "call_p99_us",
                       "live_due_p99_us", "cpu_us_per_op"):
            if metric in found:
                value, low, high, _ = found[metric]
                shown.append(f"{score.short(metric)}={value:.2f}{'*' if low > 1 or high < 1 else ''}")
        print("  {:22}{}/{}/{}  {}".format(case, *score.counts(found), " ".join(shown)))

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
