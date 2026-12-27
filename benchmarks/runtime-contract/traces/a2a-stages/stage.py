#!/usr/bin/env python3
"""`stage.py OUT_DIR`: for each sampled request, the time between its stamps; for each arm, what the slow requests
spent more of than the median ones. Times in microseconds."""
import collections, glob, os, statistics, sys
out = sys.argv[1]
STAGES = ("to_wake", "to_read", "to_handler", "handler", "to_write", "to_client")
arms = collections.defaultdict(list)
plain = collections.defaultdict(list)
for path in sorted(glob.glob(f"{out}/*.client")):
    rnd, name, mode = os.path.basename(path)[:-len(".client")].split(".")
    sent = {}
    for line in open(path):
        _, i, a, b = line.split()
        sent[int(i)] = (int(a), int(b))
    start = min(a for a, _ in sent.values()) + 2_000_000_000
    if mode == "plain":
        plain[name] += [(b - a) / 1000 for a, b in sent.values() if a >= start]
        continue
    read, handled = {}, {}
    for line in open(path[:-len("client")] + "server"):
        f = line.split()
        if f[0] == "r":
            read[int(f[1])] = [int(x) for x in f[2:]]
        elif f[0] == "h":
            handled[int(f[1])] = [int(x) for x in f[2:]]
    for i, (c0, c1) in sent.items():
        if c0 < start or i not in read or i not in handled or len(read[i]) < 8:
            continue
        woke, at, cpu, thread, wrote, wrote_cpu, wrote_thread, waited = read[i]
        h0, h1, h_thread, h_end_thread = handled[i]
        seen = woke and woke >= c0
        row = {"to_wake": (woke - c0 if seen else 0), "to_read": at - (woke if seen else c0), "to_handler": h0 - at,
               "handler": h1 - h0, "to_write": wrote - h1, "to_client": c1 - wrote}
        row = {k: v / 1000 for k, v in row.items()}
        row["total"] = (c1 - c0) / 1000
        row["no_wake"] = not seen
        row["off_cpu"] = ((wrote - at) - (wrote_cpu - cpu)) / 1000 if thread == wrote_thread else None
        row["moved"] = thread != wrote_thread
        row["write_waited"] = waited
        arms[name].append(row)

def pct(values, q):
    values = sorted(values)
    return values[min(len(values) - 1, int(q * len(values)))]

for name, rows in arms.items():
    totals = [r["total"] for r in rows]
    print(f"== {name}: {len(rows)} sampled; total p50 {pct(totals, .5):.0f} p99 {pct(totals, .99):.0f} "
          f"p999 {pct(totals, .999):.0f}; unprobed server p50 {pct(plain[name], .5):.0f} "
          f"p99 {pct(plain[name], .99):.0f}")
    print(f"   no wake seen {sum(r['no_wake'] for r in rows)}, moved thread before the write "
          f"{sum(r['moved'] for r in rows)}, write waited {sum(r['write_waited'] for r in rows)}")
    lo, hi, top = pct(totals, .45), pct(totals, .55), pct(totals, .99)
    middle = [r for r in rows if lo <= r["total"] <= hi]
    slow = [r for r in rows if r["total"] >= top]
    base = {s: statistics.mean(r[s] for r in middle) for s in STAGES}
    worst = collections.Counter(max(STAGES, key=lambda s: r[s] - base[s]) for r in slow)
    print("   stage\tp50\tp99\tmiddle mean\tslow mean\texcess\tslow requests it is the largest excess of")
    for s in STAGES:
        values = [r[s] for r in rows]
        mean = statistics.mean(r[s] for r in slow)
        print(f"   {s}\t{pct(values, .5):.0f}\t{pct(values, .99):.0f}\t{base[s]:.0f}\t{mean:.0f}\t{mean - base[s]:.0f}"
              f"\t{worst[s]}/{len(slow)}")
    off = [r["off_cpu"] for r in slow if r["off_cpu"] is not None]
    print(f"   slow requests off their CPU over 100 µs between read and write: {sum(v > 100 for v in off)}/{len(off)}")
