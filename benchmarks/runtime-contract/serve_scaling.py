#!/usr/bin/env python3
"""How a server's cost and throughput change with its workers, and with several one-worker servers in its place.

`serve_scaling.py OUTPUT.tsv LOAD_BINARY LABEL=BINARY:SERIES[@CANDIDATE[+DRIVER[+TURN[+YIELDED[+FRESH_FIRST]]]]] ...`. `SHAPES` lists
`<processes>x<workers>`. A server may also be `tokio+EVENT_INTERVAL[+GLOBAL_QUEUE_INTERVAL]`. The load is the same for every shape and series: `CLIENTS` load processes that share
`CONNECTIONS` and, for a number in `RATES`, the offered requests a second; `closed` keeps one request outstanding on every
connection. Client `i` connects to server `i modulo processes`. One line is written for each round, with the server
processes added together; the worst client's p99; the processor time of each busy server thread over an interval inside
the run; and, for `echo-counted`, what each thread served and how often a connection moved to it (macOS only).

`SERVER_CPUS` and `LOAD_CPUS` (Linux) keep the servers and the load on those processors, as `taskset -c` takes them;
unset, the scheduler places them. `WORKER_CPUS` (Linux), a comma-separated list, also gives each worker thread one of
those processors to itself, in the order the threads were made; a server's other threads stay where `SERVER_CPUS` has
them. On Linux `perf stat` counts each server's instructions, cycles, cache misses and
migrations while the load runs; on macOS the last two columns are empty.
"""
import ctypes
import ctypes.util
import os
import signal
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
           "pcycle_share", "switches", "cores", "thread_ms", "placement", "cache_misses", "migrations"]
LINUX = sys.platform == "linux"
EVENTS = ["instructions", "cycles", "cache-misses", "cpu-migrations"]


class ThreadInfo(ctypes.Structure):
    _fields_ = [
        ("user_ns", ctypes.c_uint64), ("system_ns", ctypes.c_uint64),
        ("cpu_usage", ctypes.c_int32), ("policy", ctypes.c_int32), ("run_state", ctypes.c_int32),
        ("flags", ctypes.c_int32), ("sleep_time", ctypes.c_int32), ("current_priority", ctypes.c_int32),
        ("priority", ctypes.c_int32), ("max_priority", ctypes.c_int32), ("name", ctypes.c_char * 64),
    ]


if not LINUX:
    LIBPROC = ctypes.CDLL(ctypes.util.find_library("proc"), use_errno=True)
    LIBPROC.proc_pidinfo.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_uint64, ctypes.c_void_p, ctypes.c_int]
    LIBPROC.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]


def pinned(variable, argv):
    """`argv`, kept to the processors the environment variable names, if it names any."""
    cpus = os.environ.get(variable)
    if not cpus:
        return argv
    if not LINUX:
        sys.exit(f"{variable} needs Linux")
    return ["taskset", "-c", cpus, *argv]


def pin_workers(pid, workers, server=0):
    """Gives each of the server's worker threads the next processor of `WORKER_CPUS`, if it is set. `server` counts the
    servers that took theirs before."""
    if not os.environ.get("WORKER_CPUS"):
        return
    if not LINUX:
        sys.exit("WORKER_CPUS needs Linux")
    cpus = [int(cpu) for cpu in os.environ["WORKER_CPUS"].split(",")][server * workers:][:workers]
    time.sleep(0.2)  # A thread names itself once it runs.
    named = []
    for tid in sorted(map(int, os.listdir(f"/proc/{pid}/task"))):
        with open(f"/proc/{pid}/task/{tid}/comm") as comm:
            if comm.read().strip() in ("tokio-rt-worker", "turul-rt-native"):
                named.append(tid)
    # The kernel keeps 15 bytes of a name, which native's watcher shares with its workers; the watcher starts first.
    if len(cpus) != workers or len(named) not in (workers, workers + 1):
        sys.exit(f"{len(named)} threads named as workers and {len(cpus)} processors for {workers} workers")
    for tid, cpu in zip(named[-workers:], cpus):
        os.sched_setaffinity(tid, {cpu})


