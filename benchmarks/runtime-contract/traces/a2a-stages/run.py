#!/usr/bin/env python3
"""`run.py ROUNDS`: `a2a-live-100k` on a four-CPU mask with a sampled probe client beside it, each arm with the server
probed and plain, into out/."""
import json, os, sqlite3, subprocess, sys, time
W = os.path.dirname(os.path.abspath(__file__))
rounds = int(sys.argv[1])
os.makedirs(f"{W}/out", exist_ok=True)
os.environ["CONTROL_RATE"] = "500"
SERVER, LOAD = "0,1,2,3", "6,18,7,19,8,20,9,21,10,22,11,23"
source = open(f"{W}/turul-http/benchmarks/rpc/ceiling.py").read()
cut = lambda a, b: source[source.index(a):source.index(b)]
ns = {"os": os, "json": json, "sys": sys, "sqlite3": sqlite3, "subprocess": subprocess, "time": time,
      "RATES": [100000], "DURATION": 8, "WARM": 2.0, "LOAD_CPUS": LOAD, "SERVER_WORKERS": "4",
      "WORKER_CPUS": [0, 1, 2, 3], "pinned": lambda cpus, c: ["taskset", "-c", cpus, *c] if cpus else c}
for a, b in (("ECHO = json.dumps(", "def environment("), ("def at(values", "def mixed("),
             ("def message(method", "def agent("), ("def oha(addr", "def case(generator")):
    exec(cut(a, b), ns)
base = {k: v for k, v in os.environ.items() if not k.startswith(("TURUL_", "METER", "CONTROL_RATE"))}
slots = {"TURUL_RT_NATIVE_CANDIDATE": "worker-local-slots", "TURUL_RT_NATIVE_TURN": "tasks:7"}
servers = {"slots": ("native", slots), "slots-busy32": ("native", {**slots, "TURUL_RT_NATIVE_BUSY_EVENTS": "32"}),
           "tokio-e7": ("tokio", {"TURUL_RT_TOKIO_EVENT_INTERVAL": "7"})}

def one(rnd, name, mode):
    backend, extra = servers[name]
    tag = f"{W}/out/{rnd}.{name}.{mode}"
    binary = f"{W}/bin/{'probe-' if mode == 'probe' else ''}{backend}"
    probed = {"TURUL_PROBE_OUT": f"{tag}.server"} if mode == "probe" else {}
    server = subprocess.Popen(ns["pinned"](SERVER, [binary, "serve", "4"]), stdin=-1, stdout=-1, text=True,
                              env={**base, **extra, **probed, "TURUL_BACKEND": backend})
    addr = server.stdout.readline().split()[1]
    client = {**base, "TURUL_BACKEND": "tokio", "TURUL_RPC_CONNECT_MS": "1500"}
    run = lambda b, args: subprocess.Popen(ns["pinned"](LOAD, [f"{W}/bin/{b}", *args]), stdout=-1,
                                           stderr=subprocess.DEVNULL, text=True, env=client)
    cancel = run("tokio", ["load", addr, "cancel", "9", "100", "2"])
    live = run("tokio", ["live", addr, "8", "1000"])
    loads = ns["AGENT"]["a2a-live-100k"]
    records = {label: f"{W}/out/{label}.db" for label in loads}
    running = {label: ns["oha"](addr, s["connections"], s["rate"], 8, body=s["body"], path=s["path"],
                                threads=min(8, max(2, s["rate"] // 8000)), record=records[label])
               for label, s in loads.items()}
    sample = run("probe-tokio", ["probe", addr, "8", "500", "16", f"{tag}.client"])
    with open(f"{W}/out/rows.tsv", "a") as rows:
        for label, process in running.items():
            got = ns["oha_row"](process, loads[label]["ok"])
            kept = ns["steady"](records[label])
            rows.write(f"{rnd}\t{name}\t{mode}\t{label}\t{kept['p50_us']}\t{kept['p99_us']}\t{kept['p999_us']}\t"
                       f"{got['per_s']:.0f}\t{got['failures']}\n")
    assert sample.wait(60) == 0, tag
    cancel.wait(60)
    live.communicate(timeout=60)
    assert live.returncode == 0, tag
    server.stdin.write("\n")
    server.stdin.close()
    server.stdout.read()
    assert server.wait(60) == 0, tag
    print(tag, time.strftime("%T"), flush=True)

for rnd in range(int(os.environ.get("FIRST", "1")), rounds + 1):
    for name in list(servers)[::1 if rnd % 2 else -1]:
        for mode in ("probe", "plain")[::1 if rnd % 2 else -1]:
            one(rnd, name, mode)
            time.sleep(2)
