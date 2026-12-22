#!/usr/bin/env python3
"""Latency at the same offered load on every runtime.

`serve_load.py OUTPUT.tsv LOAD_BINARY LABEL=BINARY:SERIES[@CANDIDATE[+DRIVER]] ...`. LOAD_BINARY is a harness build,
used for `load/` only. The offered rate is `load * WORKERS / mean service time`, the same for every series, for each load
in `LOADS`; `RATES`, a list of requests a second, replaces those, and `closed` in it keeps every connection with one
request outstanding, from `CLIENT_WORKERS` threads of the load binary. Each cell is `RUNS` rounds with one fresh server of every series in turn, the order rotating. The file records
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
RATES = os.environ.get("RATES")
CLIENT_WORKERS = int(os.environ.get("CLIENT_WORKERS", "8"))
# Seconds of computing a request asks for on average: 94% 20 us, 5% 1 ms, 1% 1 us.
MEAN_SERVICE = 0.94 * 20e-6 + 0.05 * 1e-3 + 0.01 * 1e-6
FIGURES = ["short_p50_us", "short_p99_us", "short_p999_us", "control_p50_us", "control_p99_us",
           "heavy_p50_us", "heavy_p99_us",
           "client_late_p50_us", "client_late_p99_us", "rps"]
COLUMNS = ["load", "offered_per_s", "workers", "connections", "series", "runs", "seconds", *FIGURES, "short_p99_low",
           "short_p99_high", "server_cpu_us_per_request", "server_switches_per_request"]


def round_of(load_binary, binary, series, rate):
    series, _, candidate = series.partition("@")
    candidate, _, driver = candidate.partition("+")
    env = {**os.environ, **({"TURUL_RT_NATIVE_CANDIDATE": candidate} if candidate else {}),
           **({"TURUL_RT_NATIVE_DRIVER": driver} if driver else {})}
    server = subprocess.Popen([binary, f"serve/{series}", "mt", str(WORKERS)], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True, env=env)
    try:
        port = int(server.stdout.readline())
        if rate is None:
            command = [load_binary, f"closed/{port}/{CONNECTIONS}/{SECONDS}", "mt", str(CLIENT_WORKERS)]
        else:
            command = [load_binary, f"load/{port}/{rate:.0f}/{CONNECTIONS}/{SECONDS}", "mt"]
        client = subprocess.run(command, capture_output=True, text=True, timeout=SECONDS + 60)
        if client.returncode != 0:
            sys.exit(f"the load on {series} at {rate or 'saturation'} ended with {client.returncode}: {client.stderr}")
        out = client.stdout
    finally:
        server.stdin.close()
        _, status, usage = os.wait4(server.pid, 0)
        server.returncode = os.waitstatus_to_exitcode(status)
    result = {parts[1]: float(parts[2]) for parts in (line.split("\t") for line in out.splitlines()) if len(parts) == 3}
    result["server_cpu_us_per_request"] = (usage.ru_utime + usage.ru_stime) * 1e6 / result["sent"]
    result["server_switches_per_request"] = (usage.ru_nvcsw + usage.ru_nivcsw) / result["sent"]
    return result


def main():
    target, load_binary = sys.argv[1], sys.argv[2]
    series = []
    for arg in sys.argv[3:]:
        label, rest = arg.split("=", 1)
        binary, name = rest.rsplit(":", 1)
        series.append((label, binary, name))
    rows, each_run = [], []
    if RATES:
        offered = [("-", None if rate == "closed" else float(rate)) for rate in RATES.split(",")]
    else:
        offered = [(load, load * WORKERS / MEAN_SERVICE) for load in LOADS]
    for load, rate in offered:
        results = {label: [] for label, _, _ in series}
        for run in range(RUNS):
            for offset in range(len(series)):
                label, binary, name = series[(run + offset) % len(series)]
                result = round_of(load_binary, binary, name, rate)
                results[label].append(result)
                each_run.append(["closed" if rate is None else f"{rate:.0f}", label, run, f"{result.get('rps', 0):.0f}",
                                 f"{result['short_p99_us']:.0f}", f"{result['server_cpu_us_per_request']:.2f}",
                                 f"{result['server_switches_per_request']:.4f}"])
        for label, _, _ in series:
            def median(figure):
                values = [r[figure] for r in results[label] if figure in r]
                return f"{statistics.median(values):.4g}" if values else "-"

            tails = [r["short_p99_us"] for r in results[label]]
            rows.append([load, "closed" if rate is None else f"{rate:.0f}", WORKERS, CONNECTIONS, label, RUNS, SECONDS, *map(median, FIGURES),
                         f"{min(tails):.4g}", f"{max(tails):.4g}", median("server_cpu_us_per_request"),
                         median("server_switches_per_request")])
        print(f"{'saturation' if rate is None else f'{rate:.0f} a second'} done", file=sys.stderr)
    with open(target, "w") as out:
        out.write("\t".join(COLUMNS) + "\n")
        for row in rows:
            out.write("\t".join(str(value) for value in row) + "\n")
    with open(target.removesuffix(".tsv") + "-runs.tsv", "w") as out:
        out.write("offered_per_s\tseries\trun\trps\tshort_p99_us\tserver_cpu_us_per_request\tserver_switches_per_request\n")
        for row in each_run:
            out.write("\t".join(str(value) for value in row) + "\n")


if __name__ == "__main__":
    main()
