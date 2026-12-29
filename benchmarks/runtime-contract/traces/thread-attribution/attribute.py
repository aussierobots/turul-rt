#!/usr/bin/env python3
"""`attribute.py BIN_DIR ROUNDS OUT.tsv`: context switches, migrations and CPU of each thread of the A2A server, by name and id.

BIN_DIR holds `native` and `tokio`, the server of `turul-a2a` built on each backend, and `a2a-load`, its load
generator. Every thread is read three seconds into a run and again five seconds later, inside the measured window;
every figure is divided by the requests offered in that time, the load's and the probe's."""
import os
import pathlib
import subprocess
import sys
import time

BIN, ROUNDS, OUT = pathlib.Path(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
SERVER, LOAD = "0-3", "6-11,18-23"
ARMS = {
    "native": ("native", {}),
    "native-short-shared": ("native", {"TURUL_RT_NATIVE_TURN": "tasks:7", "TURUL_RT_NATIVE_BUSY_EVENTS": "32",
                                       "TURUL_RT_NATIVE_NEXT_TASK_SLOT": "shared",
                                       "TURUL_RT_NATIVE_NEXT_TASK_NEWEST": "yes"}),
    "tokio": ("tokio", {}),
    "tokio-e7-global": ("tokio", {"TURUL_RT_TOKIO_EVENT_INTERVAL": "7", "TURUL_RT_TOKIO_GLOBAL_QUEUE_INTERVAL": "7"}),
}
SHAPES = (("stream", 3500), ("get", 145000), ("card", 160000))
PROBE, START, SPAN = 500, 3.0, 5.0


def threads(pid):
    found = {}
    for task in pathlib.Path(f"/proc/{pid}/task").iterdir():
        try:
            status = dict(line.split(":", 1) for line in (task / "status").read_text().splitlines())
            moved = next(line for line in (task / "sched").read_text().splitlines() if "nr_migrations" in line)
            found[task.name] = (status["Name"].strip(), int(status["voluntary_ctxt_switches"]),
                                int(status["nonvoluntary_ctxt_switches"]), int(moved.split(":")[1]),
                                int((task / "schedstat").read_text().split()[0]))
        except (FileNotFoundError, ProcessLookupError, StopIteration):
            continue
    return found


with open(OUT, "w", encoding="utf-8") as out:
    out.write("shape\trate\tarm\tround\tthread\tthreads\tvoluntary\tinvoluntary\tmigrations\tcpu_us\trequests\n")
    for round_ in range(1, ROUNDS + 1):
        for shape, rate in SHAPES:
            for arm in (list(ARMS) if round_ % 2 else list(reversed(ARMS))):
                binary, settings = ARMS[arm]
                env = {k: v for k, v in os.environ.items() if not k.startswith("TURUL_")} | settings
                server = subprocess.Popen(["taskset", "-c", SERVER, str(BIN / binary)],
                                          stdout=subprocess.PIPE, text=True, env=env)
                for line in server.stdout:
                    if line.startswith("listening "):
                        break
                load = subprocess.Popen(["taskset", "-c", LOAD, str(BIN / "a2a-load"), line.split()[1], shape,
                                         str(rate), str(server.pid)], stdout=subprocess.DEVNULL)
                time.sleep(START)
                first, began = threads(server.pid), time.monotonic()
                time.sleep(SPAN)
                second, span = threads(server.pid), time.monotonic() - began
                status = load.wait()
                server.kill()
                server.wait()
                if status:
                    sys.exit(f"{arm} {shape}: the load failed with {status}")
                sums = {}
                for tid, now in second.items():
                    was = first.get(tid, (now[0], 0, 0, 0, 0))
                    total = sums.setdefault(f"{now[0]}#{tid}", [0, 0, 0, 0, 0])
                    total[0] += 1
                    for i in range(1, 5):
                        total[i] += now[i] - was[i]
                for name, (count, vol, invol, moved, cpu) in sorted(sums.items()):
                    out.write(f"{shape}\t{rate}\t{arm}\t{round_}\t{name}\t{count}\t{vol}\t{invol}\t{moved}\t"
                              f"{cpu // 1000}\t{round((rate + PROBE) * span)}\n")
                out.flush()
        print("round", round_, flush=True)