def thread_ns(pid):
    """Processor nanoseconds of each thread, by thread identifier."""
    threads = {}
    if LINUX:
        for tid in os.listdir(f"/proc/{pid}/task"):
            try:
                with open(f"/proc/{pid}/task/{tid}/schedstat") as stat:
                    threads[(pid, int(tid))] = int(stat.read().split()[0])
            except FileNotFoundError:
                pass  # The thread ended meanwhile.
        return threads
    ids = (ctypes.c_uint64 * 512)()
    used = LIBPROC.proc_pidinfo(pid, 6, 0, ctypes.byref(ids), ctypes.sizeof(ids))
    for tid in ids[: max(used, 0) // 8]:
        info = ThreadInfo()
        if LIBPROC.proc_pidinfo(pid, 5, tid, ctypes.byref(info), ctypes.sizeof(info)) == ctypes.sizeof(info):
            threads[(pid, tid)] = info.user_ns + info.system_ns
    return threads


class Counters:
    """A server's hardware and scheduler counts: on Linux from when this is made until [`Counters.read`], on macOS
    since the process started."""

    def __init__(self, pid):
        self.pid = pid
        if LINUX:
            self.perf = subprocess.Popen(["perf", "stat", "-x", ";", "-e", ",".join(EVENTS), "-p", str(pid)],
                                         stderr=subprocess.PIPE, text=True)

    def read(self):
        """Instructions, cycles, performance-level cycles, cache misses and migrations. What the platform does not
        count is `None`."""
        if LINUX:
            self.perf.send_signal(signal.SIGINT)
            report = self.perf.communicate(timeout=30)[1]
            counts = {}
            for fields in (line.split(";") for line in report.splitlines()):
                if len(fields) > 2 and fields[0].isdigit():
                    # A modifier such as `:u` says that only user space was counted.
                    counts[fields[2].split(":")[0]] = int(fields[0])
            if any(event not in counts for event in EVENTS):
                sys.exit(f"perf stat did not count every event:\n{report}")
            instructions, cycles, misses, migrations = (counts[event] for event in EVENTS)
            return instructions, cycles, None, misses, migrations
        buffer = (ctypes.c_uint64 * 64)()
        # `rusage_info_v6`; two words of identifier precede the counts.
        if LIBPROC.proc_pid_rusage(self.pid, 6, ctypes.byref(buffer)) != 0:
            sys.exit(f"no resource usage for {self.pid}: errno {ctypes.get_errno()}")
        return buffer[2 + 29], buffer[2 + 30], buffer[2 + 39], None, None


def native_environment(chosen):
    """The environment of a server told `CANDIDATE[+DRIVER[+TURN[+YIELDED[+FRESH_FIRST]]]]`, or for Turul on Tokio built with its
    `tuning` feature `tokio+EVENT_INTERVAL[+GLOBAL_QUEUE_INTERVAL[+EAGER_DRIVER_HANDOFF[+DISABLE_LIFO_SLOT]]]`; an
    empty part leaves its setting as `native_settings` or, for Tokio, the runtime has it."""
    prefix, names, parts = "TURUL_RT_NATIVE_", ["CANDIDATE", "DRIVER", "TURN", "YIELDED", "FRESH_FIRST"], chosen.split("+")
    base = os.environ
    if parts[0] == "tokio":
        prefix, names, parts = "TURUL_RT_TOKIO_", ["EVENT_INTERVAL", "GLOBAL_QUEUE_INTERVAL", "EAGER_DRIVER_HANDOFF", "DISABLE_LIFO_SLOT"], parts[1:]
    else:
        base = native_settings.environment(parts[0], base)
    return {**base, **{f"{prefix}{name}": value for name, value in zip(names, parts) if value}}


def round_of(load_binary, binary, series, rate, processes, workers):
    series, _, chosen = series.partition("@")
    env = native_environment(chosen)
    servers = [subprocess.Popen(pinned("SERVER_CPUS", [binary, f"serve/{series}", "mt", str(workers)]), stdin=subprocess.PIPE,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
               for _ in range(processes)]
    ports = [int(server.stdout.readline()) for server in servers]
    for i, server in enumerate(servers):
        pin_workers(server.pid, workers, i)
    counting = [Counters(server.pid) for server in servers]
    connections, threads = CONNECTIONS // CLIENTS, str(max(1, CLIENT_WORKERS // CLIENTS))
    clients = []
    for i in range(CLIENTS):
        port = ports[i % processes]
        spec = (f"closed/{port}/{connections}/{SECONDS}" if rate == "closed"
                else f"load/{port}/{float(rate) / CLIENTS:.0f}/{connections}/{SECONDS}")
        clients.append(subprocess.Popen(pinned("LOAD_CPUS", [load_binary, spec, "mt", threads]), stdout=subprocess.PIPE,
                                        text=True))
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
    user = system = switches = instructions = cycles = pcycles = misses = migrations = 0
    placement = []
    for server, counted in zip(servers, counting):
        i, c, p, m, g = counted.read()
        instructions, cycles = instructions + i, cycles + c
        pcycles = None if p is None else pcycles + p
        misses = None if m is None else misses + m
        migrations = None if g is None else migrations + g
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
        "pcycle_share": "" if pcycles is None else f"{pcycles / max(cycles, 1):.2f}",
        "switches": f"{switches / sent:.3f}",
        "cores": f"{sum(busy) / 1e3 / interval:.2f}",
        "thread_ms": ",".join(f"{ms:.0f}" for ms in busy if ms >= 5),
        "placement": ";".join(placement),
        "cache_misses": "" if misses is None else f"{misses / sent:.2f}",
        "migrations": "" if migrations is None else f"{migrations / sent:.5f}",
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
