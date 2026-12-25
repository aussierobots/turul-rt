import glob, json, statistics as st, collections
for p in ("mask", "none"):
    for s in ("uncapped", "busy32", "tokio-e7"):
        stay, tot, gaps = 0, 0, collections.Counter()
        for path in glob.glob(f"out/*.{p}.{s}.json"):
            j = json.load(open(path))
            name = "tokio-rt-worker" if s == "tokio-e7" else "turul-rt-native"
            w = set(sorted(int(t) for t, v in j["after"].items() if v["name"] == name)[-4:])
            prev = set()
            for row in j["samples"]:
                on = collections.defaultdict(list)
                for tid, running, cpu in row:
                    if running and tid in w: on[cpu].append(tid)
                now = {(cpu, frozenset(v)) for cpu, v in on.items() if len(v) > 1}
                tot += len(prev); stay += len(prev & now); prev = now
        print(p, s, f"shared-CPU pairs still shared 2 ms later: {100*stay/max(tot,1):.1f}% of {tot}")
