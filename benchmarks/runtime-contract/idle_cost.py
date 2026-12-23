#!/usr/bin/env python3
"""What a runtime costs when it has little to do.

`idle_cost.py OUTPUT.tsv LABEL=BINARY[@CANDIDATE] ...`. Each process runs one of the harness's `idle`, `sparse` and
`timers` workloads on four workers, and its CPU time and context switches are read from the operating system when it has ended.
The median, lowest and highest over `RUNS` processes are recorded, the series taken in turn and the order rotating.
"""
import os
import statistics
import subprocess
import sys

import native_settings

RUNS = int(os.environ.get("RUNS", "5"))
WORKERS = os.environ.get("WORKERS", "4")
WORKLOADS = ("idle", "sparse", "timers")
UNITS = ("cpu_ms", "voluntary_switches", "involuntary_switches")


def process(binary, candidate, workload):
    env = dict(os.environ)
    env.pop("TURUL_RT_NATIVE_CANDIDATE", None)
    env = native_settings.environment(candidate, env)
    child = subprocess.Popen([binary, workload, "mt", WORKERS], env=env, stdout=subprocess.DEVNULL)
    _, status, usage = os.wait4(child.pid, 0)
    child.returncode = os.waitstatus_to_exitcode(status)
    if child.returncode != 0:
        sys.exit(f"{binary} {workload} {candidate} ended with {child.returncode}")
    return ((usage.ru_utime + usage.ru_stime) * 1e3, usage.ru_nvcsw, usage.ru_nivcsw)


def main():
    target = sys.argv[1]
    series = []
    for arg in sys.argv[2:]:
        label, rest = arg.split("=", 1)
        binary, _, candidate = rest.partition("@")
        series.append((label, binary, candidate))
    rows = []
    for workload in WORKLOADS:
        results = [[] for _ in series]
        for run in range(RUNS):
            for offset in range(len(series)):
                at = (run + offset) % len(series)
                _, binary, candidate = series[at]
                results[at].append(process(binary, candidate, workload))
        for (label, _, _), runs in zip(series, results):
            for unit, found in zip(UNITS, zip(*runs)):
                rows.append([workload, label, unit, f"{statistics.median(found):.4g}", f"{min(found):.4g}",
                             f"{max(found):.4g}", RUNS])
        print(f"{workload} done", file=sys.stderr)
    with open(target, "w") as out:
        out.write("workload\tseries\tunit\tmedian\tlow\thigh\truns\n")
        for row in rows:
            out.write("\t".join(str(value) for value in row) + "\n")


if __name__ == "__main__":
    main()
