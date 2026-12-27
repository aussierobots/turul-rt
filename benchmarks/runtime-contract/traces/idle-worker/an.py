#!/usr/bin/env python3
"""`an.py DIR`: the probe's totals over the loaded part of each run in DIR/out, and request p99 from DIR/rows.tsv."""
import collections
import glob
import statistics
import sys

W = sys.argv[1]


def parse(line):
    row = dict(x.split("=", 1) for x in line.split())
    for name in ("waits", "arrivals"):
        row[name] = collections.Counter({int(a): int(b) for a, b in (x.split(":") for x in row[name].split(",") if x)})
    return {k: v if isinstance(v, collections.Counter) else int(v) for k, v in row.items()}


def floor(bucket):
    return bucket if bucket < 8 else (8 + bucket % 8) << (bucket // 8 - 1)


def quantile(hist, q):
    total, seen = sum(hist.values()), 0
    for bucket in sorted(hist):
        seen += hist[bucket]
        if seen >= q * total:
            return floor(bucket) / 1000
    return 0.0


def window(path):
    """The difference between the first and last lines of the loaded part: quarters with over 70% of the most polls."""
    rows = [parse(line) for line in open(path) if line.endswith("\n")]
    if len(rows) < 3:
        return None
    steps = [b["n@0"] - a["n@0"] for a, b in zip(rows, rows[1:])]
    loaded = [i for i, step in enumerate(steps) if step > 0.7 * max(steps)]
    first, last = rows[loaded[0]], rows[loaded[-1] + 1]
    return {k: last[k] - first[k] for k in last}


runs = collections.defaultdict(list)
for path in glob.glob(f"{W}/out/*"):
    name = path.rsplit("/", 1)[1].rsplit("-", 1)[0]
    found = window(path)
    # The measured load is by far the longest and busiest process a probe file comes from.
    if found and found["n@0"] > 200_000:
        runs[name].append(found)


def share(part, whole):
    return 100 * part / whole if whole else 0.0


def median(values):
    return statistics.median(values)


for name, found in sorted(runs.items()):
    print(f"== {name}: {len(found)} runs, median of runs")
    print("  share of all time: asleep %.0f%%, coming %.0f%%" % (
        median(share(r["alone_total"], r["at"]) for r in found),
        median(share(r["coming_total"], r["at"]) for r in found)))
    print("  task wait us: p50 %.0f p99 %.0f p999 %.0f; woken worker arrives p50 %.1f p99 %.0f" % tuple(
        median(quantile(r[h], q) for r in found)
        for h, q in (("waits", .5), ("waits", .99), ("waits", .999), ("arrivals", .5), ("arrivals", .99))))
    late = [median(r[k] for r in found) for k in ("late_busy", "late_free", "prompt_busy", "prompt_free")]
    print("  woken workers later than 100 us: %.0f (%.0f%% had another awake worker on their last CPU; of prompt ones %.1f%%)" % (
        late[0] + late[1], share(late[0], late[0] + late[1]), share(late[2], late[2] + late[3])))
    print("  of waiting >=100 us, a worker coming while another still slept: %.0f%%" % median(
        share(r["crowded@100"], r["wait@100"]) for r in found))
    for group in (0, 100, 250, 500):
        n = f"n@{group}"

        def per(field, of=n):
            return median(share(r[f"{field}@{group}"], r[f"{of}@{group}" if of != n else n]) for r in found)

        waits = median(r[n] for r in found)
        print("  waits >=%3d us: %8d | of the waiting: asleep %.0f%% coming %.0f%% busy %.0f%% | waits with a free worker"
              " half the time %.0f%% (asleep %.0f%%), never %.0f%% | ahead %.0f, ran elsewhere %.0f%%,"
              " local/slot/yielded/shared %.0f/%.0f/%.0f/%.0f, CPU shared %.1f%%" % (
                  group, waits,
                  per("alone", "wait"), per("coming", "wait"),
                  100 - per("alone", "wait") - per("coming", "wait"),
                  per("free_half"), per("alone_half"), per("free_none"),
                  median(r[f"ahead@{group}"] / max(r[n], 1) for r in found),
                  per("elsewhere"), per("local"), per("slot"), per("yielded"), per("shared"),
                  per("cpu_shared", "cpu_known")))

figures = collections.defaultdict(list)
for line in open(f"{W}/rows.tsv"):
    row = dict(x.split("=", 1) for x in line.rstrip("\n").split("\t") if "=" in x)
    figures[row["server"]].append(row)
keys = ("send_p99_us", "poll_p99_us", "control_p99_us", "stream_p99_us", "release_p99_us", "failures")
print("\nrequest p99 us, median of runs: server " + " ".join(keys))
for name, found in figures.items():
    print(" ", name, *(f"{median(float(r[k]) for r in found):.0f}" for k in keys))
