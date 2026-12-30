"""`stage_an.py OUT`: control requests' stages, per server: medians over runs of the median within a band of total time."""
import collections, glob, sys, numpy as np
out = sys.argv[1]
ORDER = ["send->epoll_return", "epoll_return->wake", "wake->poll", "poll->read", "read->written", "written->received"]
runs = collections.defaultdict(list)
for path in sorted(glob.glob(f"{out}/*.client.tsv")):
    rnd, arm, mode = path.split("/")[-1].split(".")[:3]
    c = np.loadtxt(path, dtype=np.int64, ndmin=2, skiprows=1)
    c = c[c[:, 1] < c[:, 1].max() - 500_000_000]
    total = (c[:, 2] - c[:, 1]) / 1e3
    got = dict(p50=np.percentile(total, 50), p99=np.percentile(total, 99), n=len(c))
    if mode == "probe":
        r = np.loadtxt(path.replace("client.tsv", "requests.tsv"), dtype=np.int64, skiprows=1)
        e = np.loadtxt(path.replace("client.tsv", "epoll.tsv"), dtype=np.int64, skiprows=1)
        e = e[e[:, 3] > 0]
        by = {t: np.sort(e[e[:, 0] == t, 2]) for t in np.unique(e[:, 0])}
        first = {}
        for row in r:
            first.setdefault(row[0], row)
        rows = []
        for _, sent, received in c:
            row = first.get(sent)
            if row is None:
                continue
            _, wake, waker, _, ready, poll, _, read, written, ahead, _ = row
            back = by.get(waker, np.array([]))
            i = np.searchsorted(back, wake, "right") - 1
            if i < 0 or back[i] < sent:
                continue
            stages = [back[i] - sent, wake - back[i], poll - wake, read - poll, written - read, received - written]
            rows.append([(received - sent) / 1e3] + [s / 1e3 for s in stages] + [ahead, ready])
        rows = np.array(rows)
        got["kept"] = len(rows) / len(c)
        for name, lo, hi in (("mid", 45, 55), ("tail", 98.5, 99.5)):
            a, b = np.percentile(rows[:, 0], [lo, hi])
            band = rows[(rows[:, 0] >= a) & (rows[:, 0] <= b)]
            got[name] = np.median(band[:, 1:], axis=0)
    runs[arm, mode].append(got)
med = lambda xs: np.median(np.array(xs), axis=0)
for (arm, mode), got in sorted(runs.items()):
    print(arm, mode, "n=%d p50=%.0f p99=%.0f [%.0f-%.0f]" % (len(got), med([g["p50"] for g in got]), med([g["p99"] for g in got]),
          min(g["p99"] for g in got), max(g["p99"] for g in got)), ("kept=%.2f" % med([g["kept"] for g in got])) if mode == "probe" else "")
    for name in ("mid", "tail") if mode == "probe" else ():
        v = med([g[name] for g in got])
        print(" ", name, " ".join(f"{k}={x:.0f}" for k, x in zip(ORDER + ["polls_ahead", "ready_at_wake"], v)))
