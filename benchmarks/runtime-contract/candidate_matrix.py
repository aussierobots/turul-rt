#!/usr/bin/env python3
"""Every runtime candidate through the same micro workloads, in one session.

Usage: candidate_matrix.py OUTPUT.tsv LABEL=BINARY[@CANDIDATE] ...

A binary is a contract harness (`turul-rt-contract-harness`) or the plain-tokio baseline (`tokio-baseline`); both take
`WORKLOAD FLAVOUR WORKERS` and print `workload<TAB>flavour<TAB>unit<TAB>value` lines. `@CANDIDATE` sets
TURUL_RT_NATIVE_CANDIDATE for that series, which only a harness built with `--no-default-features --features native` reads.
Each cell is `RUNS` independent processes of every series, one process of each in turn and the order rotated each round,
so a drift in the machine reaches every series alike. A process is reduced to the median of its samples; the file
records the median of those, a 95% bootstrap interval of it, and the smallest and largest process median.

`WORKERS` (default 6), `FLAVOUR` (`mt`, the default, or `ct`) and `WORKLOADS` (a comma-separated list) choose the cells. A workload
name may hold `{series}`, which is `tokio` for the plain-tokio baseline and `turul` for a harness, because the two name their
series differently in the skew workloads (`skew/{series}/shared/0.7`).
"""
import os
import statistics
import subprocess
import sys

from integration_check import interval

RUNS = int(os.environ.get("RUNS", "7"))
WORKERS = os.environ.get("WORKERS", "6")
FLAVOUR = os.environ.get("FLAVOUR", "mt")
WORKLOADS = os.environ.get(
    "WORKLOADS", "spawn_join,wake_pingpong,mpsc_throughput,timer_accuracy,cancel_latency,idle_memory,runtime_init"
).split(",")


def process_medians(binary, candidate, workload):
    """For each unit the process printed, the median of its samples."""
    env = {**os.environ, **({"TURUL_RT_NATIVE_CANDIDATE": candidate} if candidate else {})}
    named = workload.format(series="tokio" if os.path.basename(binary) == "tokio-baseline" else "turul")
    out = subprocess.run([binary, named, FLAVOUR, WORKERS], capture_output=True, text=True, env=env, check=True).stdout
    samples = {}
    for line in out.splitlines():
        fields = line.split("\t")
        if len(fields) == 4 and fields[0] == named:
            samples.setdefault(fields[2], []).append(float(fields[3]))
    return {unit: statistics.median(values) for unit, values in samples.items()}


def main():
    target = sys.argv[1]
    series = []
    for arg in sys.argv[2:]:
        label, rest = arg.split("=", 1)
        binary, _, candidate = rest.partition("@")
        series.append((label, binary, candidate or None))
    rows = []
    for workload in WORKLOADS:
        medians = {}
        for round_ in range(RUNS):
            turn = series[round_ % len(series):] + series[:round_ % len(series)]
            for label, binary, candidate in turn:
                for unit, value in process_medians(binary, candidate, workload).items():
                    medians.setdefault((label, unit), []).append(value)
        for label, _, _ in series:
            for (series_label, unit), values in medians.items():
                if series_label != label:
                    continue
                lo, hi = interval(values)
                rows.append((label, workload, unit, statistics.median(values), lo, hi, min(values), max(values), len(values)))
    with open(target, "w") as f:
        f.write("series\tworkload\tunit\tworkers\tflavour\tmedian\tci_lo\tci_hi\tmin\tmax\truns\n")
        for label, workload, unit, med, lo, hi, least, most, n in rows:
            f.write(f"{label}\t{workload}\t{unit}\t{WORKERS}\t{FLAVOUR}\t{med:.6g}\t{lo:.6g}\t{hi:.6g}\t{least:.6g}\t{most:.6g}\t{n}\n")
            print(f"{label:18s}{workload:18s}{unit:16s}{med:14.6g}  CI {lo:.6g}-{hi:.6g}")


if __name__ == "__main__":
    main()
