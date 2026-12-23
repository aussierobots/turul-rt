#!/usr/bin/env python3
"""How a server's cost and throughput change with its workers, and with several one-worker servers in its place.

`serve_scaling.py OUTPUT.tsv LOAD_BINARY LABEL=BINARY:SERIES[@CANDIDATE[+DRIVER[+TURN[+YIELDED]]]] ...`. `SHAPES` lists
`<processes>x<workers>`. A server may also be `tokio+EVENT_INTERVAL[+GLOBAL_QUEUE_INTERVAL]`. The load is the same for every shape and series: `CLIENTS` load processes that share
`CONNECTIONS` and, for a number in `RATES`, the offered requests a second; `closed` keeps one request outstanding on every
connection. Client `i` connects to server `i modulo processes`. One line is written for each round, with the server
processes added together; the worst client's p99; the processor time of each busy server thread over an interval inside
the run; and, for `echo-counted`, what each thread served and how often a connection moved to it (macOS only).
"""
import ctypes
import ctypes.util
import os
import statistics
import subprocess
import sys
import time
import native_settings

RUNS = int(os.environ.get("RUNS", "3"))
SECONDS = int(os.environ.get("LOAD_SECONDS", "4"))
CONNECTIONS = int(os.environ.get("CONNECTIONS", "1000"))
CLIENTS = int(os.environ.get("CLIENTS", "4"))
CLIENT_WORKERS = int(os.environ.get("CLIENT_WORKERS", "8"))
SHAPES = [tuple(map(int, shape.split("x"))) for shape in os.environ.get("SHAPES", "1x1,1x2,1x3,1x4,4x1").split(",")]
RATES = os.environ.get("RATES", "closed,75000").split(",")
COLUMNS = ["load", "series", "shape", "run", "rps", "p99_us", "user_us", "system_us", "kinstructions", "kcycles",
           "pcycle_share", "switches", "cores", "thread_ms", "placement"]


class ThreadInfo(ctypes.Structure):
    _fields_ = [
        ("user_ns", ctypes.c_uint64), ("system_ns", ctypes.c_uint64),
        ("cpu_usage", ctypes.c_int32), ("policy", ctypes.c_int32), ("run_state", ctypes.c_int32),
        ("flags", ctypes.c_int32), ("sleep_time", ctypes.c_int32), ("current_priority", ctypes.c_int32),
        ("priority", ctypes.c_int32), ("max_priority", ctypes.c_int32), ("name", ctypes.c_char * 64),
    ]


LIBPROC = ctypes.CDLL(ctypes.util.find_library("proc"), use_errno=True)
LIBPROC.proc_pidinfo.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_uint64, ctypes.c_void_p, ctypes.c_int]
LIBPROC.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]


