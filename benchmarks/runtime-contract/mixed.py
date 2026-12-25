#!/usr/bin/env python3
"""Latency by kind of request while long computations and cancellations run, with what the server cost and held.

`mixed.py OUTPUT.tsv LOAD_BINARY LABEL=BINARY[@CANDIDATE[+DRIVER[+TURN[+YIELDED[+FRESH_FIRST]]]]] ...`. `MIXES` lists
`<requests a second>:<heavy microseconds>,<heavy per thousand>,<cancellable per thousand>[,<computing per thousand>[,<stride>]]`,
separated by spaces. A server may also be `tokio+EVENT_INTERVAL[+GLOBAL_QUEUE_INTERVAL]`. Each
round starts a `serve/mixed` server of `WORKERS` workers, measures its processor time while idle, offers the load over
`CONNECTIONS` connections for `LOAD_SECONDS`, and writes the percentiles the load reports with the server's processor
time, context switches, hardware counts (as `serve_scaling.py` takes them) and peak resident memory. `SERVER_CPUS`,
`LOAD_CPUS` and `WORKER_CPUS` place the two as in `serve_scaling.py` (Linux). The labels take turns at going first, so that each sees the same conditions.

Processor time a request is mostly the computing the requests ask for, so it does not show what a runtime costs. A
percentile rests on few requests where a kind is rare: of some 160 cancels, the 99.9th is the slowest. A kind the mix
does not send has no figure.

A server built with the harness's `counters` feature also reports, over its whole life and by requests sent, how often
a connection was served by another thread than the time before, how often a worker took another's task, and the
wake-ups it issued. Counting costs something, so such a build is not the one whose latency is compared.
"""
import os
import statistics
import subprocess
import sys
import time

from serve_scaling import LINUX, Counters, native_environment, pin_workers, pinned, thread_ns

RUNS = int(os.environ.get("RUNS", "3"))
SECONDS = int(os.environ.get("LOAD_SECONDS", "8"))
CONNECTIONS = int(os.environ.get("CONNECTIONS", "100"))
WORKERS = os.environ.get("WORKERS", "4")
IDLE_SECONDS = float(os.environ.get("IDLE_SECONDS", "5"))
MIXES = os.environ.get("MIXES", "20000:10000,5,1 20000:10000,15,1").split()
KINDS = ["short", "control", "cancel", "heavy", "client_late"]
LATENCIES = [f"{kind}_{percentile}_us" for kind in KINDS for percentile in ("p50", "p99", "p999")]
COLUMNS = ["mix", "series", "run", "sent", *LATENCIES, "cpu_us_per_request", "idle_cpu_us_per_s", "peak_rss_kib",
           "switches_per_request", "kinstructions", "kcycles", "cache_misses", "migrations", "moves_per_request",
          "stolen_per_request", "wake_ups_per_request"]


def round_of(load_binary, binary, chosen, mix):
    rate, shape = mix.split(":")
    env = native_environment(chosen)
    server = subprocess.Popen(pinned("SERVER_CPUS", [binary, "serve/mixed", "mt", WORKERS]), stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
    port = int(server.stdout.readline())
    pin_workers(server.pid, int(WORKERS))
    time.sleep(1)
    before = sum(thread_ns(server.pid).values())
    time.sleep(IDLE_SECONDS)
    idle = (sum(thread_ns(server.pid).values()) - before) / 1e3 / IDLE_SECONDS
    spec = f"load/{port}/{rate}/{CONNECTIONS}/{SECONDS}/{shape}"
    counting = Counters(server.pid)
    out = subprocess.run(pinned("LOAD_CPUS", [load_binary, spec, "mt", "1"]), capture_output=True, text=True, check=True,
                         timeout=SECONDS + 60).stdout
    figures = {p[1]: float(p[2]) for p in (line.split("\t") for line in out.splitlines()) if len(p) == 3}
    instructions, cycles, _, misses, migrations = counting.read()
    server.stdin.close()
    report = [line.split("\t") for line in server.stderr.read().splitlines()]
    _, status, usage = os.wait4(server.pid, 0)
    server.returncode = os.waitstatus_to_exitcode(status)
    if server.returncode != 0:
        sys.exit(f"the server ended with {server.returncode}")
    moved = [int(line[3]) for line in report if line[0] == "placement"]
    counted = {line[1]: int(line[2]) for line in report if line[0] == "count"}

    def each(total):
        return "" if total is None else f"{total / figures['sent']:.4f}"

    cpu = (usage.ru_utime + usage.ru_stime) * 1e6 / figures["sent"]
    return {
        "sent": f"{figures['sent']:.0f}",
        **{name: f"{figures[name]:.0f}" if name in figures else "" for name in LATENCIES},
        "cpu_us_per_request": f"{cpu:.2f}",
        "idle_cpu_us_per_s": f"{idle:.0f}",
        # Kibibytes on Linux, bytes on macOS.
        "peak_rss_kib": f"{usage.ru_maxrss / (1 if LINUX else 1024):.0f}",
        "switches_per_request": f"{(usage.ru_nvcsw + usage.ru_nivcsw) / figures['sent']:.3f}",
        "kinstructions": f"{instructions / figures['sent'] / 1e3:.1f}",
        "kcycles": f"{cycles / figures['sent'] / 1e3:.1f}",
        "cache_misses": "" if misses is None else f"{misses / figures['sent']:.2f}",
        "migrations": "" if migrations is None else f"{migrations / figures['sent']:.5f}",
        "moves_per_request": each(sum(moved) if moved else None),
        "stolen_per_request": each(counted.get("stolen")),
        "wake_ups_per_request": each(counted.get("wake_ups")),
    }


def main():
    target, load_binary = sys.argv[1], sys.argv[2]
    series = []
    for arg in sys.argv[3:]:
        label, rest = arg.split("=", 1)
        binary, _, chosen = rest.partition("@")
        series.append((label, binary, chosen))
    rows = []
    with open(target, "w") as out:
        out.write("\t".join(COLUMNS) + "\n")
        for mix in MIXES:
            for run in range(RUNS):
                turn = run % len(series)
                for label, binary, chosen in series[turn:] + series[:turn]:
                    row = {"mix": mix, "series": label, "run": str(run),
                           **round_of(load_binary, binary, chosen, mix)}
                    rows.append(row)
                    out.write("\t".join(row[column] for column in COLUMNS) + "\n")
                    out.flush()
    for mix in MIXES:
        for label, *_ in series:
            of = [row for row in rows if row["mix"] == mix and row["series"] == label]
            median = {name: statistics.median(float(row[name]) for row in of)
                      for name in COLUMNS[4:] if "p50" not in name and all(row[name] for row in of)}
            print(mix, label, " ".join(f"{name}={value:g}" for name, value in median.items()))


if __name__ == "__main__":
    main()
