#!/usr/bin/env python3
"""Latency at the same offered load on every runtime.

`serve_load.py OUTPUT.tsv LOAD_BINARY LABEL=BINARY:SERIES[@CANDIDATE[+DRIVER]] ...`. LOAD_BINARY is a harness build,
used for `load/` only. The offered rate is `load * WORKERS / mean service time`, the same for every series, for each load
in `LOADS`. Each cell is `RUNS` rounds with one fresh server of every series in turn, the order rotating. The file records
the median over the rounds of each figure, the smallest and largest of the short p99, and the server's processor time
for each request sent, warm-up included, which also includes its start.
"""
import os
import statistics
import subprocess
import sys

RUNS = int(os.environ.get("RUNS", "5"))
SECONDS = int(os.environ.get("LOAD_SECONDS", "5"))
WORKERS = int(os.environ.get("WORKERS", "4"))
# Enough connections that few requests wait behind a slow one on their own connection.
CONNECTIONS = int(os.environ.get("CONNECTIONS", "1024"))
LOADS = [float(load) for load in os.environ.get("LOADS", "0.3,0.6,0.8").split(",")]
# Seconds of computing a request asks for on average: 94% 20 us, 5% 1 ms, 1% 1 us.
MEAN_SERVICE = 0.94 * 20e-6 + 0.05 * 1e-3 + 0.01 * 1e-6
FIGURES = ["short_p50_us", "short_p99_us", "short_p999_us", "control_p50_us", "control_p99_us",
           "heavy_p50_us", "heavy_p99_us",
           "client_late_p50_us", "client_late_p99_us"]
COLUMNS = ["load", "offered_per_s", "workers", "connections", "series", "runs", "seconds", *FIGURES, "short_p99_low",
           "short_p99_high", "server_cpu_us_per_request"]


def round_of(load_binary, binary, series, rate):
    series, _, candidate = series.partition("@")
    candidate, _, driver = candidate.partition("+")
    env = {**os.environ, **({"TURUL_RT_NATIVE_CANDIDATE": candidate} if candidate else {}),
           **({"TURUL_RT_NATIVE_DRIVER": driver} if driver else {})}
    server = subprocess.Popen([binary, f"serve/{series}", "mt", str(WORKERS)], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True, env=env)
    try:
        port = int(server.stdout.readline())
        client = subprocess.run([load_binary, f"load/{port}/{rate:.0f}/{CONNECTIONS}/{SECONDS}", "mt"],
                                capture_output=True, text=True, timeout=SECONDS + 60)
        if client.returncode != 0:
            sys.exit(f"the load on {series} at {rate:.0f} a second ended with {client.returncode}: {client.stderr}")
        out = client.stdout
    finally:
        server.stdin.close()
        _, status, usage = os.wait4(server.pid, 0)
        server.returncode = os.waitstatus_to_exitcode(status)
    result = {parts[1]: float(parts[2]) for parts in (line.split("\t") for line in out.splitlines()) if len(parts) == 3}
    result["server_cpu_us_per_request"] = (usage.ru_utime + usage.ru_stime) * 1e6 / result["sent"]
    return result


def main():
    target, load_binary = sys.argv[1], sys.argv[2]
    series = []
    for arg in sys.argv[3:]:
        label, rest = arg.split("=", 1)
        binary, name = rest.rsplit(":", 1)
        series.append((label, binary, name))
    rows = []
    for load in LOADS:
        rate = load * WORKERS / MEAN_SERVICE
        results = {label: [] for label, _, _ in series}
        for run in range(RUNS):
            for offset in range(len(series)):
                label, binary, name = series[(run + offset) % len(series)]
                results[label].append(round_of(load_binary, binary, name, rate))
        for label, _, _ in series:
            def median(figure):
                return f"{statistics.median(r[figure] for r in results[label]):.4g}"

            tails = [r["short_p99_us"] for r in results[label]]
            rows.append([load, f"{rate:.0f}", WORKERS, CONNECTIONS, label, RUNS, SECONDS, *map(median, FIGURES),
                         f"{min(tails):.4g}", f"{max(tails):.4g}", median("server_cpu_us_per_request")])
        print(f"load {load} done", file=sys.stderr)
    with open(target, "w") as out:
        out.write("\t".join(COLUMNS) + "\n")
        for row in rows:
            out.write("\t".join(str(value) for value in row) + "\n")


if __name__ == "__main__":
    main()
