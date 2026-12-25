import collections, glob, json, statistics as st
A = ["asis", "watch100ms", "never", "mio", "reactor", "tokio-e7"]
L = collections.defaultdict(dict); fails = 0
for f in open("out/rows.tsv"):
    r, p, s, _, load, p50, p99, p999, per_s, fail = f.rstrip("\n").split("\t")
    L[s, load][int(r)] = (int(p50), int(p99), int(p999)); fails += int(fail)
rounds = sorted(set.intersection(*(set(v) for v in L.values())))
print("rounds", len(rounds), "failures", fails)
print("median [range]", *A, sep="\t")
for load in ("poll", "send", "stream"):
    for q, i in (("p50", 0), ("p99", 1), ("p999", 2)):
        print(f"{load} {q}", *(f"{st.median(v):.0f} [{min(v)}-{max(v)}]" for v in ([L[a, load][r][i] for r in rounds] for a in A)), sep="\t")
M, T = {}, {}
for a in A:
    m = M[a] = collections.defaultdict(list); threads = collections.defaultdict(lambda: collections.defaultdict(list))
    for path in glob.glob(f"out/*.mask.{a}.json"):
        if int(path.split("/")[1].split(".")[0]) not in rounds: continue
        j = json.load(open(path)); dt = j["t"]
        wname = "tokio-rt-worker" if a == "tokio-e7" else "turul-rt-native"
        named = sorted(int(t) for t, v in j["after"].items() if v["name"] == wname)
        workers = named[-4:]; ws = set(workers)
        label = {int(t): ("worker" if int(t) in ws else "watcher" if v["name"] == wname else v["name"]) for t, v in j["after"].items()}
        d = lambda t, k: j["after"][str(t)][k] - j["before"][str(t)][k]
        m["worker migrations /s"].append(sum(d(t, "moved") for t in workers) / dt)
        m["worker run-queue wait ms/s"].append(sum(d(t, "wait") for t in workers) / 1e6 / dt)
        m["worker voluntary switches /s"].append(sum(d(t, "voluntary") for t in workers) / dt)
        m["worker involuntary switches /s"].append(sum(d(t, "involuntary") for t in workers) / dt)
        m["worker cpu cores"].append(sum(d(t, "run") for t in workers) / 1e9 / dt)
        by = collections.defaultdict(lambda: collections.Counter())
        for t in j["after"]:
            if int(t) in ws or t not in j["before"]: continue
            c = by[label[int(t)]]
            for k in ("slices", "wait", "moved", "run"): c[k] += d(int(t), k)
        for name, c in by.items():
            threads[name]["timeslices /s"].append(c["slices"] / dt); threads[name]["cpu cores"].append(c["run"] / 1e9 / dt)
            threads[name]["wait ms/s"].append(c["wait"] / 1e6 / dt); threads[name]["migrations /s"].append(c["moved"] / dt)
        n = len(j["samples"]); c = collections.Counter(); prev = None
        for row in j["samples"]:
            at = {tid: (run, cpu) for tid, run, cpu in row}
            r = [at[t][1] for t in workers if at[t][0]]
            c["ww"] += len(r) != len(set(r)); c["run"] += len(r)
            if prev:
                for t in workers:
                    old, new = prev[t][1], at[t][1]
                    moved = old != new
                    c["moved" if moved else "stayed"] += 1
                    seen = {label[x] for snap in (prev, at) for x, (run, cpu) in snap.items() if x != t and run and cpu == old}
                    for name in seen:
                        c["near", "moved" if moved else "stayed", name] += 1
            prev = at
        m["% samples two runnable workers on one CPU"].append(100 * c["ww"] / n)
        for name in sorted(set(label.values())):
            for kind in ("moved", "stayed"):
                m[f"% of {kind} worker-intervals with a runnable {name} on the old CPU"].append(100 * c["near", kind, name] / max(c[kind], 1))
    T[a] = threads
print("== median", *A, sep="\t")
for k in dict.fromkeys(k for a in A for k in M[a]):
    print(k, *(f"{st.median(M[a][k]):.2f}" if M[a].get(k) else "-" for a in A), sep="\t")
print("== other threads, median")
for a in A:
    for name, v in T[a].items():
        print(a, name, *(f"{k}={st.median(x):.3f}" for k, x in v.items()), sep="\t")
