#!/usr/bin/env python3
"""Spawn and join cost at one to eight producers, for each series, in one session.

Usage: producer_scaling.py OUTPUT.tsv LABEL=BINARY:SERIES ... (the same arguments as `integration_check.py`; see it for how
to build the binaries). The sites are one task on a worker (`inside`, one producer) and that many tasks on workers spawning at
once (`producers2`, `producers4`, `producers8`), at six workers, for a trivial task. Each cell is `RUNS` independent processes
of 1.5 seconds for every series, one process of each series in turn with the order rotating each round, so a drift in the machine reaches every series alike. A
process is reduced to the median of its batches, then the file records the median of those, a 95% bootstrap interval of it and
the smallest and largest process median.

`PER_PRODUCER` (a comma-separated list) sets the tasks each producer spawns in a round instead of dividing 1,000 among them, and
`SITES` (a comma-separated list of site names) limits the sites: `SITES=producers4 PER_PRODUCER=64,128,250,256,257,512,1024` sweeps
the size of a producer's burst at four producers. Tokio's local queue holds 256 tasks and the newest spawn waits in a slot outside it, so a
producer that spawns more than 257 tasks without a steal overflows the queue.

The variants of the Turul layer that price its parts (the executor behind a mutex, behind a shared count, borrowed; the task
wrapper without the handle's count, without installing the handle, without catching panics; extra calls through the backend
object) are built by `build_variants.py`.
"""
import os
import statistics
import sys

from integration_check import RUNS, SECONDS, interval, process_median

SITES = [("inside", 1), ("producers2", 2), ("producers4", 4), ("producers8", 8)]
if "SITES" in os.environ:
    SITES = [site for site in SITES if site[0] in os.environ["SITES"].split(",")]
PER_PRODUCER = [int(count) for count in os.environ["PER_PRODUCER"].split(",")] if "PER_PRODUCER" in os.environ else [None]


def main():
    target = sys.argv[1]
    series = []
    for arg in sys.argv[2:]:
        label, rest = arg.split("=", 1)
        binary, name = rest.rsplit(":", 1)
        series.append((label, binary, name))
    rows = []
    for site, producers in SITES:
        for per in PER_PRODUCER:
            tasks = per * producers if per else None
            medians = {label: [] for label, _, _ in series}
            for run in range(RUNS):
                # The order rotates each round, so a series is not always first or last.
                for label, binary, name in series[run % len(series):] + series[: run % len(series)]:
                    medians[label].append(process_median(binary, name, site, "trivial", 6, tasks))
            for label, _, _ in series:
                ms = medians[label]
                lo, hi = interval(ms)
                rows.append((label, producers, per or 1000 // producers, statistics.median(ms), lo, hi, min(ms), max(ms), len(ms)))
    with open(target, "w") as f:
        f.write("series\tproducers\ttasks_per_producer\tmedian_ns\tci_lo_ns\tci_hi_ns\tmin_ns\tmax_ns\truns\tseconds\n")
        for label, producers, per, med, lo, hi, least, most, n in rows:
            f.write(f"{label}\t{producers}\t{per}\t{med:.0f}\t{lo:.0f}\t{hi:.0f}\t{least:.0f}\t{most:.0f}\t{n}\t{SECONDS}\n")
            print(f"{label:26s}{producers:2d} producers x {per:5d} {med:6.0f}  CI {lo:.0f}-{hi:.0f}  processes {least:.0f}-{most:.0f}")


if __name__ == "__main__":
    main()
