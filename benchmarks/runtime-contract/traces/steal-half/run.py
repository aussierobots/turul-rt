#!/usr/bin/env python3
"""`run.py OUTDIR plain|probe ROUNDS STOP_AFTER_EPOCH`: single-task stealing against half a queue, unpinned, each load
under oha as ceiling.py offers it. Arm groups rotate by round and the two arms of a pair swap on alternate rounds."""
import json, os, sqlite3, subprocess, sys, time
W = os.path.dirname(os.path.abspath(__file__))
out, mode, rounds, stop_after = sys.argv[1], sys.argv[2], int(sys.argv[3]), float(sys.argv[4])
os.makedirs(out, exist_ok=True)
os.environ["CONTROL_RATE"] = "500"
source = open(f"{W}/turul-http/benchmarks/rpc/ceiling.py").read()
cut = lambda a, b: source[source.index(a):source.index(b)]
ns = {"os": os, "json": json, "sys": sys, "sqlite3": sqlite3, "subprocess": subprocess,
      "RATES": [30000, 50000, 60000, 100000], "DURATION": 8, "WARM": 2.0, "LOAD_CPUS": "",
      "pinned": lambda cpus, command: command}
for a, b in (("ECHO = json.dumps(", "def environment("), ("def at(values", "def mixed("),
             ("def message(method", "def agent("), ("def oha(addr", "def case(generator")):
    exec(cut(a, b), ns)
def arm(candidate, steal):
    return {"TURUL_RT_NATIVE_TURN": "tasks:7", "TURUL_RT_NATIVE_STEAL": steal,
            **({"TURUL_RT_NATIVE_CANDIDATE": candidate} if candidate else {})}
servers = {"handoff7-one": ("native", arm("", "one")), "handoff7-half": ("native", arm("", "half")),
           "slots7-one": ("native", arm("worker-local-slots", "one")),
           "slots7-half": ("native", arm("worker-local-slots", "half")),
           "native": ("native", {}), "tokio-e7": ("tokio", {"TURUL_RT_TOKIO_EVENT_INTERVAL": "7"})}
groups = [["handoff7-one", "handoff7-half"], ["slots7-one", "slots7-half"], ["native"], ["tokio-e7"]]
cases = ["a2a-live-100k", "a2a-live-50k", "mcp-long-60k", "mcp-long-30k"]
if mode == "probe":
    groups, cases = (groups[2:3] if os.environ.get("ONLY_DEFAULT") else groups[:2]), cases[:1]
base = {k: v for k, v in os.environ.items() if not k.startswith(("TURUL_", "METER", "CONTROL_RATE"))}

def one(rnd, case, name):
    binary, extra = servers[name]
    probe = mode == "probe"
    path = f"{W}/bin/{'probe-' if probe else ''}{binary}"
    tag = f"{out}/{rnd}.{case}.{name}"
    env = {**base, **extra, "TURUL_BACKEND": binary}
    if probe:
        env.update(TURUL_PROBE_OUT=tag, EPOLL_LOG=f"{tag}.epoll.tsv", LD_PRELOAD=f"{W}/bin/epoll.so")
    server = subprocess.Popen([path, "serve", "4"], stdin=-1, stdout=-1, text=True, env=env)
    addr = server.stdout.readline().split()[1]
    client = {**base, "TURUL_BACKEND": "tokio", "TURUL_RPC_CONNECT_MS": "1500"}
    run = lambda args: subprocess.Popen([f"{W}/bin/tokio", *args], stdout=-1, stderr=subprocess.DEVNULL, text=True,
                                        env=client)
    cancel = run(["load", addr, "cancel", "9", "100", "2"])
    live = run(["live", addr, "8", "1000"]) if case.startswith("a2a-live-") else None
    loads = ns["AGENT"][case]
    records = {label: f"{out}/{label}.db" for label in loads}
    running = {label: ns["oha"](addr, spec["connections"], spec["rate"], 8, body=spec["body"], path=spec["path"],
                                threads=min(8, max(2, spec["rate"] // 8000)), record=records[label])
               for label, spec in loads.items()}
    with open(f"{out}/rows.tsv", "a") as rows:
        for label, process in running.items():
            got = ns["oha_row"](process, loads[label]["ok"])
            kept = ns["steady"](records[label])
            rows.write(f"{rnd}\t{case}\t{name}\t{label}\t{kept['p50_us']}\t{kept['p99_us']}\t{kept['p999_us']}\t"
                       f"{got['per_s']:.0f}\t{got['failures']}\n")
    cancel.wait(60)
    if live:
        live.communicate(timeout=60)
        assert live.returncode == 0, tag
    server.stdin.write("\n")
    server.stdin.close()
    server.stdout.read()
    assert server.wait(60) == 0, tag
    print(tag, time.strftime("%T"), flush=True)

for rnd in range(1, rounds + 1):
    if time.time() > stop_after:
        break
    for case in cases:
        k = (rnd - 1) % len(groups)
        for group in groups[k:] + groups[:k]:
            for name in group if rnd % 2 else group[::-1]:
                one(rnd, case, name)
                time.sleep(2)
    print("round", rnd, "done", flush=True)
