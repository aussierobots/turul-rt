#!/usr/bin/env python3
"""Runs the scheduler study: spawn-and-join at several sites, completions, shapes, worker counts and runtimes.

Usage: run_scheduler.py TIER... with the binaries a tier uses named by PLAIN_TOKIO, TURUL_TOKIO and TURUL_NATIVE in the environment.
Tiers: borrow (execution classes that lend idle workers; borrow-samples.tsv and borrow-summary.tsv), own (the reclaimable executor against the others; executor-samples.tsv and executor-summary.tsv), lifecycle (creating and dropping an executor 400 times: lifecycle-samples.tsv and lifecycle-summary.tsv), shards (the registry study: reference counts, one lock held across the spawn, and where a task's entry goes; written to registry-samples.tsv and registry-summary.tsv), scaling (worker curves, trivial tasks, three sites), phases (gated against immediate completion), completions
(detached and unordered), extra (registry cost and worker-owned executors), wake (yields and message pairs across worker counts), shapes (the realistic task shapes), floor (one thread, tasks that never move), skew (dispatch
policies under a skewed open-loop load), skewkey (more runs of the policies the comparison turns on), batches (spawn_many sizes). RUNS independent processes for each series (FRESH=1 starts each result file the tiers write afresh, where the default appends), the series taken in a
rotating order so no series always runs first. Each process's samples are reduced to their median, and that goes to
scheduler-samples.tsv (ignored by git); scheduler-summary.tsv holds the median, minimum and maximum over the runs.
"""
import collections, os, statistics, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
RUNS = int(os.environ.get("RUNS", "5"))
BIN = {k: os.environ.get(k) for k in ("PLAIN_TOKIO", "TURUL_TOKIO", "TURUL_NATIVE")}

# the static executor with the ordinary executor's pieces added one at a time, and the shard choices of a sharded registry
REGISTRY_SERIES = ["static-counted", "static-locked", "tracked-spawner", "tracked-rotating", "tracked-hashed", "tracked-counter",
                   "tracked-poller", "tracked-one", "tracked-rotating-leaked", "tracked-hashed-s4", "tracked-hashed-s64"]
# tiers whose results go to their own pair of files, so that a study's references are all from its own runs
FILES = {"shards": "registry", "own": "executor", "lifecycle": "lifecycle", "borrow": "borrow"}

# label -> (binary, series name in the workload)
SERIES = {
    "plain-tokio": ("PLAIN_TOKIO", "tokio"),
    "turul-tokio": ("TURUL_TOKIO", "turul"),
    "turul-native": ("TURUL_NATIVE", "turul"),
    "direct-executor": ("TURUL_NATIVE", "executor"),
    "direct-local": ("TURUL_NATIVE", "local"),
    "plain-tokio-local": ("PLAIN_TOKIO", "local"),
    "direct-static": ("TURUL_NATIVE", "static"),
    "direct-roundrobin": ("TURUL_NATIVE", "roundrobin"),
    "direct-tracked": ("TURUL_NATIVE", "tracked"),
    **{f"direct-{name}": ("TURUL_NATIVE", name) for name in ("reclaimable", "reclaimable-local", "reclaimable-local-every")},
    **{f"direct-{name}": ("TURUL_NATIVE", name) for name in REGISTRY_SERIES},
    "direct-owned": ("TURUL_NATIVE", "owned"),
    **{f"direct-many{n}": ("TURUL_NATIVE", f"many{n}") for n in (8, 32, 128, 1000)},
}
CORE = ["plain-tokio", "turul-tokio", "turul-native", "direct-executor", "direct-static", "direct-roundrobin"]
WORKERS = [1, 2, 4, 6, 8, 12]


