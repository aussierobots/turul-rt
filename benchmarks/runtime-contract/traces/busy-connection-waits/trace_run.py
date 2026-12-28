#!/usr/bin/env python3
"""`split.py CEILING_PY LOAD_BINARY NATIVE_SERVER TOKIO_SERVER OUT_TSV ROUNDS RATES ARM...`: each probe request's
latency split into the wait inside the load generator (scheduled to sent) and the time from sending to the reply."""
import json
import os
import sqlite3
import sys
import tempfile
import time

HARNESS, load_binary, NATIVE, TOKIO, OUT, ROUNDS, RATES_ASKED, *WANTED = sys.argv[1:]
ARMS = {
    "native-default": f"{NATIVE}:default",
    "native-mixed-compute": f"{NATIVE}:default,SUMMON=any",
    "native-mixed-compute-2": f"{NATIVE}:default,CANDIDATE=worker-local-slots,TURN=adaptive:50",
    "tokio-default": TOKIO,
    "tokio-inplace": f"{TOKIO},EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1",
}
os.environ.update(CONTROL_RATE="500", DURATION="8", WARM="2", RATES="50000 60000 100000")
sys.argv = ["ceiling", "agent", os.devnull, load_binary, *(f"{name}={spec}" for name, spec in ARMS.items())]
with open(HARNESS, encoding="utf-8") as source:
    exec(compile(source.read().split("\ndef agent(")[0], HARNESS, "exec"))


PROBE_CPUS = os.environ.get("PROBE_CPUS", "")


def probe(connections, rate=500):
    return load(rate, connections, message("status", {}))


def spread(values):
    ordered = sorted(values)
    return {"mean": round(sum(ordered) / len(ordered)), **{f"p{p}": round(at(ordered, p / 100)) for p in (50, 75, 90, 99)}}


def one(name, rate, scratch):
    drain()
    process, addr = serve(name, scratch, 0)
    cancel = harness(addr, "cancel", CANCELLING, 2, seconds=DURATION + 1)
    loads = {**AGENT[f"mcp-long-{rate // 1000}k"], "probe4": probe(4), "probe64": probe(64), "probe4slow": probe(4, 50)}
    loads.pop("control")
    running = {}
    global LOAD_CPUS
    shared = LOAD_CPUS
    for label, spec in loads.items():
        LOAD_CPUS = PROBE_CPUS if label.startswith("probe") and PROBE_CPUS else shared
        record = os.path.join(scratch, f"{label}.db")
        running[label] = (oha(addr, spec["connections"], spec["rate"], DURATION, body=spec["body"], path=spec["path"],
                              threads=min(8, max(2, spec["rate"] // 8000)), record=record), record)
    LOAD_CPUS = shared
    out = {"case": rate, "server": name, "probe_cpus": PROBE_CPUS or "shared"}
    for label, (child, record) in running.items():
        child.communicate(timeout=300)
        with sqlite3.connect(record) as db:
            rows = db.execute("SELECT start_latency_correction, start, end FROM oha WHERE status = ?",
                              (int(loads[label]["ok"]),)).fetchall()
        os.remove(record)
        rows = [r for r in rows if WARM <= r[0] < DURATION - 0.5]
        if label.startswith("probe"):
            for part, values in (("total", [(e - s) * 1e6 for s, _, e in rows]),
                                 ("clientwait", [(b - s) * 1e6 for s, b, _ in rows]),
                                 ("served", [(e - b) * 1e6 for _, b, e in rows])):
                out.update({f"{label}_{part}_{k}": v for k, v in spread(values).items()})
            out[f"{label}_n"] = len(rows)
    harness_row(cancel)
    stop(process)
    return out


import subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
scratch = tempfile.mkdtemp()
name, rate, label = WANTED[0], int(RATES_ASKED), WANTED[1]
drain()
path, backend, settings = servers[name]
servers[name] = (path, backend, {**(settings or {}), "TURUL_TRACE": f"{HERE}/{label}.events"})
process, addr = serve(name, scratch, 0)
cancel = harness(addr, "cancel", CANCELLING, 2, seconds=DURATION + 1)
loads = dict(AGENT[f"mcp-long-{rate // 1000}k"])
loads.pop("control")
running = [oha(addr, spec["connections"], spec["rate"], DURATION, body=spec["body"], path=spec["path"],
               threads=min(8, max(2, spec["rate"] // 8000))) for spec in loads.values()]
time.sleep(0.5)
probes = [subprocess.Popen(["taskset", "-c", cpu, "python3", "-I", f"{HERE}/client.py", addr, str(n), str(r),
                            str(DURATION - 1), str(first), f"{HERE}/{label}.probe{first}"])
          for cpu, n, r, first in (("4", 4, 500, 61000), ("5", 4, 50, 61100), ("16", 64, 500, 61200))]
for child in probes + running:
    child.wait(timeout=300)
harness_row(cancel)
stop(process)
print("done", label)
