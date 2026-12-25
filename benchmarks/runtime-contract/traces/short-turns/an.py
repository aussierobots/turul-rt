import collections, glob, json, re, statistics as s
S = ["native", "tasks7", "slots7", "tokio-e7"]
med = lambda v: f"{s.median(v):.0f} [{min(v):.0f}-{max(v):.0f}]"
d = collections.defaultdict(list)
for l in open("out/oha.tsv"):
    f = l.rstrip("\n").split("\t")
    for k, i in (("p50", 4), ("p99", 5), ("p999", 6)):
        d[f[3], k, f[2], f[1]].append(float(f[i]))
    d[f[3], "fail", f[2], f[1]].append(float(f[8]))
print("failures", sum(sum(v) for k, v in d.items() if k[1] == "fail"))
print("== latency us, median [min-max] over rounds:", *S)
for load in ("send", "stream", "poll", "control", "tool"):
    for k in ("p50", "p99", "p999"):
        for mode in ("plain", "measured"):
            print(load, k, mode, *(med(d[load, k, mode, n]) for n in S), sep="\t")
m = collections.defaultdict(list)
for n in S:
    for path in sorted(glob.glob(f"out/*.{n}.measured.threads.json")):
        tag = path[:-len(".threads.json")]
        j = json.load(open(path))
        dt = j["t1"] - j["t0"]
        groups = collections.defaultdict(lambda: collections.Counter())
        names = collections.Counter(v["name"] for v in j["after"].values())
        for tid, v in j["after"].items():
            b = j["before"].get(tid)
            if not b or v["slices"] == b["slices"]:
                continue
            run = (v["run"] - b["run"]) / 1e9 / dt
            g = "worker" if run > 0.15 else "other"
            for k in ("run", "wait", "slices", "voluntary", "involuntary"):
                groups[g][k] += v[k] - b[k]
            groups[g]["n"] += 1
        for g, c in groups.items():
            m[g + " threads busy", n].append(c["n"])
            m[g + " cpu cores", n].append(c["run"] / 1e9 / dt)
            m[g + " run-queue wait us per slice", n].append(c["wait"] / max(c["slices"], 1) / 1e3)
            m[g + " run-queue wait ms per s", n].append(c["wait"] / 1e6 / dt)
            m[g + " voluntary switches /s", n].append(c["voluntary"] / dt)
            m[g + " involuntary switches /s", n].append(c["involuntary"] / dt)
        for line in open(f"{tag}.perf"):
            f = line.split(";")
            if len(f) > 2 and f[2] in ("context-switches", "cpu-migrations"):
                m["perf " + f[2] + " /s", n].append(float(f[0]) / 5)
        rows = [list(map(int, l.split("\t"))) for l in open(f"{tag}.epoll.tsv").read().split("\n")[1:] if l]
        lo, hi = int(j["t0"]) + 1, int(j["t1"])
        for z, label in ((0, "epoll blocking"), (1, "epoll zero-timeout")):
            sel = [r for r in rows if r[2] == z and lo <= r[1] < hi]
            calls, ns, ev = (sum(r[i] for r in sel) for i in (3, 4, 5))
            m[label + " calls /s", n].append(calls / (hi - lo))
            m[label + " time inside ms per s", n].append(ns / 1e6 / (hi - lo))
            m[label + " events per call", n].append(ev / max(calls, 1))
        said = open(f"{tag}.server").read()
        c = dict(re.findall(r"(\w+)=([\d,\-]+)", said))
        served = int(c.get("served", 0))
        for k in ("ran", "stolen", "queued_in_slot", "queued_locally", "queued_shared", "wake_requests", "wake_ups", "slept", "woken_for_nothing", "watcher_looks"):
            if k in c and c[k].isdigit():
                m["per request: " + k, n].append(int(c[k]) / served)
print("== counters and kernel, median [min-max]:", *S)
for key in dict.fromkeys(k for k, _ in m):
    vals = [m.get((key, n)) for n in S]
    fmt = (lambda v: f"{s.median(v):.3f}") if key.startswith("per request") or "per call" in key else (lambda v: f"{s.median(v):.1f} [{min(v):.1f}-{max(v):.1f}]")
    print(key, *(fmt(v) if v else "-" for v in vals), sep="\t")
