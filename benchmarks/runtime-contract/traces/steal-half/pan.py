import collections, glob, numpy as np
S = ["handoff7-one", "handoff7-half", "slots7-one", "slots7-half", "native"]
def run(tag):
    p = np.fromfile(f"{tag}.polls.bin", dtype="<u8").reshape(-1, 7).astype(np.int64)
    sec = p[:, 2] // 10**9
    ids, n = np.unique(sec, return_counts=True)
    b = ids[n > n.max() * 0.7]
    w = p[(p[:, 0] >= (b[0] + 2) * 10**9) & (p[:, 2] < b[-1] * 10**9)]
    return (w[:, 2] - w[:, 0]) / 1e3, w[:, 4]
def pct(h, q):
    keys = sorted(h); total = sum(h.values()); seen = 0
    for k in keys:
        seen += h[k]
        if seen >= q * total:
            return k
print(*S, sep="\t")
res = {}
for s in S:
    delays, ahead, hist, per = [], [], collections.defaultdict(collections.Counter), []
    for path in sorted(glob.glob(f"pout/*.{s}.polls.bin") + glob.glob(f"dout/*.{s}.polls.bin")):
        tag = path[:-len(".polls.bin")]
        d, a = run(tag); delays.append(d); ahead.append(a); per.append(np.percentile(d, 99))
        for line in open(f"{tag}.seen.tsv"):
            k, v, c = line.split("\t"); hist[k][int(v)] += int(c)
    d, a = np.concatenate(delays), np.concatenate(ahead)
    res[s] = dict(d=d, a=a, h=hist, per=per)
    with open(f"hist.{s}.tsv", "w") as out:
        for k, h in hist.items():
            out.writelines(f"{k}\t{v}\t{c}\n" for v, c in sorted(h.items()))
        us, c = np.unique(d.astype(int), return_counts=True)
        out.writelines(f"wake_to_poll_us\t{v}\t{n}\n" for v, n in zip(us, c))
def row(label, f):
    print(label, *(f(res[s]) for s in S), sep="\t")
row("wake->poll us p50/p99/p99.9", lambda r: "/".join(f"{x:.0f}" for x in np.percentile(r["d"], [50, 99, 99.9])))
row("wake->poll p99 per run", lambda r: ",".join(f"{x:.0f}" for x in r["per"]))
row("tasks ahead p50 of all / of slowest 1%", lambda r: f"{np.median(r['a']):.0f}/{np.median(r['a'][r['d']>np.percentile(r['d'],99)]):.0f}")
for k, name in (("depth", "queue depth at push"), ("asleep", "idle workers at push")):
    row(f"{name} p50/p99, mean", lambda r: f"{pct(r['h'][k],.5)}/{pct(r['h'][k],.99)}, {sum(v*c for v,c in r['h'][k].items())/sum(r['h'][k].values()):.2f}")
row("share of pushes with no idle worker", lambda r: f"{100*r['h']['asleep'][0]/sum(r['h']['asleep'].values()):.0f}%")
for r in res.values(): r["h"]["moved"] = r["h"]["moved"] or {1: 0}
row("successful steals per run", lambda r: f"{sum(r['h']['moved'].values())/len(r['per']):.0f}")
row("tasks moved per steal mean/p99", lambda r: f"{sum(v*c for v,c in r['h']['moved'].items())/sum(r['h']['moved'].values()):.2f}/{pct(r['h']['moved'],.99)}")
row("tasks moved by stealing per push", lambda r: f"{sum(v*c for v,c in r['h']['moved'].items())/sum(r['h']['depth'].values()):.2f}")
