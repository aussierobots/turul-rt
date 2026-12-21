#!/usr/bin/env python3
"""What a message or a frame costs on each runtime, and what its scheduler did for each.

`scheduler_counts.py OUTPUT.tsv LABEL=TIMED:SERIES[@CANDIDATE][:COUNTED] ...`. TIMED is a harness binary whose figures are times;
COUNTED, if given, is a build with the `counters` feature, run separately so that counting does not slow what is timed.
Every unit a run prints is recorded: the median over `RUNS` processes of the median over each process's samples, with
the smallest and largest process. Series are taken in turn, one process of each, the order rotating.

Cells are `CELLS`, a comma separated list of `workers/link/placement/pairs`.
"""
import os
import statistics
import sys

import messages

RUNS = int(os.environ.get("RUNS", "7"))
CELLS = os.environ.get(
    "CELLS", "1/slot/spread/1,4/slot/spread/1,4/slot/beside3/1,4/slot/spread/64,4/slot/beside3/64").split(",")
OWNED = ("owned", "owned-lending")
TIMED = ("ns_per_message", "frames_per_take", "moves_per_message", "cpu_ns_per_message")
COLUMNS = ["workers", "link", "placement", "pairs", "series", "build", "unit", "median", "low", "high", "runs"]


def main():
    target = sys.argv[1]
    series = []
    for arg in sys.argv[2:]:
        label, rest = arg.split("=", 1)
        timed, name, *counted = rest.split(":")
        series.append((label, "timed", timed, name))
        if counted:
            series.append((label, "counted", counted[0], name))
    rows = []
    for cell in CELLS:
        workers, spec = cell.split("/", 1)
        link, placement, pairs = spec.split("/")
        # A task with an owner waits for it however long it is held, so those schedulers cannot run beside held workers.
        measured = [s for s in series if not (placement.startswith("beside") and s[3].split("@")[-1] in OWNED)]
        results = [[] for _ in measured]
        for run in range(RUNS):
            for offset in range(len(measured)):
                at = (run + offset) % len(measured)
                _, _, binary, name = measured[at]
                results[at].append(messages.process(binary, name, link, placement, pairs, workers))
        for (label, build, _, _), runs in zip(measured, results):
            for unit in runs[0]:
                if unit.endswith("_switches_per_message") or unit == "cpu_ns_per_message" and build == "counted":
                    continue
                # Times and what a task saw come from the timed build; what the scheduler did from the counted one.
                if (unit in TIMED) != (build == "timed"):
                    continue
                found = [r[unit] for r in runs]
                rows.append([workers, link, placement, pairs, label, build, unit, f"{statistics.median(found):.4g}",
                             f"{min(found):.4g}", f"{max(found):.4g}", RUNS])
        print(f"{cell} done", file=sys.stderr)
    with open(target, "w") as out:
        out.write("\t".join(COLUMNS) + "\n")
        for row in rows:
            out.write("\t".join(str(value) for value in row) + "\n")


if __name__ == "__main__":
    main()
