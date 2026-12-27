#!/usr/bin/env python3
"""`report.py steady.tsv burst.tsv`: medians over the rounds, with their ranges, and the criteria of README.md."""
import collections
import statistics
import sys


def read(path):
    with open(path, encoding="utf-8") as rows:
        return [dict(field.split("=", 1) for field in row.rstrip("\n").split("\t")) for row in rows]


def grouped(rows):
    groups = collections.defaultdict(list)
    for row in rows:
        groups[row["case"], row["server"]].append(row)
    return groups


def values(rows, key):
    return [float(row[key]) for row in rows]


def middle(rows, key):
    return statistics.median(values(rows, key))


def summed(rows, suffix):
    return [sum(float(v) for k, v in row.items() if k.endswith(suffix)) for row in rows]


def spread(rows, key):
    found = values(rows, key)
    return f"{statistics.median(found) / 1000:.1f} ({min(found) / 1000:.1f} to {max(found) / 1000:.1f})"


steady, burst = grouped(read(sys.argv[1])), grouped(read(sys.argv[2]))
for case in dict.fromkeys(case for case, _ in steady):
    print(f"== {case}: medians over rounds (range); ms")
    print("server\tdone/s\trefused/s\tprobe p99\trelease p99\tcontrol p99\tcores\tpeak MB\tbad\tunanswered\tleft")
    for (c, server), rows in steady.items():
        if c != case:
            continue
        print(f"{server}\t{statistics.median(summed(rows, '_ok_per_s')):.0f}"
              f"\t{statistics.median(summed(rows, '_refused_per_s')):.0f}"
              f"\t{spread(rows, 'probe_p99_us')}\t{spread(rows, 'release_p99_us')}\t{spread(rows, 'control_p99_us')}"
              f"\t{middle(rows, 'server_cores'):.2f}\t{max(values(rows, 'peak_mb')):.0f}"
              f"\t{sum(summed(rows, '_bad')):.0f}\t{sum(summed(rows, '_unanswered')):.0f}"
              f"\t{sum(values(rows, 'stranded') + values(rows, 'leaked') + values(rows, 'cancel_failures')):.0f}")

PAIRS = [("native-default", "tokio-default"), ("native-mixed-compute", "tokio-default"),
         ("native-mixed-compute-2", "tokio-default"), ("native-isolated", "tokio-pool"),
         ("native-isolated-admit", "tokio-pool-admit"), ("native-default", "tokio-inplace"),
         ("native-mixed-compute", "tokio-inplace"), ("native-mixed-compute-2", "tokio-inplace")]
print("\n== past capacity, native over tokio (median of per-round ratios, range); holds at 1.05 or less")
for native, tokio in PAIRS:
    a, b = steady["mcp-long-100k", native], steady["mcp-long-100k", tokio]
    for key in ("probe_p99_us", "release_p99_us"):
        ratios = [x / y for x, y in zip(values(a, key), values(b, key))]
        print(f"{native} / {tokio}\t{key}\t{statistics.median(ratios):.2f} ({min(ratios):.2f} to {max(ratios):.2f})")
    done = [x / y for x, y in zip(summed(a, "_ok_per_s"), summed(b, "_ok_per_s"))]
    print(f"{native} / {tokio}\tcompleted\t{statistics.median(done):.2f} ({min(done):.2f} to {max(done):.2f})")

print("\n== admission: successful completions with it over without, past capacity; holds at 0.95 or more")
for side, without in (("native-isolated-admit", "native-isolated"), ("tokio-pool-admit", "tokio-pool")):
    a, b = steady["mcp-long-100k", side], steady["mcp-long-100k", without]
    for name, done in (("all", [x / y for x, y in zip(summed(a, "_ok_per_s"), summed(b, "_ok_per_s"))]),
                       ("work calls", [(x["call_ok_per_s"], x["tool_ok_per_s"], y["call_ok_per_s"], y["tool_ok_per_s"])
                                       for x, y in zip(a, b)])):
        if name == "work calls":
            done = [(int(c) + int(t)) / (int(d) + int(u)) for c, t, d, u in done]
        print(f"{side}\t{name}\t{statistics.median(done):.2f} ({min(done):.2f} to {max(done):.2f})")

print("\n== burst: probe p99 in ms, and seconds after the burst until back within twice normal")
print("server\tnormal\tduring\trecovered after (median, worst)\tbad\tunanswered\tleft")
for (_, server), rows in burst.items():
    print(f"{server}\t{spread(rows, 'normal_p99_us')}\t{spread(rows, 'burst_p99_us')}"
          f"\t{middle(rows, 'recovered_after_s'):.1f}, {max(values(rows, 'recovered_after_s')):.1f}"
          f"\t{sum(values(rows, 'bad')):.0f}\t{sum(values(rows, 'unanswered')):.0f}"
          f"\t{sum(values(rows, 'stranded') + values(rows, 'leaked')):.0f}")
