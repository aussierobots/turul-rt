import collections, glob, json, statistics as st, itertools
P, S = ["mask", "pinned", "none"], ["uncapped", "busy32", "tokio-e7"]
L = collections.defaultdict(dict)
fails = 0
for f in open("out/rows.tsv"):
    r, p, s, sampled, load, p50, p99, p999, per_s, fail = f.rstrip("\n").split("\t")
    L[p, s, load][int(r)] = (int(p50), int(p99), int(p999), int(sampled)); fails += int(fail)
rounds = sorted(set.intersection(*(set(v) for v in L.values())))
print("rounds", len(rounds), "failures", fails)
med = lambda v: f"{st.median(v):.0f} [{min(v)}-{max(v)}]"
cols = [(p, s) for p in P for s in S]
print("us, median [range]", *(f"{p}/{s}" for p, s in cols), sep="\t")
for load in ("poll", "send", "stream", "control"):
    for q, i in (("p50", 0), ("p99", 1), ("p999", 2)):
        for label, flag in (("all", (0, 1)), ("unsampled", (0,)), ("sampled", (1,))):
            if label != "all" and q != "p99": continue
            print(f"{load} {q} {label}", *(med([L[p, s, load][r][i] for r in rounds if L[p, s, load][r][3] in flag]) for p, s in cols), sep="\t")
M = collections.defaultdict(lambda: collections.defaultdict(list))
per_run = []
for p, s in cols:
    for path in sorted(glob.glob(f"out/*.{p}.{s}.json")):
        rnd = int(path.split("/")[1].split(".")[0])
        j = json.load(open(path)); dt = j["t"]
        name = "tokio-rt-worker" if s == "tokio-e7" else "turul-rt-native"
        workers = sorted(int(t) for t, v in j["after"].items() if v["name"] == name)[-4:]
        assert len(workers) == 4
        d = lambda t, k: j["after"][t][k] - j["before"][t][k]
        m = M[p, s]
        ws = [str(t) for t in workers]
        wait = sum(d(t, "wait") for t in ws); run = sum(d(t, "run") for t in ws)
        m["worker cpu (cores)"].append(run / 1e9 / dt)
        m["worker run-queue wait ms/s, 4 workers"].append(wait / 1e6 / dt)
        m["worker run-queue wait us per timeslice"].append(wait / 1e3 / sum(d(t, "slices") for t in ws))
        m["worst worker wait ms/s"].append(max(d(t, "wait") for t in ws) / 1e6 / dt)
        m["worker migrations /s"].append(sum(d(t, "moved") for t in ws) / dt)
        m["worker voluntary switches /s"].append(sum(d(t, "voluntary") for t in ws) / dt)
        m["worker involuntary switches /s"].append(sum(d(t, "involuntary") for t in ws) / dt)
        others = [t for t in j["after"] if int(t) not in workers and t in j["before"]]
        m["other threads run-queue wait ms/s"].append(sum(d(t, "wait") for t in others) / 1e6 / dt)
        m["other threads cpu (cores)"].append(sum(d(t, "run") for t in others) / 1e9 / dt)
        n = len(j["samples"]); c = collections.Counter(); wset = set(workers)
        for row in j["samples"]:
            r = [(cpu) for tid, running, cpu in row if running and tid in wset]
            o = [cpu for tid, running, cpu in row if running and tid not in wset]
            shared = len(r) - len(set(r))
            c["running"] += len(r)
            c["two+"] += len(r) >= 2
            if shared:
                c["ww"] += 1
                space = set(range(4)) if p != "none" else set(range(24))
                c["ww_idle"] += bool(space - set(r) - set(o))
            c["wo"] += bool(set(r) & set(o))
            c["sib"] += any(a != b and a % 12 == b % 12 for a, b in itertools.combinations(r, 2))
            c["split"] += len({cpu % 12 // 6 for cpu in r}) == 2
        m["samples"].append(n)
        m["workers runnable, mean"].append(c["running"] / n)
        m["% samples two or more workers runnable"].append(100 * c["two+"] / n)
        m["% samples two runnable workers on one CPU"].append(100 * c["ww"] / n)
        m["% samples that and another server CPU has no runnable server thread"].append(100 * c["ww_idle"] / n)
        m["% samples a runnable worker shares a CPU with a runnable other server thread"].append(100 * c["wo"] / n)
        m["% samples two runnable workers on SMT siblings"].append(100 * c["sib"] / n)
        m["% samples runnable workers on both dies"].append(100 * c["split"] / n)
        per_run.append((p, s, rnd, L[p, s, "poll"][rnd][1], wait / 1e6 / dt, 100 * c["ww"] / n))
print("== scheduler, sampled rounds, median", *(f"{p}/{s}" for p, s in cols), sep="\t")
for k in M[cols[0]]:
    print(k, *(f"{st.median(M[c][k]):.2f}" for c in cols), sep="\t")
print("== per run: placement server round poll_p99 wait_ms_s shared_pct")
for row in per_run:
    if row[1] == "uncapped": print(*row[:4], f"{row[4]:.1f}", f"{row[5]:.2f}", sep="\t")
