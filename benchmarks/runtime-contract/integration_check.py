#!/usr/bin/env python3
"""A short check of the runtime candidates and the executors under them, against plain tokio, in one session.

Build the harness with `--no-default-features --features native` for the native series, and with its default features for the
tokio backend. Plain tokio is the baseline harness (`benchmarks/baseline/tokio-baseline`). Then
`integration_check.py OUTPUT.tsv LABEL=BINARY:SERIES[@CANDIDATE] ...`, for example
`integration_check.py candidates.tsv reference=$NATIVE:turul@reference worker-local=$NATIVE:turul@worker-local
direct-first-party=$NATIVE:reclaimable-local turul-tokio=$HARNESS:turul plain-tokio=$BASELINE:tokio`. `@CANDIDATE` sets
TURUL_RT_NATIVE_CANDIDATE for that series, which only a native harness reads.

Each cell is `RUNS` independent processes (`PROCESS_SECONDS`, 1.5 by default) for every series, run in turn (one process of each series, then the
next round, and the order rotates each round), so a drift in the machine reaches every series alike. A process is reduced to the median of its batches first; the
file records the median of those process medians, a 95% bootstrap interval of it (10,000 resamples, fixed seed) and the
smallest and largest process median.
"""
import os
import random
import statistics
import subprocess
import sys

import native_settings

RUNS = int(os.environ.get("RUNS", "9"))
# Seconds a process runs, recorded in every row of the output. A few processes of 0.8 seconds find a difference of tens of nanoseconds in a
# quarter of the time of the default.
SECONDS = os.environ.get("PROCESS_SECONDS", "1.5")
CELLS = [(6, site, "trivial") for site in ("outside", "inside", "producers4")] + [(12, "inside", "yields"), (12, "inside", "pingpong")]
if "CELLS" in os.environ:
    # `CELLS=1:producers4:trivial,6:inside:yields`: workers, site and shape of each cell.
    CELLS = [(int(w), site, shape) for w, site, shape in (cell.split(":") for cell in os.environ["CELLS"].split(","))]


def interval(medians):
    """A 95% bootstrap interval of the median of the process medians."""
    rng = random.Random(1)
    resampled = sorted(statistics.median(rng.choices(medians, k=len(medians))) for _ in range(10_000))
    return resampled[249], resampled[9_749]


def process_median(binary, series, site, shape, workers, tasks=None):
    """The median of one process's batches, in ns a task. `tasks` is how many tasks a round spawns, 1,000 if None."""
    series, _, candidate = series.partition("@")
    env = native_settings.environment(candidate, {**os.environ, "SPAWN_SECONDS": SECONDS,
                                                  **({"SPAWN_TASKS": str(tasks)} if tasks else {})})
    out = subprocess.run([binary, f"sched/{series}/{site}/immediate/{shape}", "mt", str(workers)], capture_output=True, text=True,
                         env=env, check=True).stdout
    return statistics.median(float(p[3]) for p in (line.split("\t") for line in out.splitlines()) if len(p) == 4 and p[2] == "ns_per_task")


def main():
    target = sys.argv[1]
    series = []
    for arg in sys.argv[2:]:
        label, rest = arg.split("=", 1)
        binary, name = rest.rsplit(":", 1)
        series.append((label, binary, name))
    rows = []
    for workers, site, shape in CELLS:
        medians = {label: [] for label, _, _ in series}
        for run in range(RUNS):
            # The order rotates each round, so a series is not always first or last.
            for label, binary, name in series[run % len(series):] + series[: run % len(series)]:
                medians[label].append(process_median(binary, name, site, shape, workers))
        for label, _, _ in series:
            ms = medians[label]
            lo, hi = interval(ms)
            rows.append((label, workers, f"{site}/{shape}", statistics.median(ms), lo, hi, min(ms), max(ms), len(ms)))
    with open(target, "w") as f:
        f.write("series\tworkers\tworkload\tmedian_ns\tci_lo_ns\tci_hi_ns\tmin_ns\tmax_ns\truns\tseconds\n")
        for label, workers, workload, med, lo, hi, least, most, n in rows:
            f.write(f"{label}\t{workers}\t{workload}\t{med:.0f}\t{lo:.0f}\t{hi:.0f}\t{least:.0f}\t{most:.0f}\t{n}\t{SECONDS}\n")
            print(f"{label:26s}{workers:3d} {workload:22s}{med:7.0f}  CI {lo:.0f}-{hi:.0f}  processes {least:.0f}-{most:.0f}")


if __name__ == "__main__":
    main()