def plan(tier):
    jobs = []  # (label, workload tail, flavour, workers); a tail starting with "skew:" is a skew workload
    if tier == "scaling":
        for site in ("outside", "inside", "producers4"):
            for workers in WORKERS:
                jobs += [(s, f"{site}/immediate/trivial", "mt", workers) for s in CORE]
        for site in ("outside", "inside"):
            jobs += [(s, f"{site}/immediate/trivial", "ct", 1) for s in CORE[:3]]
    elif tier == "phases":
        for site in ("outside", "inside"):
            for workers in (1, 6):
                jobs += [(s, f"{site}/gated/trivial", "mt", workers) for s in CORE]
    elif tier == "shapes":
        for shape in ("cpu", "yields", "nested", "nested_inline", "pingpong"):
            for site in ("outside", "inside"):
                jobs += [(s, f"{site}/immediate/{shape}", "mt", 6) for s in CORE]
    elif tier == "completions":
        for completion in ("detached", "unordered"):
            for site in ("outside", "inside"):
                jobs += [(s, f"{site}/{completion}/trivial", "mt", 6) for s in CORE]
    elif tier == "floor":
        jobs += [("plain-tokio-local", "-", "ct", 1), ("direct-local", "-", "ct", 1)]
        jobs += [(s, "outside/immediate/trivial", "ct", 1) for s in CORE[:3]]
    elif tier == "skew":
        for load in (0.4, 0.7):
            for policy in ("shared", "local", "p2c", "hybrid", "classes", "jiq", "spill"):
                if policy != "spill":
                    jobs.append(("plain-tokio", f"skew:{policy}/{load}", "mt", 4))
                jobs.append(("direct-executor", f"skew:{policy}/{load}", "mt", 4))
            jobs += [("turul-tokio", f"skew:shared/{load}", "mt", 4), ("turul-native", f"skew:shared/{load}", "mt", 4)]
    elif tier == "borrow":
        # execution classes that lend idle workers, against the shared executor and the fixed split in the same run
        for load in (0.4, 0.7):
            jobs += [("direct-executor", f"skew:{policy}/{load}", "mt", 4) for policy in ("shared", "classes", "borrow")]
    elif tier == "skewkey":
        # more runs of the policies the comparison turns on, for the spread at each load
        for load in (0.4, 0.7):
            for policy in ("shared", "p2c", "classes", "local"):
                jobs += [("plain-tokio", f"skew:{policy}/{load}", "mt", 4), ("direct-executor", f"skew:{policy}/{load}", "mt", 4)]
            jobs += [("turul-tokio", f"skew:shared/{load}", "mt", 4), ("turul-native", f"skew:shared/{load}", "mt", 4)]
    elif tier == "extra":
        # the registry-cost and worker-owned series, with the shared and registry-free executors as same-run references
        series = ["direct-executor", "direct-static", "direct-tracked", "direct-owned"]
        for site in ("outside", "inside", "producers4"):
            for workers in WORKERS:
                jobs += [(s, f"{site}/immediate/trivial", "mt", workers) for s in series]
        for shape in ("cpu", "yields", "nested", "pingpong"):
            for site in ("outside", "inside"):
                jobs += [(s, f"{site}/immediate/{shape}", "mt", 6) for s in series]
        for site in ("outside", "inside"):
            jobs += [(s, f"{site}/detached/trivial", "mt", 6) for s in series]
    elif tier == "shards":
        series = ["direct-executor", "direct-static"] + [f"direct-{name}" for name in REGISTRY_SERIES]
        for site in ("outside", "inside", "producers4"):
            for workers in (2, 6, 12):
                jobs += [(s, f"{site}/immediate/trivial", "mt", workers) for s in series]
        for site in ("outside", "inside"):
            jobs += [(s, f"{site}/immediate/nested", "mt", 6) for s in series]
            jobs += [(s, f"{site}/detached/trivial", "mt", 6) for s in series]
        jobs += [(s, "inside/immediate/yields", "mt", 6) for s in series]
        jobs += [(s, "inside/immediate/pingpong", "mt", 6) for s in series]
    elif tier == "own":
        # the reclaimable executor against the executors it is measured against, in one run
        series = ["direct-executor", "direct-static", "direct-tracked-poller", "direct-reclaimable", "direct-reclaimable-local",
                  "direct-reclaimable-local-every"]
        for site in ("outside", "inside", "producers4"):
            for workers in (1, 2, 4, 6, 8, 12):
                jobs += [(s, f"{site}/immediate/trivial", "mt", workers) for s in series]
        for shape in ("cpu", "yields", "nested", "pingpong"):
            for site in ("outside", "inside"):
                jobs += [(s, f"{site}/immediate/{shape}", "mt", 6) for s in series]
        for completion in ("detached", "unordered"):
            for site in ("outside", "inside"):
                jobs += [(s, f"{site}/{completion}/trivial", "mt", 6) for s in series]
        for site in ("outside", "inside"):
            jobs += [(s, f"{site}/gated/trivial", "mt", 6) for s in series]
        for shape in ("yields", "pingpong"):
            for workers in (1, 2, 4, 8, 12):
                jobs += [(s, f"inside/immediate/{shape}", "mt", workers) for s in series]
    elif tier == "lifecycle":
        # creating and dropping an executor that holds waiting and never-polled tasks, 400 times
        jobs += [(s, "lifecycle", "mt", 4) for s in ("direct-static", "direct-executor", "direct-reclaimable", "direct-reclaimable-local")]
    elif tier == "wake":
        # tasks that yield, and pairs that trade messages, across worker counts: the cost of waking and rescheduling
        for shape in ("yields", "pingpong"):
            for workers in (1, 2, 4, 8, 12):
                jobs += [(s, f"inside/immediate/{shape}", "mt", workers) for s in CORE + ["direct-owned"]]
    elif tier == "batches":
        for workers in (1, 6):
            jobs += [(f"direct-many{n}", "outside/immediate/trivial", "mt", workers) for n in (8, 32, 128, 1000)]
    else:
        sys.exit(f"unknown tier {tier}")
    return jobs


