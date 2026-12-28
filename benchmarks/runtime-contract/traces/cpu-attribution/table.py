#!/usr/bin/env python3
"""`table.py OUT_DIR`: processor time a request by kind of code, from the counted runs in OUT_DIR (stat.tsv and
*.stat) and the sampled ones (attribute.txt, the output of attribute.py on the .perf files)."""
import collections
import glob
import os
import re
import statistics
import sys

out = sys.argv[1]
done, cost = collections.defaultdict(list), collections.defaultdict(list)
for line in open(os.path.join(out, "stat.tsv")):
    row = dict(cell.split("=", 1) for cell in line.rstrip("\n").split("\t"))
    done[row["case"], row["server"]].append(float(row["per_s"]))
    cost[row["case"], row["server"]].append(float(row["cpu_us_per_op"]))
counts = collections.defaultdict(lambda: collections.defaultdict(list))
for path in glob.glob(os.path.join(out, "*.stat")):
    case, server, run, _ = os.path.basename(path).split(".")
    for line in open(path):
        cells = line.split(";")
        if len(cells) > 3 and cells[2]:
            counts[case, server][cells[2]].append(float(cells[0]))
shares = collections.defaultdict(dict)
for line in open(os.path.join(out, "attribute.txt")):
    if line.startswith("== "):
        case, server = os.path.basename(line[3:].split("\t")[0]).removesuffix(".perf").split(".")
    elif not line.startswith("#"):
        name, share = line.rstrip("\n").split("\t")
        shares[case, server][name] = float(share)

median = statistics.median
for case in sorted({c for c, _ in shares}):
    servers = [s for c, s in sorted(shares) if c == case]
    total = {}
    print(f"== {case}\t" + "\t".join(servers))
    rows = collections.defaultdict(dict)
    for server in servers:
        rate = median(done[case, server])
        got = counts[case, server]
        seconds = 6.0
        micro = median(cost[case, server])
        total[server] = micro
        rows["requests done a second"][server] = f"{rate:.0f}"
        rows["CPU us a request"][server] = f"{micro:.2f}"
        for label, key in (("user instructions a request", "instructions:u"), ("kernel instructions a request", "instructions:k")):
            rows[label][server] = f"{median(got[key]) / seconds / rate:.0f}"
        rows["context switches a 1000 requests"][server] = f"{1000 * median(got['context-switches']) / seconds / rate:.0f}"
    kinds = sorted({k for s in servers for k in shares[case, s]},
                   key=lambda k: -max(shares[case, s].get(k, 0) * total[s] for s in servers))
    for name, row in rows.items():
        print(name + "\t" + "\t".join(row[s] for s in servers))
    print("-- CPU us a request by kind")
    for kind in kinds:
        values = [shares[case, s].get(kind, 0) / 100 * total[s] for s in servers]
        if max(values) >= 0.05:
            print(kind + "\t" + "\t".join(f"{v:.2f}" for v in values))
