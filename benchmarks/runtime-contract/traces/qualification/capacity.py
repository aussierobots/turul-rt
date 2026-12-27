#!/usr/bin/env python3
"""`capacity.py capacity.tsv`: for each workload and server, the highest offered rate at which every round, and every
round below it, was offered in full without failure; and the figures at each rate."""
import collections
import statistics
import sys

runs = collections.defaultdict(list)
for line in open(sys.argv[1], encoding="utf-8"):
    row = dict(field.split("=", 1) for field in line.rstrip("\n").split("\t") if "=" in field)
    shape, rate = row["case"].rsplit("-", 1)
    runs[shape, row["server"], int(rate.removesuffix("k"))].append(row)


def held(row):
    return "error" not in row and float(row["rate_ratio"]) >= 0.99 and not any(
        int(row[count]) for count in ("failures", "stranded", "leaked"))


def middle(rows, key):
    found = [float(row[key]) for row in rows if key in row]
    return f"{statistics.median(found):.0f}" if found else "-"


for shape, server in sorted({(s, n) for s, n, _ in runs}):
    rates = sorted(r for s, n, r in runs if (s, n) == (shape, server))
    highest = 0
    for rate in rates:
        if not all(map(held, runs[shape, server, rate])):
            break
        highest = rate
    print(f"{shape:9} {server:24} held to {highest}k{' (the highest offered)' if highest == rates[-1] else ''}")
    for rate in rates:
        rows = runs[shape, server, rate]
        print(f"      {rate:4}k {sum(map(held, rows))}/{len(rows)} held, control p99 {middle(rows, 'control_p99_us'):>6} us,"
              f" server cores {statistics.median(float(r.get('server_cores', 0)) for r in rows):.2f},"
              f" load CPUs busy {middle(rows, 'load_busy')}%")