def one(label, tail, flavour, workers):
    binary, series = SERIES[label]
    if BIN[binary] is None:
        sys.exit(f"{binary} names no binary: set it in the environment")
    if tail == "lifecycle":
        workload = f"lifecycle/{series}"
    elif tail.startswith("skew:"):
        workload = f"skew/{series}/{tail[5:]}"
    elif tail == "-":
        workload = f"sched/{series}"
    else:
        workload = f"sched/{series}/{tail}"
    out = subprocess.run([BIN[binary], workload, flavour, str(workers)], capture_output=True, text=True, timeout=600)
    if out.returncode != 0:
        sys.exit(f"{label} {tail} {flavour} {workers} failed: {out.stderr[-400:]}")
    by_unit = collections.defaultdict(list)
    for line in out.stdout.splitlines():
        parts = line.split("\t")
        if len(parts) == 4:
            by_unit[parts[2]].append(float(parts[3]))
    if not by_unit:
        sys.exit(f"{label} {tail} produced no samples")
    return {unit: statistics.median(values) for unit, values in by_unit.items()}


def main(tiers):
    for prefix in dict.fromkeys(FILES.get(tier, "scheduler") for tier in tiers):
        samples = open(os.path.join(HERE, f"{prefix}-samples.tsv"), "w" if os.environ.get("FRESH") else "a")
        if samples.tell() == 0:
            samples.write("run\tseries\tworkload\tflavour\tworkers\tunit\tvalue\n")
        for tier in (t for t in tiers if FILES.get(t, "scheduler") == prefix):
            jobs = plan(tier)
            runs = int(os.environ.get("RUNS_SKEW", "3")) if tier.startswith("skew") or tier == "borrow" else RUNS
            for run in range(runs):
                rotated = jobs[run % len(jobs):] + jobs[: run % len(jobs)]
                for label, tail, flavour, workers in rotated:
                    for unit, value in one(label, tail, flavour, workers).items():
                        samples.write(f"{run}\t{label}\t{tail}\t{flavour}\t{workers}\t{unit}\t{value:.1f}\n")
                samples.flush()
            print(f"{tier}: {len(jobs)} series x {runs} runs", file=sys.stderr)
        samples.close()
        summarise(prefix)


def summarise(prefix):
    rows = collections.defaultdict(list)
    with open(os.path.join(HERE, f"{prefix}-samples.tsv")) as handle:
        next(handle)
        for line in handle:
            run, series, workload, flavour, workers, unit, value = line.rstrip("\n").split("\t")
            rows[(workload, flavour, int(workers), unit, series)].append(float(value))
    with open(os.path.join(HERE, f"{prefix}-summary.tsv"), "w") as out:
        out.write("workload\tflavour\tworkers\tunit\tseries\truns\tmedian\tmin\tmax\n")
        for key in sorted(rows):
            values = rows[key]
            out.write("\t".join(map(str, key)) + f"\t{len(values)}\t{statistics.median(values):.0f}\t{min(values):.0f}\t{max(values):.0f}\n")


if __name__ == "__main__":
    main(sys.argv[1:] or ["scaling", "phases", "completions", "shapes", "floor", "batches", "skew", "shards", "own", "lifecycle"])
