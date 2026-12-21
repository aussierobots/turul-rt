#!/usr/bin/env python3
"""The cost of a message between two tasks on each runtime, by channel, placement, pairs and workers.

`messages.py OUTPUT.tsv LABEL=BINARY:SERIES[@CANDIDATE[+DRIVER]] ...`, as `integration_check.py` takes them, with an
optional driver for TURUL_RT_NATIVE_DRIVER. `together` placement is run only for the labels in `PLACING` (by default
`owned,owned-lending`): the other runtimes take no notice of a placement.

Each cell is `RUNS` independent processes for every series, one of each in turn with the order rotating, so that a drift in
the machine reaches every series alike. A process is reduced to the median of its samples; the file records the median of
those, a 95% bootstrap interval of it (10,000 resamples, fixed seed) and, from the process's resource usage, its
processor time and context switches for each message. The processor time includes starting the process and the warm-up.
"""
import os
import random
import statistics
import subprocess
import sys

RUNS = int(os.environ.get("RUNS", "7"))
SECONDS = os.environ.get("MSG_SECONDS", "0.5")
LINKS = os.environ.get("LINKS", "slot,async-channel,tokio").split(",")
PAIRS = [int(p) for p in os.environ.get("PAIRS", "1,64").split(",")]
WORKERS = [int(w) for w in os.environ.get("WORKERS", "1,4,12").split(",")]
PLACING = os.environ.get("PLACING", "owned,owned-lending").split(",")
COLUMNS = ["workers", "link", "placement", "pairs", "series", "runs", "seconds", "ns_per_message", "low", "high",
           "moves_per_message", "wake_ups_per_message", "cpu_ns_per_message", "voluntary_switches_per_message",
           "involuntary_switches_per_message"]


def interval(medians):
    """A 95% bootstrap interval of the median of the process medians."""
    rng = random.Random(1)
    resampled = sorted(statistics.median(rng.choices(medians, k=len(medians))) for _ in range(10_000))
    return resampled[249], resampled[9_749]


def process(binary, series, link, placement, pairs, workers):
    """One process's medians, and its resource usage shared over its messages."""
    series, _, candidate = series.partition("@")
    candidate, _, driver = candidate.partition("+")
    env = {**os.environ, "MSG_SECONDS": SECONDS,
           **({"TURUL_RT_NATIVE_CANDIDATE": candidate} if candidate else {}),
           **({"TURUL_RT_NATIVE_DRIVER": driver} if driver else {})}
    child = subprocess.Popen([binary, f"msg/{series}/{link}/{placement}/{pairs}", "mt", str(workers)],
                             stdout=subprocess.PIPE, text=True, env=env)
    out = child.stdout.read()
    _, status, usage = os.wait4(child.pid, 0)
    child.returncode = os.waitstatus_to_exitcode(status)
    if child.returncode != 0:
        sys.exit(f"{binary} msg/{series}/{link}/{placement}/{pairs} ended with {child.returncode}")
    values = {}
    for parts in (line.split("\t") for line in out.splitlines()):
        if len(parts) == 4:
            values.setdefault(parts[2], []).append(float(parts[3]))
    messages = values["messages"][0]
    result = {unit: statistics.median(samples) for unit, samples in values.items() if unit != "messages"}
    result["cpu_ns_per_message"] = (usage.ru_utime + usage.ru_stime) * 1e9 / messages
    result["voluntary_switches_per_message"] = usage.ru_nvcsw / messages
    result["involuntary_switches_per_message"] = usage.ru_nivcsw / messages
    return result


def main():
    target = sys.argv[1]
    series = []
    for arg in sys.argv[2:]:
        label, rest = arg.split("=", 1)
        binary, name = rest.rsplit(":", 1)
        series.append((label, binary, name))
    rows = []
    for workers in WORKERS:
        for link in LINKS:
            for pairs in PAIRS:
                # The `tokio` link exists only in the plain-tokio harness, whose series is named `tokio`.
                linked = [s for s in series if link != "tokio" or s[2] == "tokio"]
                cells = [("spread", linked), ("together", [s for s in linked if s[0] in PLACING])]
                for placement, measured in cells:
                    if not measured:
                        continue
                    results = {label: [] for label, _, _ in measured}
                    for run in range(RUNS):
                        for offset in range(len(measured)):
                            label, binary, name = measured[(run + offset) % len(measured)]
                            results[label].append(process(binary, name, link, placement, pairs, workers))
                    for label, _, _ in measured:
                        def column(unit):
                            found = [r[unit] for r in results[label] if unit in r]
                            return f"{statistics.median(found):.4g}" if found else ""

                        low, high = interval([r["ns_per_message"] for r in results[label]])
                        rows.append([workers, link, placement, pairs, label, RUNS, SECONDS, column("ns_per_message"),
                                     f"{low:.4g}", f"{high:.4g}", column("moves_per_message"),
                                     column("wake_ups_per_message"), column("cpu_ns_per_message"),
                                     column("voluntary_switches_per_message"),
                                     column("involuntary_switches_per_message")])
                    print(f"workers={workers} link={link} pairs={pairs} {placement} done", file=sys.stderr)
    with open(target, "w") as out:
        out.write("\t".join(COLUMNS) + "\n")
        for row in rows:
            out.write("\t".join(str(value) for value in row) + "\n")


if __name__ == "__main__":
    main()
