#!/usr/bin/env python3
"""`run.py ROUNDS STOP_AFTER_EPOCH`: a2a-live-100k, server on CPUs 0-3, by driver setting. (Placements of the code: `mask` (server on CPUs 0-3), `pinned`
(the mask, and one CPU for each worker), `none`. Load is on the other die except under `none`. Odd rounds sample each
server thread's state and CPU every 2 ms over 5 s and read its scheduler statistics at both ends; even rounds do not."""
import json, os, sqlite3, subprocess, sys, time
W = os.path.dirname(os.path.abspath(__file__))
rounds, stop_after = int(sys.argv[1]), float(sys.argv[2])
os.makedirs(f"{W}/out", exist_ok=True)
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
hand = {"TURUL_RT_NATIVE_TURN": "tasks:7"}
arm = lambda **k: ("native", {**hand, **{f"TURUL_RT_NATIVE_{n}": v for n, v in k.items()}})
servers = {"asis": arm(), "watch100ms": arm(WATCH="100000"), "never": arm(SUMMON="never"), "mio": arm(DRIVER="mio"),
           "reactor": arm(DRIVER="reactor"), "tokio-e7": ("tokio", {"TURUL_RT_TOKIO_EVENT_INTERVAL": "7"})}

def stats(pid):
    seen = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        d = f"/proc/{pid}/task/{tid}"
        run, wait, slices = map(int, open(f"{d}/schedstat").read().split())
        status = dict(l.split(":", 1) for l in open(f"{d}/status").read().splitlines())
        sched = open(f"{d}/sched").read()
        moved = [int(l.split(":")[1]) for l in sched.splitlines() if l.startswith("se.nr_migrations")]
        seen[int(tid)] = dict(name=open(f"{d}/comm").read().strip(), run=run, wait=wait, slices=slices,
                              voluntary=int(status["voluntary_ctxt_switches"]),
                              involuntary=int(status["nonvoluntary_ctxt_switches"]), moved=moved[0])
    return seen

def sample(pid, seconds=5.0, every=0.002):
    files = {int(t): os.open(f"/proc/{pid}/task/{t}/stat", os.O_RDONLY) for t in os.listdir(f"/proc/{pid}/task")}
    taken, end, due = [], time.monotonic() + seconds, time.monotonic()
    while due < end:
        row = []
        for tid, fd in files.items():
            f = os.pread(fd, 1024, 0).rsplit(b")", 1)[1].split()
            row.append((tid, f[0] == b"R", int(f[36])))
        taken.append(row)
        due += every
        time.sleep(max(0.0, due - time.monotonic()))
    for fd in files.values():
        os.close(fd)
    return taken

def one(rnd, placement, name):
    binary, extra = servers[name]
    sampled = True
    tag = f"{W}/out/{rnd}.{placement}.{name}"
    load_cpus = "" if placement == "none" else LOAD
    ns["LOAD_CPUS"] = load_cpus
    server = subprocess.Popen(ns["pinned"]("" if placement == "none" else SERVER, [f"{W}/bin/{binary}", "serve", "4"]),
                              stdin=-1, stdout=-1, text=True, env={**base, **extra, "TURUL_BACKEND": binary})
    addr = server.stdout.readline().split()[1]
    if placement == "pinned":
        ns["pin_workers"](server.pid)
    client = {**base, "TURUL_BACKEND": "tokio", "TURUL_RPC_CONNECT_MS": "1500"}
    run = lambda args: subprocess.Popen(ns["pinned"](load_cpus, [f"{W}/bin/tokio", *args]), stdout=-1,
                                        stderr=subprocess.DEVNULL, text=True, env=client)
    cancel = run(["load", addr, "cancel", "9", "100", "2"])
    live = run(["live", addr, "8", "1000"])
    loads = ns["AGENT"]["a2a-live-100k"]
    records = {label: f"{W}/out/{label}.db" for label in loads}
    running = {label: ns["oha"](addr, s["connections"], s["rate"], 8, body=s["body"], path=s["path"],
                                threads=min(8, max(2, s["rate"] // 8000)), record=records[label])
               for label, s in loads.items()}
    if sampled:
        time.sleep(2.5)
        everyone = os.sched_getaffinity(0)
        os.sched_setaffinity(0, {SAMPLER})
        before, t0 = stats(server.pid), time.time()
        taken = sample(server.pid)
        after, t1 = stats(server.pid), time.time()
        os.sched_setaffinity(0, everyone)
        json.dump(dict(t=t1 - t0, before=before, after=after, samples=taken), open(f"{tag}.json", "w"),
                  separators=(",", ":"))
    with open(f"{W}/out/rows.tsv", "a") as rows:
        for label, process in running.items():
            got = ns["oha_row"](process, loads[label]["ok"])
            kept = ns["steady"](records[label])
            rows.write(f"{rnd}\t{placement}\t{name}\t{int(sampled)}\t{label}\t{kept['p50_us']}\t{kept['p99_us']}\t"
                       f"{kept['p999_us']}\t{got['per_s']:.0f}\t{got['failures']}\n")
    cancel.wait(60)
    live.communicate(timeout=60)
    assert live.returncode == 0, tag
    server.stdin.write("\n")
    server.stdin.close()
    server.stdout.read()
    assert server.wait(60) == 0, tag
    print(tag, time.strftime("%T"), flush=True)

names = list(servers)
for rnd in range(1, rounds + 1):
    if time.time() > stop_after:
        break
    k = (rnd - 1) % len(names)
    for name in (names[k:] + names[:k])[::1 if (rnd - 1) // len(names) % 2 == 0 else -1]:
        one(rnd, "mask", name)
        time.sleep(2)
    print("round", rnd, "done", flush=True)
