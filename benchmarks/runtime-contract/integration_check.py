#!/usr/bin/env python3
"""A short check of the Turul layer on the reclaimable executor.

Apply `benchmarks/executor/native-backend.patch` to a scratch checkout, build the harness with
`--no-default-features --features native`, and pass the binary: `integration_check.py <binary>`. Each cell is five
independent processes of 1.5 seconds; the file records the median, minimum and maximum. The series are `turul` (the backend,
now on the reclaimable executor), `executor` (`async-executor` used directly) and `reclaimable-local` (the executor
alone with per-worker queues).
"""
import collections
import os
import statistics
import subprocess
import sys

RUNS = int(os.environ.get("RUNS", "5"))
CELLS = [(6, site, "trivial") for site in ("outside", "inside", "producers4")] + [(12, "inside", "yields"), (12, "inside", "pingpong")]
SERIES = ["turul", "executor", "reclaimable-local"]


def main():
    binary = sys.argv[1]
    here = os.path.dirname(os.path.abspath(__file__))
    rows = []
    for workers, site, shape in CELLS:
        for series in SERIES:
            values = []
            for _ in range(RUNS):
                out = subprocess.run([binary, f"sched/{series}/{site}/immediate/{shape}", "mt", str(workers)], capture_output=True, text=True,
                                     env={**os.environ, "SPAWN_SECONDS": "1.5"}, check=True).stdout
                for line in out.splitlines():
                    parts = line.split("\t")
                    if len(parts) == 4 and parts[2] == "ns_per_task":
                        values.append(float(parts[3]))
            rows.append((series, workers, f"{site}/{shape}", statistics.median(values), min(values), max(values), len(values)))
    with open(os.path.join(here, "integration-check.tsv"), "w") as f:
        f.write("series\tworkers\tworkload\tmedian_ns\tmin_ns\tmax_ns\truns\n")
        for series, workers, workload, med, lo, hi, n in rows:
            f.write(f"{series}\t{workers}\t{workload}\t{med:.0f}\t{lo:.0f}\t{hi:.0f}\t{n}\n")
            print(f"{series:20s}{workers:3d} {workload:22s}{med:7.0f} ({lo:.0f}-{hi:.0f})")


if __name__ == "__main__":
    main()
