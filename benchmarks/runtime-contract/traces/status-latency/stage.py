#!/usr/bin/env python3
"""`stage.py OUT ROUNDS`: a2a-live-50k on four CPUs, control requests from the stamped client. Each server runs
untouched (`plain`) and with the server-side probe and the epoll_wait shim (`probe`)."""
import json, os, subprocess, sys, time
W = os.path.dirname(os.path.abspath(__file__))
out, rounds = sys.argv[1], int(sys.argv[2])
os.makedirs(out, exist_ok=True)
LOAD, SERVER = "6,18,7,19,8,20,9,21,10,22,11,23", "0,1,2,3"
loads = json.load(open(f"{W}/loads.json"))
N = "TURUL_RT_NATIVE_"
servers = {"native": ("native", {}),
           "tuned": ("native", {N + "TURN": "tasks:7", N + "BUSY_EVENTS": "32", N + "NEXT_TASK_SLOT": "shared",
                                N + "NEXT_TASK_NEWEST": "yes"}),
           "tokio-tuned": ("tokio", {"TURUL_RT_TOKIO_EVENT_INTERVAL": "7", "TURUL_RT_TOKIO_GLOBAL_QUEUE_INTERVAL": "7"})}
base = {k: v for k, v in os.environ.items() if not k.startswith(("TURUL_", "METER"))}
client = {**base, "TURUL_BACKEND": "tokio"}
def run(args):
    return subprocess.Popen(["taskset", "-c", LOAD, *args], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=client)
def one(rnd, name, mode):
    backend, extra = servers[name]
    probe = mode == "probe"
    tag = f"{out}/{rnd}.{name}.{mode}"
    env = {**base, **extra, "TURUL_BACKEND": backend}
    if probe:
        env.update(TURUL_PROBE_OUT=tag, EPOLL_LOG=f"{tag}.epoll.tsv", LD_PRELOAD=f"{W}/bin/epoll.so")
    server = subprocess.Popen(["taskset", "-c", SERVER, f"{W}/bin/probe" if probe else f"{W}/bin/plain", "serve", "4"],
                              stdin=-1, stdout=-1, text=True, env=env)
    said = []
    while (line := server.stdout.readline().split()) and line[0] != "listening":
        said = line
    addr = line[1]
    load = f"{W}/bin/plain"
    others = [run([load, "load", addr, "cancel", "13", "100", "2"]), run([load, "live", addr, "12.5", "1000", "4"])]
    for label, spec in loads.items():
        if label == "control":
            others.append(run([f"{W}/bin/stamped", addr, str(spec["rate"]), str(spec["connections"]), "13", "4",
                               spec["body"], f"{tag}.client.tsv"]))
        else:
            others.append(run(["oha", "--no-tui", "-z", "13s", "-c", str(spec["connections"]), "-q", str(spec["rate"]),
                               "--latency-correction", "-m", "POST", "-d", spec["body"], "-H",
                               "content-type: application/json", "--worker-threads", "4", "--output-format", "json",
                               "--wait-ongoing-requests-after-deadline", f"http://{addr}{spec['path']}"]))
    for label, process in zip(["cancel", "live", *loads], others):
        said_by, _ = process.communicate(timeout=60)
        if process.returncode:
            raise SystemExit(f"{tag} {label} failed")
    server.stdin.write("\n")
    server.stdin.close()
    server.stdout.read()
    assert server.wait(60) == 0, tag
for rnd in range(1, rounds + 1):
    cells = [(n, m) for n in servers for m in ("plain", "probe")]
    k = (rnd - 1) % len(cells)
    for name, mode in cells[k:] + cells[:k]:
        one(rnd, name, mode)
        time.sleep(1)
    print("round", rnd, flush=True)