def thread_ns(pid):
    """Processor nanoseconds of each thread, by thread identifier."""
    ids = (ctypes.c_uint64 * 512)()
    used = LIBPROC.proc_pidinfo(pid, 6, 0, ctypes.byref(ids), ctypes.sizeof(ids))
    threads = {}
    for tid in ids[: max(used, 0) // 8]:
        info = ThreadInfo()
        if LIBPROC.proc_pidinfo(pid, 5, tid, ctypes.byref(info), ctypes.sizeof(info)) == ctypes.sizeof(info):
            threads[(pid, tid)] = info.user_ns + info.system_ns
    return threads


def counters(pid):
    """Instructions, cycles and performance-level cycles so far (`rusage_info_v6`)."""
    buffer = (ctypes.c_uint64 * 64)()
    if LIBPROC.proc_pid_rusage(pid, 6, ctypes.byref(buffer)) != 0:
        sys.exit(f"no resource usage for {pid}: errno {ctypes.get_errno()}")
    # Two words of identifier precede the counts.
    return buffer[2 + 29], buffer[2 + 30], buffer[2 + 39]


def native_environment(chosen):
    """The environment of a server told `CANDIDATE[+DRIVER[+TURN[+YIELDED]]]`, or for Turul on Tokio built with its
    `tuning` feature `tokio+EVENT_INTERVAL[+GLOBAL_QUEUE_INTERVAL[+EAGER_DRIVER_HANDOFF[+DISABLE_LIFO_SLOT]]]`; an
    empty part leaves its setting as `native_settings` or, for Tokio, the runtime has it."""
    prefix, names, parts = "TURUL_RT_NATIVE_", ["CANDIDATE", "DRIVER", "TURN", "YIELDED"], chosen.split("+")
    base = os.environ
    if parts[0] == "tokio":
        prefix, names, parts = "TURUL_RT_TOKIO_", ["EVENT_INTERVAL", "GLOBAL_QUEUE_INTERVAL", "EAGER_DRIVER_HANDOFF", "DISABLE_LIFO_SLOT"], parts[1:]
    else:
        base = native_settings.environment(parts[0], base)
    return {**base, **{f"{prefix}{name}": value for name, value in zip(names, parts) if value}}


def round_of(load_binary, binary, series, rate, processes, workers):
    series, _, chosen = series.partition("@")
    env = native_environment(chosen)
    servers = [subprocess.Popen([binary, f"serve/{series}", "mt", str(workers)], stdin=subprocess.PIPE,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
               for _ in range(processes)]
    ports = [int(server.stdout.readline()) for server in servers]
    connections, threads = CONNECTIONS // CLIENTS, str(max(1, CLIENT_WORKERS // CLIENTS))
    clients = []
    for i in range(CLIENTS):
        port = ports[i % processes]
        spec = (f"closed/{port}/{connections}/{SECONDS}" if rate == "closed"
                else f"load/{port}/{float(rate) / CLIENTS:.0f}/{connections}/{SECONDS}")
        clients.append(subprocess.Popen([load_binary, spec, "mt", threads], stdout=subprocess.PIPE, text=True))
    time.sleep(1.5)
    began = time.monotonic()
    before = {}
    for server in servers:
        before.update(thread_ns(server.pid))
    time.sleep(SECONDS - 1.5)
    after = {}
    for server in servers:
        after.update(thread_ns(server.pid))
    interval = time.monotonic() - began
    results = []
    for client in clients:
        out = client.communicate(timeout=SECONDS + 60)[0]
        if client.returncode != 0:
            sys.exit(f"the load on {series} at {rate} ended with {client.returncode}")
        results.append({p[1]: float(p[2]) for p in (line.split("\t") for line in out.splitlines()) if len(p) == 3})
    sent = sum(r["sent"] for r in results)
    user = system = switches = instructions = cycles = pcycles = 0
    placement = []
    for server in servers:
        i, c, p = counters(server.pid)
        instructions, cycles, pcycles = instructions + i, cycles + c, pcycles + p
        server.stdin.close()
        errors = server.stderr.read()
        _, status, usage = os.wait4(server.pid, 0)
        server.returncode = os.waitstatus_to_exitcode(status)
        user, system = user + usage.ru_utime, system + usage.ru_stime
        switches += usage.ru_nvcsw + usage.ru_nivcsw
        placement += [":".join(line.split("\t")[1:]) for line in errors.splitlines() if line.startswith("placement\t")]
    busy = sorted(((after[t] - before.get(t, 0)) / 1e6 for t in after), reverse=True)
    return {
        "rps": f"{sum(r.get('rps', 0) for r in results):.0f}",
        "p99_us": f"{max(r['short_p99_us'] for r in results):.0f}",
        "user_us": f"{user * 1e6 / sent:.2f}",
        "system_us": f"{system * 1e6 / sent:.2f}",
        "kinstructions": f"{instructions / sent / 1e3:.1f}",
        "kcycles": f"{cycles / sent / 1e3:.1f}",
        "pcycle_share": f"{pcycles / max(cycles, 1):.2f}",
        "switches": f"{switches / sent:.3f}",
        "cores": f"{sum(busy) / 1e3 / interval:.2f}",
        "thread_ms": ",".join(f"{ms:.0f}" for ms in busy if ms >= 5),
        "placement": ";".join(placement),
    }


def main():
    target, load_binary = sys.argv[1], sys.argv[2]
    series = []
    for arg in sys.argv[3:]:
        label, rest = arg.split("=", 1)
        # On the first colon: a turn setting after the series holds one too.
        binary, name = rest.split(":", 1)
        series.append((label, binary, name))
    cells = [(label, binary, name, processes, workers) for processes, workers in SHAPES
             for label, binary, name in series]
    with open(target, "w") as out:
        out.write("\t".join(COLUMNS) + "\n")
        for rate in RATES:
            seen = {}
            for run in range(RUNS):
                for offset in range(len(cells)):
                    label, binary, name, processes, workers = cells[(run * 7 + offset) % len(cells)]
                    shape = f"{processes}x{workers}"
                    row = round_of(load_binary, binary, name, rate, processes, workers)
                    row.update(load=rate, series=label, shape=shape, run=run)
                    out.write("\t".join(str(row[column]) for column in COLUMNS) + "\n")
                    out.flush()
                    seen.setdefault((label, shape), []).append(row)
            for label, _, _, processes, workers in cells:
                shape = f"{processes}x{workers}"
                rows = seen[(label, shape)]
                middle = {k: statistics.median(float(r[k]) for r in rows)
                          for k in ("rps", "p99_us", "user_us", "system_us", "kinstructions", "kcycles", "cores")}
                print(rate, label, shape, *(f"{k}={v:.4g}" for k, v in middle.items()), flush=True)


if __name__ == "__main__":
    main()
