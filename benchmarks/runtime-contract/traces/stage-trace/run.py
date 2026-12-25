#!/usr/bin/env python3
"""`run.py OUTDIR ROUNDS [NAME=ENV=VALUE,...]...`: a2a-live-100k and combined-100k, unpinned. Each server is run three
ways each round: untouched with every load from oha, untouched with control and poll from the stamped client, and
instrumented with the stamped client. Each extra NAME adds a native server with those settings."""
import json, os, sqlite3, subprocess, sys, time
W = os.path.dirname(os.path.abspath(__file__))
out, rounds, extras = sys.argv[1], int(sys.argv[2]), sys.argv[3:]
os.makedirs(out, exist_ok=True)
# The loads and their shapes are the ones the benchmark's own script defines.
source = open(f"{W}/turul-http/benchmarks/rpc/ceiling.py").read()
cut = lambda a, b: source[source.index(a):source.index(b)]
os.environ["CONTROL_RATE"] = "500"
ns = {"os": os, "json": json, "sys": sys, "sqlite3": sqlite3, "subprocess": subprocess, "RATES": [100000], "DURATION": 8, "WARM": 2.0,
      "LOAD_CPUS": "", "pinned": lambda cpus, command: command}
exec(cut("ECHO = json.dumps(", "def environment("), ns)
exec(cut("def at(values", "def mixed("), ns)
exec(cut("def message(method", "def agent("), ns)
exec(cut("def oha(addr", "def case(generator"), ns)
CASES = {name: ns["AGENT"][name] for name in ("a2a-live-100k", "combined-100k")}
STAMPED = ("control", "poll")

servers = {"native": ("native", {}), "tokio": ("tokio", {}),
           "tokio-e7": ("tokio", {"TURUL_RT_TOKIO_EVENT_INTERVAL": "7"})}
for extra in extras:
    name, settings = extra.split("=", 1)
    servers[name] = ("native", dict(s.split("=", 1) for s in settings.split(",")))
base = {k: v for k, v in os.environ.items() if not k.startswith(("TURUL_", "METER", "CONTROL_RATE"))}

def one(case, rnd, name, mode):
    binary, extra = servers[name]
    loads = CASES[case]
    tag = f"{out}/{case}.{rnd}.{name}.{mode}"
    probe = mode == "probe"
    env = {**base, **extra, "TURUL_BACKEND": binary}
    if probe:
        env.update(TURUL_PROBE_OUT=tag, EPOLL_LOG=f"{tag}.epoll.tsv", LD_PRELOAD=f"{W}/bin/epoll.so")
    server = subprocess.Popen([f"{W}/{'bin' if probe else 'plain'}/{binary}", "serve", "4"], stdin=-1, stdout=-1,
                              text=True, env=env)
    addr = server.stdout.readline().split()[1]
    client = {**base, "TURUL_BACKEND": "tokio", "TURUL_RPC_CONNECT_MS": "1500"}
    run = lambda args: subprocess.Popen(args, stdout=-1, stderr=subprocess.DEVNULL, text=True, env=client)
    cancel = run([f"{W}/plain/tokio", "load", addr, "cancel", "9", "100", "2"])
    live = run([f"{W}/plain/tokio", "live", addr, "8", "1000"])
    records, running, own = {}, {}, {}
    for label, spec in loads.items():
        if mode != "oha" and label in STAMPED:
            own[label] = run([f"{W}/bin/stamped", addr, str(spec["rate"]), str(spec["connections"]), "8", "2",
                              spec["body"], f"{tag}.{label}.client.tsv"])
        else:
            records[label] = os.path.join(out, f"{label}.db")
            running[label] = ns["oha"](addr, spec["connections"], spec["rate"], 8, body=spec["body"], path=spec["path"],
                                       threads=min(8, max(2, spec["rate"] // 8000)), record=records[label])
    with open(f"{out}/oha.tsv", "a") as rows:
        for label, process in running.items():
            got = ns["oha_row"](process, loads[label]["ok"])
            kept = ns["steady"](records[label])
            rows.write(f"{case}\t{rnd}\t{name}\t{mode}\t{label}\t{kept['p50_us']}\t{kept['p99_us']}\t{got['per_s']:.0f}\t"
                       f"{got['failures']}\t{got['errors']}\n")
    for label, process in own.items():
        assert process.wait(60) == 0, (tag, label)
    cancel.wait(60)
    streamed, _ = live.communicate(timeout=60)
    with open(f"{out}/live.txt", "a") as said:
        said.write(f"{case}\t{rnd}\t{name}\t{mode}\t{live.returncode}\t{streamed.strip()}\n")
    server.stdin.write("\n")
    server.stdin.close()
    assert server.wait(60) == 0, tag
    print(tag, flush=True)

cells = [(name, mode) for name in servers for mode in ("oha", "stamped", "probe")]
for rnd in range(1, rounds + 1):
    for case in CASES:
        for name, mode in (cells if rnd % 2 else cells[::-1]):
            ns["drain"]() if "drain" in ns else None
            one(case, rnd, name, mode)
            time.sleep(2)
