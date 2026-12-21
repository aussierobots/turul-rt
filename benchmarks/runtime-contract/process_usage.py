#!/usr/bin/env python3
"""CPU time, instructions and peak memory of a whole harness process for each workload, on every series.

Usage: process_usage.py OUTPUT.tsv LABEL=BINARY[@CANDIDATE] ...

The arguments, `RUNS`, `WORKERS`, `FLAVOUR` and `WORKLOADS` are those of `candidate_matrix.py`, and so is the rotation of
the series. Each process is run under `/usr/bin/time -l` (macOS); a workload is the same fixed work in every series, warm
rounds included, so the process totals are comparable between series, not between workloads.
"""
import os
import re
import statistics
import subprocess
import sys

from candidate_matrix import FLAVOUR, RUNS, WORKERS, WORKLOADS
from integration_check import interval

FIELDS = {
    "cpu_s": None,
    "peak_rss_bytes": "maximum resident set size",
    "instructions": "instructions retired",
    "cycles": "cycles elapsed",
}


def usage(binary, candidate, workload):
    env = {**os.environ, **({"TURUL_RT_NATIVE_CANDIDATE": candidate} if candidate else {})}
    named = workload.format(series="tokio" if os.path.basename(binary) == "tokio-baseline" else "turul")
    err = subprocess.run(["/usr/bin/time", "-l", binary, named, FLAVOUR, WORKERS], capture_output=True, text=True,
                         env=env, check=True).stderr
    times = re.search(r"([\d.]+) real\s+([\d.]+) user\s+([\d.]+) sys", err)
    values = {"cpu_s": float(times.group(2)) + float(times.group(3))}
    for unit, label in FIELDS.items():
        if label:
            values[unit] = float(re.search(rf"(\d+)\s+{label}", err).group(1))
    return values


def main():
    target = sys.argv[1]
    series = []
    for arg in sys.argv[2:]:
        label, rest = arg.split("=", 1)
        binary, _, candidate = rest.partition("@")
        series.append((label, binary, candidate or None))
    with open(target, "w") as f:
        f.write("series\tworkload\tunit\tworkers\tflavour\tmedian\tci_lo\tci_hi\tmin\tmax\truns\n")
        for workload in WORKLOADS:
            seen = {}
            for round_ in range(RUNS):
                turn = series[round_ % len(series):] + series[:round_ % len(series)]
                for label, binary, candidate in turn:
                    for unit, value in usage(binary, candidate, workload).items():
                        seen.setdefault((label, unit), []).append(value)
            for label, _, _ in series:
                for unit in FIELDS:
                    values = seen[(label, unit)]
                    lo, hi = interval(values)
                    f.write(f"{label}\t{workload}\t{unit}\t{WORKERS}\t{FLAVOUR}\t{statistics.median(values):.6g}\t{lo:.6g}"
                            f"\t{hi:.6g}\t{min(values):.6g}\t{max(values):.6g}\t{len(values)}\n")
            f.flush()


if __name__ == "__main__":
    main()
