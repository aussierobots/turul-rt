import collections, glob, numpy as np
S = ["native", "tasks7", "slots7", "tokio-e7"]
CLASSES = ["busy look", "blocking wait", "a running task", "a thread that polls nothing"]
def per_run(tag):
    p = np.fromfile(f"{tag}.polls.bin", dtype="<u8").reshape(-1, 7).astype(np.int64)
    e = np.loadtxt(f"{tag}.epoll.tsv", dtype=np.int64, skiprows=1)  # tid in out events timeout
    sec = p[:, 2] // 1_000_000_000
    ids, n = np.unique(sec, return_counts=True)
    busy = ids[n > n.max() * 0.7]
    lo, hi = (busy[0] + 2) * 1_000_000_000, busy[-1] * 1_000_000_000
    w = p[(p[:, 0] >= lo) & (p[:, 2] < hi)]
    cls = np.full(len(w), 2)
    since = np.full(len(w), -1)
    for tid in np.unique(w[:, 1]):
        mine = w[:, 1] == tid
        calls = e[(e[:, 0] == tid) & (e[:, 3] > 0)]
        calls = calls[np.argsort(calls[:, 2])]
        starts = np.sort(p[p[:, 3] == tid, 2])
        wakes = w[mine, 0]
        i = np.searchsorted(calls[:, 2], wakes, "right") - 1
        c = np.full(len(wakes), 2)
        d = np.full(len(wakes), -1)
        if len(calls):
            back = calls[np.maximum(i, 0), 2]
            # no task began on the thread between the return and the wake: the wake is the return's dispatch
            began = np.searchsorted(starts, wakes, "right") - np.searchsorted(starts, back, "right")
            direct = (i >= 0) & (began == 0)
            c[direct] = np.where(calls[i[direct], 4] == 0, 0, 1)
            d[direct] = wakes[direct] - back[direct]
        if not len(starts):
            c[c == 2] = 3
        cls[mine], since[mine] = c, d
    looks = e[(e[:, 1] >= lo) & (e[:, 1] < hi) & (e[:, 3] > 0)]
    batch = [looks[looks[:, 4] == 0, 3].mean() if (looks[:, 4] == 0).any() else 0, looks[looks[:, 4] != 0, 3].mean()]
    return dict(delay=(w[:, 2] - w[:, 0]) / 1e3, cls=cls, ahead=w[:, 4], since=since / 1e3,
                moved=(w[:, 5] == 1) & (w[:, 1] != w[:, 3]), kind=w[:, 6],
                names=open(f"{tag}.names").read().split("\n"), batch=batch)
data, tail_by_run = {}, collections.defaultdict(list)
for n in S:
    runs = [per_run(path[:-len(".polls.bin")]) for path in sorted(glob.glob(f"out/*.{n}.probe.polls.bin"))]
    for r in runs:
        tail_by_run[n].append((np.percentile(r["delay"], 50), np.percentile(r["delay"], 99)))
    data[n] = {k: np.concatenate([r[k] for r in runs]) for k in ("delay", "cls", "ahead", "since", "moved")}
    data[n]["batch"] = np.mean([r["batch"] for r in runs], axis=0)
pc = lambda v, *q: " / ".join(f"{x:.0f}" for x in np.percentile(v, q)) if len(v) else "-"
def row(label, f):
    print(label, *(f(data[n]) for n in S), sep="\t")
print("columns:", *S, sep="\t")
row("externally woken polls", lambda d: f"{len(d['delay'])}")
row("wake->poll us p50 / p99 / p99.9, all", lambda d: pc(d["delay"], 50, 99, 99.9))
print("wake->poll p99 per run, median [min-max]", *(f"{np.median([b for _, b in tail_by_run[n]]):.0f} [{min(b for _, b in tail_by_run[n]):.0f}-{max(b for _, b in tail_by_run[n]):.0f}]" for n in S), sep="\t")
row("events per returning call: looks, blocking", lambda d: f"{d['batch'][0]:.1f}, {d['batch'][1]:.1f}")
row("share of polls moved off the waking worker", lambda d: f"{100*d['moved'].mean():.0f}%")
for i, c in enumerate(CLASSES):
    print(f"-- woken by {c}")
    row("  share of polls", lambda d: f"{100*(d['cls']==i).mean():.1f}%")
    row("  wake->poll p50 / p99", lambda d: pc(d["delay"][d["cls"] == i], 50, 99))
    row("  moved to another worker", lambda d: f"{100*d['moved'][d['cls']==i].mean():.0f}%" if (d['cls']==i).any() else "-")
    row("  tasks ahead on polling thread p50 / p99", lambda d: pc(d["ahead"][d["cls"] == i], 50, 99))
    if i < 2:
        row("  epoll_return->wake p50 / p99", lambda d: pc(d["since"][d["cls"] == i], 50, 99))
    row("  wake->poll p99, moved", lambda d: pc(d["delay"][(d["cls"] == i) & d["moved"]], 99))
    row("  wake->poll p99, stayed", lambda d: pc(d["delay"][(d["cls"] == i) & ~d["moved"]], 99))
print("-- the slowest 1% of wake->poll (each server's own p99 as threshold)")
def tail(d):
    return d["delay"] > np.percentile(d["delay"], 99)
for i, c in enumerate(CLASSES):
    row(f"  share woken by {c}", lambda d: f"{100*(d['cls'][tail(d)]==i).mean():.0f}%")
row("  share moved", lambda d: f"{100*d['moved'][tail(d)].mean():.0f}%")
row("  tasks ahead on polling thread p50", lambda d: pc(d["ahead"][tail(d)], 50))
row("  share with no task ahead", lambda d: f"{100*(d['ahead'][tail(d)]==0).mean():.0f}%")
print("-- how many polls exceed 100, 250, 500 us, share by waker class")
for limit in (100, 250, 500):
    row(f"  over {limit} us: share of all polls", lambda d: f"{100*(d['delay']>limit).mean():.2f}%")
    for i, c in enumerate(CLASSES[:3]):
        row(f"    of which {c}", lambda d: f"{100*(d['cls'][d['delay']>limit]==i).mean():.0f}%")
