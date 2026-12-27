#!/usr/bin/env python3
"""`run2.py ROUNDS`: the load of run.py, each server run with the task probe (`probe`) and without (`plain`), three
seconds of scheduler events each, into out2/."""
import json, os, sqlite3, subprocess, sys, time
W = os.path.dirname(os.path.abspath(__file__))
rounds = int(sys.argv[1])
os.makedirs(f"{W}/out2", exist_ok=True)
os.environ["CONTROL_RATE"] = "500"
SERVER, LOAD, SAMPLER = "0,1,2,3", "6,18,7,19,8,20,9,21,10,22,11,23", 4
source = open(f"{W}/turul-http/benchmarks/rpc/ceiling.py").read()
cut = lambda a, b: source[source.index(a):source.index(b)]
ns = {"os": os, "json": json, "sys": sys, "sqlite3": sqlite3, "subprocess": subprocess, "time": time,
      "RATES": [100000], "DURATION": 8, "WARM": 2.0, "LOAD_CPUS": "", "SERVER_WORKERS": "4",
      "WORKER_CPUS": [0, 1, 2, 3], "pinned": lambda cpus, c: ["taskset", "-c", cpus, *c] if cpus else c}
for a, b in (("ECHO = json.dumps(", "def environment("), ("def pin_workers(", "def serve("),
             ("def at(values", "def mixed("), ("def message(method", "def agent("),
             ("def oha(addr", "def case(generator")):
    exec(cut(a, b), ns)
base = {k: v for k, v in os.environ.items() if not k.startswith(("TURUL_", "METER", "CONTROL_RATE"))}
tuned = {"TURUL_RT_NATIVE_CANDIDATE": "worker-local-slots", "TURUL_RT_NATIVE_TURN": "tasks:7",
         "TURUL_RT_NATIVE_BUSY_EVENTS": "32"}
servers = {"default": ("native", {}), "tuned": ("native", tuned),
           "tokio-e7": ("tokio", {"TURUL_RT_TOKIO_EVENT_INTERVAL": "7"})}

def threads(pid):
    return {int(t): open(f"/proc/{pid}/task/{t}/comm").read().strip() for t in os.listdir(f"/proc/{pid}/task")}

def one(rnd, placement, name, mode):
    binary, extra = servers[name]
    sampled = True
    tag = f"{W}/out2/{rnd}.{placement}.{name}.{mode}"
    path, probed = f"{W}/bin/{binary}", {}
    if mode == "probe":
        path = f"{W}/probe/bin/{binary}"
        probed = dict(TURUL_PROBE_OUT=tag, EPOLL_LOG=f"{tag}.epoll", LD_PRELOAD=f"{W}/probe/epoll.so")
    load_cpus = "" if placement == "none" else LOAD
    ns["LOAD_CPUS"] = load_cpus
    server = subprocess.Popen(ns["pinned"]("" if placement == "none" else SERVER, [path, "serve", "4"]),
                              stdin=-1, stdout=-1, text=True, env={**base, **extra, **probed, "TURUL_BACKEND": binary})
    addr = server.stdout.readline().split()[1]
    if placement == "pinned":
        ns["pin_workers"](server.pid)
    client = {**base, "TURUL_BACKEND": "tokio", "TURUL_RPC_CONNECT_MS": "1500"}
    run = lambda args: subprocess.Popen(ns["pinned"](load_cpus, [f"{W}/bin/tokio", *args]), stdout=-1,
                                        stderr=subprocess.DEVNULL, text=True, env=client)
    cancel = run(["load", addr, "cancel", "9", "100", "2"])
    live = run(["live", addr, "8", "1000"])
    loads = ns["AGENT"]["a2a-live-100k"]
    records = {label: f"{W}/out2/{label}.db" for label in loads}
    running = {label: ns["oha"](addr, s["connections"], s["rate"], 8, body=s["body"], path=s["path"],
                                threads=min(8, max(2, s["rate"] // 8000)), record=records[label])
               for label, s in loads.items()}
    time.sleep(3.0)
    # The probe stamps the wall clock and perf the monotonic one; NTP slews both alike.
    offset = time.clock_gettime_ns(time.CLOCK_REALTIME) - time.clock_gettime_ns(time.CLOCK_MONOTONIC)
    who = dict(offset=offset, server=threads(server.pid), load={t: n for p in [cancel, live, *running.values()] for t, n in threads(p.pid).items()})
    perf = subprocess.run(["taskset", "-c", "4", "perf", "record", "-a", "-m", "8M", "-k", "CLOCK_MONOTONIC", "-e",
                           "sched:sched_waking,sched:sched_switch", "-o", f"{tag}.perf",
                           "--", "sleep", "3"], stderr=subprocess.PIPE, text=True)
    assert perf.returncode == 0, perf.stderr
    who["perf_said"] = perf.stderr[-600:]
    who["load"].update({t: n for p in [cancel, live, *running.values()] if p.poll() is None for t, n in threads(p.pid).items()})
    json.dump(who, open(f"{tag}.who.json", "w"))
    with open(f"{W}/out2/rows.tsv", "a") as rows:
        for label, process in running.items():
            got = ns["oha_row"](process, loads[label]["ok"])
            kept = ns["steady"](records[label])
            rows.write(f"{rnd}\t{placement}\t{name}\t{mode}\t{label}\t{kept['p50_us']}\t{kept['p99_us']}\t"
                       f"{kept['p999_us']}\t{got['per_s']:.0f}\t{got['failures']}\n")
    cancel.wait(60)
    live.communicate(timeout=60)
    assert live.returncode == 0, tag
    server.stdin.write("\n")
    server.stdin.close()
    server.stdout.read()
    assert server.wait(60) == 0, tag
    print(tag, time.strftime("%T"), flush=True)

for rnd in range(int(os.environ.get("FIRST", "1")), rounds + 1):
    for placement in ("mask", "pinned"):
        for name in list(servers)[::1 if rnd % 2 else -1]:
            for mode in ("probe", "plain")[::1 if rnd % 2 else -1]:
                one(rnd, placement, name, mode)
                time.sleep(2)
