#!/usr/bin/env python3
"""`run.py OUTDIR ROUNDS`: a2a-live-100k under oha, server held to CPUs 0-3, load on the other die. Each server is run
untouched (`plain`) and with counters: the executor's, an epoll_wait counting shim, /proc and perf stat (`measured`)."""
import json, os, sqlite3, subprocess, sys, time
W = os.path.dirname(os.path.abspath(__file__))
out, rounds = sys.argv[1], int(sys.argv[2])
os.makedirs(out, exist_ok=True)
LOAD, SERVER = "6,18,7,19,8,20,9,21,10,22,11,23", "0,1,2,3"
os.environ["CONTROL_RATE"] = "500"
source = open(f"{W}/turul-http/benchmarks/rpc/ceiling.py").read()
cut = lambda a, b: source[source.index(a):source.index(b)]
ns = {"os": os, "json": json, "sys": sys, "sqlite3": sqlite3, "subprocess": subprocess, "RATES": [100000],
      "DURATION": 8, "WARM": 2.0, "LOAD_CPUS": LOAD, "pinned": lambda cpus, command: ["taskset", "-c", cpus, *command]}
for a, b in (("ECHO = json.dumps(", "def environment("), ("def at(values", "def mixed("),
             ("def message(method", "def agent("), ("def oha(addr", "def case(generator")):
    exec(cut(a, b), ns)
loads = ns["AGENT"]["a2a-live-100k"]
slots = {"TURUL_RT_NATIVE_CANDIDATE": "worker-local-slots", "TURUL_RT_NATIVE_TURN": "tasks:7"}
servers = {"native": ("native", {}), "tasks7": ("native", {"TURUL_RT_NATIVE_TURN": "tasks:7"}),
           "slots7": ("native", slots), "tokio-e7": ("tokio", {"TURUL_RT_TOKIO_EVENT_INTERVAL": "7"})}
base = {k: v for k, v in os.environ.items() if not k.startswith(("TURUL_", "METER", "CONTROL_RATE"))}

def snapshot(pid):
    seen = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        d = f"/proc/{pid}/task/{tid}"
        run, wait, slices = map(int, open(f"{d}/schedstat").read().split())
        status = dict(l.split(":", 1) for l in open(f"{d}/status").read().splitlines())
        stat = open(f"{d}/stat").read().rsplit(")", 1)[1].split()
        seen[tid] = dict(name=open(f"{d}/comm").read().strip(), run=run, wait=wait, slices=slices,
                         voluntary=int(status["voluntary_ctxt_switches"]),
                         involuntary=int(status["nonvoluntary_ctxt_switches"]), cpu=int(stat[36]))
    return seen

def one(rnd, name, mode):
    binary, extra = servers[name]
    measured = mode == "measured"
    path = f"{W}/bin/{'counted' if measured and binary == 'native' else binary}"
    tag = f"{out}/{rnd}.{name}.{mode}"
    env = {**base, **extra, "TURUL_BACKEND": binary}
    if measured:
        env.update(EPOLL_COUNT=f"{tag}.epoll.tsv", LD_PRELOAD=f"{W}/bin/count.so")
    server = subprocess.Popen(["taskset", "-c", SERVER, path, "serve", "4"], stdin=-1, stdout=-1, text=True, env=env)
    addr = server.stdout.readline().split()[1]
    client = {**base, "TURUL_BACKEND": "tokio", "TURUL_RPC_CONNECT_MS": "1500"}
    run = lambda args: subprocess.Popen(["taskset", "-c", LOAD, f"{W}/bin/tokio", *args], stdout=-1,
                                        stderr=subprocess.DEVNULL, text=True, env=client)
    cancel = run(["load", addr, "cancel", "9", "100", "2"])
    live = run(["live", addr, "8", "1000"])
    records, running = {}, {}
    for label, spec in loads.items():
        records[label] = f"{out}/{label}.db"
        running[label] = ns["oha"](addr, spec["connections"], spec["rate"], 8, body=spec["body"], path=spec["path"],
                                   threads=min(8, max(2, spec["rate"] // 8000)), record=records[label])
    started = time.time()
    if measured:
        time.sleep(2.5)
        before, t0 = snapshot(server.pid), time.time()
        perf = subprocess.Popen(["taskset", "-c", "4,5", "perf", "stat", "-x", ";", "-e",
                                 "context-switches,cpu-migrations,task-clock", "-p", str(server.pid), "--", "sleep", "5"],
                                stderr=open(f"{tag}.perf", "w"))
        perf.wait()
        after, t1 = snapshot(server.pid), time.time()
        json.dump(dict(t0=t0, t1=t1, before=before, after=after), open(f"{tag}.threads.json", "w"))
    with open(f"{out}/oha.tsv", "a") as rows:
        for label, process in running.items():
            got = ns["oha_row"](process, loads[label]["ok"])
            kept = ns["steady"](records[label])
            rows.write(f"{rnd}\t{name}\t{mode}\t{label}\t{kept['p50_us']}\t{kept['p99_us']}\t{kept['p999_us']}\t"
                       f"{got['per_s']:.0f}\t{got['failures']}\n")
    cancel.wait(60)
    live.communicate(timeout=60)
    assert live.returncode == 0, tag
    server.stdin.write("\n")
    server.stdin.close()
    said = server.stdout.read()
    assert server.wait(60) == 0, tag
    open(f"{tag}.server", "w").write(said)
    print(tag, flush=True)

cells = [(name, mode) for name in servers for mode in ("plain", "measured")]
for rnd in range(1, rounds + 1):
    k = (rnd - 1) % len(cells)
    for name, mode in cells[k:] + cells[:k]:
        one(rnd, name, mode)
        time.sleep(2)
