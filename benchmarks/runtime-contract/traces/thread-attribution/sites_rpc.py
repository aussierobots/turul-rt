#!/usr/bin/env python3
"""`sites_rpc.py TURUL_HTTP_DIR SERVER SCRATCH_DIR OUT.tsv`: `sites.py`'s count on the rpc server of `turul-http`.

SERVER is that server with both backends and line tables; TURUL_HTTP_DIR holds its sources, for the request bodies.
`oha` offers streamed calls or plain ones at a fixed rate and `perf record` takes three samples of two seconds. The
stacks are read after every load has ended."""
import ast
import collections
import concurrent.futures
import json
import os
import pathlib
import re
import subprocess
import sys
import time

HTTP, SERVER, SCRATCH, OUT = pathlib.Path(sys.argv[1]), sys.argv[2], pathlib.Path(sys.argv[3]), sys.argv[4]
sites = (pathlib.Path(__file__).parent / "sites.py").read_text()
exec(sites[sites.index("WORKERS ="):sites.index("with open(OUT")])
# The load script runs its study when imported: take only the two bodies from its source.
bodies = {"json": json}
for node in ast.parse((HTTP / "benchmarks/rpc/ceiling.py").read_text()).body:
    if isinstance(node, ast.Assign) and getattr(node.targets[0], "id", "") in ("ECHO", "STREAM"):
        exec(compile(ast.Module([node], []), "ceiling.py", "exec"), bodies)

SAMPLES, SPAN = 3, 2
# name, path, body, requests a second, connections
LOADS = (("stream", "/rpc/stream", bodies["STREAM"], 19000, 128), ("read", "/rpc", bodies["ECHO"], 100000, 128))
ARMS = {"native": "native", "tokio": "tokio"}

taken = []
for load_name, path, body, rate, connections in LOADS:
    for arm, backend in ARMS.items():
        env = {k: v for k, v in os.environ.items() if not k.startswith("TURUL_")} | {"TURUL_BACKEND": backend}
        server = subprocess.Popen(["taskset", "-c", "0-3", SERVER, "serve", "4"], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, text=True, env=env)
        for line in server.stdout:
            if line.startswith("settings "):
                assert f"backend={backend}" in line, line
            if line.startswith("listening "):
                break
        report = SCRATCH / f"{load_name}-{arm}.oha"
        with open(report, "w", encoding="utf-8") as out:
            load = subprocess.Popen(["taskset", "-c", "6-11,18-23", "oha", "--no-tui", "--output-format", "json",
                                     "-z", "11s", "-q", str(rate), "-c", str(connections), "-m", "POST",
                                     "-H", "content-type: application/json", "-d", body,
                                     f"http://{line.split()[1]}{path}"], stdout=out)
            try:
                time.sleep(2.5)
                for sample in range(SAMPLES):
                    data = str(SCRATCH / f"{load_name}-{arm}-{sample}.data")
                    subprocess.run(["perf", "record", "-q", "-e", "context-switches", "-c", "1", "--call-graph",
                                    "dwarf,4096", "--user-regs=ax,bx,cx,dx,si,di,bp,sp,ip,flags,cs,ss,r8,r9,r10,r11,"
                                    "r12,r13,r14,r15", "-m", "64", "-o", data, "-p", str(server.pid), "--",
                                    "sleep", str(SPAN)], check=True, stderr=subprocess.DEVNULL)
                    taken.append((load_name, arm, sample, rate, data))
                    time.sleep(0.2)
                load.wait()
            finally:
                load.kill()
                load.wait()
                server.kill()
                server.wait()
        print(load_name, arm, "loaded", flush=True)


def count(entry):
    load_name, arm, sample, rate, data = entry
    text = subprocess.run(["perf", "script", "-i", data, "-F", "comm,tid,ip,sym,uregs"], check=True,
                          capture_output=True, text=True).stdout
    found = collections.Counter()
    for record in records_of(text):
        if record[0].startswith(WORKERS):
            frames = frames_of(record)
            waits = frames and frames[0].split(" (")[0] == "syscall"
            found[futex_of(record) if waits else kind(frames)] += 1
    os.remove(data)
    return load_name, arm, sample, rate, found


with open(OUT, "w", encoding="utf-8") as out, concurrent.futures.ThreadPoolExecutor(6) as pool:
    out.write("load\trate\tarm\tsample\tkind\tswitches\ta_request\n")
    for load_name, arm, sample, rate, found in pool.map(count, taken):
        for name, n in found.most_common():
            out.write(f"{load_name}\t{rate}\t{arm}\t{sample}\t{name}\t{n}\t{n / (rate * SPAN):.4f}\n")
