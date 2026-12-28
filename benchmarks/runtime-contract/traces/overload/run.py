#!/usr/bin/env python3
"""`run.py CEILING_PY LOAD_BINARY NATIVE_SERVER TOKIO_SERVER OUT_TSV steady|burst ROUNDS`: the plan in README.md.

The harness is read up to its measuring function, for its loads and its way of starting a server."""
import os
import sqlite3
import sys
import tempfile
import time

HARNESS, load_binary, NATIVE, TOKIO, OUT, STUDY, ROUNDS = sys.argv[1:]
ISOLATED = "COMPUTE_WORKERS=4,TURUL_RPC_TASK_CLASSES=1"
POOL = "EVENT_INTERVAL=7,TURUL_RPC_COMPUTE_WORKERS=4"
ADMIT = "TURUL_RPC_ADMIT=1,TURUL_MAX_RESERVED_TASKS=64"
ARMS = {
    "native-default": f"{NATIVE}:default",
    "native-mixed-compute": f"{NATIVE}:default,SUMMON=any",
    "native-mixed-compute-2": f"{NATIVE}:default,CANDIDATE=worker-local-slots,TURN=adaptive:50",
    "native-isolated": f"{NATIVE}:default,{ISOLATED}",
    "native-isolated-admit": f"{NATIVE}:default,{ISOLATED},{ADMIT}",
    "tokio-default": TOKIO,
    "tokio-inplace": f"{TOKIO},EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1",
    "tokio-pool": f"{TOKIO},{POOL}",
    "tokio-pool-admit": f"{TOKIO},{POOL},{ADMIT}",
}
os.environ.update(CONTROL_RATE="500", DURATION="8", WARM="2", RATES="50000 60000 100000")
sys.argv = ["ceiling", "agent", os.devnull, load_binary, *(f"{name}={spec}" for name, spec in ARMS.items())]
with open(HARNESS, encoding="utf-8") as source:
    exec(compile(source.read().split("\ndef agent(")[0], HARNESS, "exec"))

PROBE = load(500, 64, message("status", {}))
BURST_AT, BURST_FOR, BURST_RUN = 3, 4, 16
SHORT = ("call", "list", "notify", "progress")


