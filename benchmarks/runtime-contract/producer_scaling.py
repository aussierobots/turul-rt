#!/usr/bin/env python3
"""Spawn and join cost at one to eight producers, for variants of the Turul layer on the first-party executor.

Usage: producer_scaling.py <variant>=<binary> ... ; the result is `producer-scaling.tsv` (the file `producer-ablation.tsv` was made
the same way, with three binaries: the slot mutex and the executor count, the count alone, and neither). The first variant also supplies the series that do not depend on the
variant (`reclaimable-local`, the executor alone, and `executor`, `async-executor` used directly). Each cell is `RUNS`
independent processes of 1.5 seconds at six workers, reduced to a median a process, then to the median of those, a 95%
bootstrap interval of it and the smallest and largest process median. The sites are one task on a worker (`inside`) and
that many tasks on workers spawning at once (`producersN`).
"""
import os
import statistics
import subprocess
import sys

from integration_check import interval

RUNS = int(os.environ.get("RUNS", "7"))
SITES = [("inside", 1), ("producers2", 2), ("producers4", 4), ("producers8", 8)]


def measure(binary, series, site):
    medians = []
    for _ in range(RUNS):
        out = subprocess.run([binary, f"sched/{series}/{site}/immediate/trivial", "mt", "6"], capture_output=True, text=True,
                             env={**os.environ, "SPAWN_SECONDS": "1.5"}, check=True).stdout
        batches = [float(p[3]) for p in (line.split("\t") for line in out.splitlines()) if len(p) == 4 and p[2] == "ns_per_task"]
        medians.append(statistics.median(batches))
    lo, hi = interval(medians)
    return statistics.median(medians), lo, hi, min(medians), max(medians), len(medians)


def main():
    variants = [arg.split("=", 1) for arg in sys.argv[1:]]
    here = os.path.dirname(os.path.abspath(__file__))
    rows = []
    for site, producers in SITES:
        for label, binary in variants:
            rows.append((label, "turul", producers, *measure(binary, "turul", site)))
        first = variants[0][1]
        for series in ("reclaimable-local", "executor"):
            rows.append(("-", series, producers, *measure(first, series, site)))
    with open(os.path.join(here, "producer-scaling.tsv"), "w") as f:
        f.write("variant\tseries\tproducers\tmedian_ns\tci_lo_ns\tci_hi_ns\tmin_ns\tmax_ns\truns\n")
        for label, series, producers, med, lo, hi, least, most, n in rows:
            f.write(f"{label}\t{series}\t{producers}\t{med:.0f}\t{lo:.0f}\t{hi:.0f}\t{least:.0f}\t{most:.0f}\t{n}\n")
            print(f"{label:10s}{series:19s}{producers:2d} producers {med:6.0f}  CI {lo:.0f}-{hi:.0f}  processes {least:.0f}-{most:.0f}")


if __name__ == "__main__":
    main()
