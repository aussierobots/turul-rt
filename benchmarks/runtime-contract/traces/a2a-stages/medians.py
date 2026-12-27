#!/usr/bin/env python3
"""`medians.py rows.tsv`: median p99 by arm and request kind, plain and probed, and paired ratios to Tokio."""
import collections, math, statistics, sys
rows = collections.defaultdict(dict)
for line in open(sys.argv[1]):
    rnd, arm, mode, label, p50, p99, p999, per_s, failures = line.split("\t")
    assert int(failures) == 0, line
    rows[(arm, mode, label)][int(rnd)] = float(p99)
print("p99 µs, median of rounds\n\n| Request | Arm | Plain | Probed | Plain / Tokio (paired) |\n|---|---|---|---|---|")
for label in ("send", "stream", "poll", "tool", "control"):
    for arm in ("slots", "slots-busy32", "tokio-e7"):
        plain, probed, tokio = rows[(arm, "plain", label)], rows[(arm, "probe", label)], rows[("tokio-e7", "plain", label)]
        ratio = math.exp(statistics.mean(math.log(plain[r] / tokio[r]) for r in plain))
        print(f"| {label} | {arm} | {statistics.median(plain.values()):.0f} | {statistics.median(probed.values()):.0f} | {ratio:.2f} |")