def start(addr, label, spec, seconds, scratch):
    record = os.path.join(scratch, f"{label}.db")
    process = oha(addr, spec["connections"], spec["rate"], seconds, body=spec["body"], path=spec["path"],
                  threads=min(8, max(2, spec["rate"] // 8000)), record=record)
    return process, record


def finish(process, record, ok):
    """The requests of one load as (due, ended, latency, succeeded), and how many got no reply."""
    said, _ = process.communicate(timeout=300)
    errors = json.loads(said)["errorDistribution"]
    unanswered = sum(v for k, v in errors.items() if "deadline" not in k)
    with sqlite3.connect(record) as db:
        rows = [(due, end, took, status == int(ok), status) for due, end, took, status in db.execute(
            "SELECT COALESCE(start_latency_correction, start), end, duration, status FROM oha")]
    os.remove(record)
    return rows, unanswered


def figures(rows, begin, end):
    """Completions a second that arrived in the window, and the latency of the successful requests due in it."""
    span = end - begin
    took = sorted(d * 1e6 for due, _, d, good, _ in rows if good and begin <= due < end)
    return {"ok_per_s": round(sum(good and begin <= done < end for _, done, _, good, _ in rows) / span),
            "refused_per_s": round(sum(s == 503 and begin <= done < end for _, done, _, _, s in rows) / span),
            "bad": sum(not good and s != 503 for *_, good, s in rows),
            "p50_us": round(at(took, 0.5)) if took else "-", "p99_us": round(at(took, 0.99)) if took else "-",
            "p999_us": round(at(took, 0.999)) if took else "-"}


def peak_mb(pid):
    with open(f"/proc/{pid}/status", encoding="ascii") as status:
        return next(int(line.split()[1]) // 1024 for line in status if line.startswith("VmHWM"))


def steady_run(name, loads, scratch):
    drain()
    process, addr = serve(name, scratch, 0)
    cancel = harness(addr, "cancel", CANCELLING, 2, seconds=DURATION + 1)
    running = {label: start(addr, label, spec, DURATION, scratch) for label, spec in loads.items()}
    time.sleep(WARM)
    before = stats(addr)
    time.sleep(max(0.0, DURATION - WARM - 0.5))
    after = stats(addr)
    seen = {label: finish(*running[label], loads[label]["ok"]) for label in loads}
    cancelled = harness_row(cancel)
    time.sleep(0.5)
    in_flight, entered, released = counters(addr)[:3]
    peak = peak_mb(process.pid)
    stop(process)
    elapsed, cpu, served = (b - a for a, b in zip(before, after))
    row = {"server_cores": round(cpu / elapsed, 3), "peak_mb": peak, "stranded": in_flight,
           "leaked": entered - released, "release_p99_us": cancelled["release_p99_us"],
           "cancel_failures": cancelled["failures"]}
    for label, (rows, unanswered) in seen.items():
        row.update({f"{label}_{k}": v for k, v in figures(rows, WARM, DURATION - 0.5).items()})
        row[f"{label}_unanswered"] = unanswered
    return row


def burst_run(name, base, extra, scratch):
    drain()
    process, addr = serve(name, scratch, 0)
    running = {label: start(addr, label, spec, BURST_RUN, scratch) for label, spec in base.items()}
    time.sleep(BURST_AT)
    bursting = {label: start(addr, f"burst-{label}", spec, BURST_FOR, scratch) for label, spec in extra.items()}
    seen = {label: finish(*bursting[label], extra[label]["ok"]) for label in bursting}
    seen.update({label: finish(*running[label], base[label]["ok"]) for label in running})
    time.sleep(0.5)
    in_flight, entered, released = counters(addr)[:3]
    peak = peak_mb(process.pid)
    stop(process)
    probe = seen["probe"][0]
    halves = [figures(probe, k / 2, k / 2 + 0.5)["p99_us"] for k in range(2 * BURST_RUN - 1)]
    normal = sorted(p for p in halves[2:2 * BURST_AT] if p != "-")
    limit = 2 * normal[len(normal) // 2]
    ended = BURST_AT + BURST_FOR
    over = [k / 2 for k, p in enumerate(halves) if k / 2 >= ended and (p == "-" or p > limit)]
    return {"normal_p99_us": normal[len(normal) // 2],
            "burst_p99_us": figures(probe, BURST_AT, ended)["p99_us"],
            "recovered_after_s": (max(over) + 0.5 - ended) if over else 0.0,
            "bad": sum(sum(not good and s != 503 for *_, good, s in rows) for rows, _ in seen.values()),
            "unanswered": sum(unanswered for _, unanswered in seen.values()),
            "stranded": in_flight, "leaked": entered - released, "peak_mb": peak,
            "probe_p99_by_half_second_us": ",".join(map(str, halves))}


scratch = tempfile.mkdtemp()
names = list(ARMS)
for number in range(1, int(ROUNDS) + 1):
    k = (number - 1) % len(names)
    for rate in ((60_000, 100_000) if STUDY == "steady" else (50_000,)):
        for name in names[k:] + names[:k]:
            if STUDY == "steady":
                loads = {**AGENT[f"mcp-long-{rate // 1000}k"], "probe": PROBE}
                row = steady_run(name, loads, scratch)
            else:
                base = {**AGENT["mcp-long-50k"], "probe": PROBE}
                row = burst_run(name, base, {label: AGENT["mcp-long-100k"][label] for label in SHORT}, scratch)
            row = {"study": STUDY, "case": f"mcp-long-{rate // 1000}k", "server": name, "run": number, **row}
            with open(OUT, "a", encoding="utf-8") as rows:
                rows.write("\t".join(f"{key}={value}" for key, value in row.items()) + "\n")
    print(f"round {number} done", flush=True)
