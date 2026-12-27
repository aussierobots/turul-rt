#!/usr/bin/env python3
"""`http_report.py`: paired ratios over http.tsv with 95% t intervals; a measure passes wholly within the limit, fails wholly
beyond it, and is otherwise inconclusive. Held-stream delivery is timed from when an event was due."""
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2]))
import score  # noqa: E402

rows = score.load(pathlib.Path(__file__).parent / "http.tsv")
for a, b in (("native-default", "tokio-default"), ("native-short", "tokio-default"), ("native", "tokio-default"),
             ("native-short", "native-default"), ("native-default", "tokio-pool4"), ("native-short", "tokio-pool4"),
             ("native", "tokio-pool4")):
    total, parts = [0, 0, 0], []
    for case in ("mcp-long-60k", "a2a-live-100k", "combined-100k"):
        found = score.compare(rows, case, a, b)
        total = [t + n for t, n in zip(total, score.counts(found))]
        fails = " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if r.verdict == "fail")
        parts.append("    {:14}{}/{}/{} {}".format(case, *score.counts(found), fails))
    print("{} / {}: {}/{}/{}".format(a, b, *total))
    print("\n".join(parts))
