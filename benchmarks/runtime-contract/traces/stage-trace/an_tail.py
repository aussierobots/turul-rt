#!/usr/bin/env python3
"""`an.py OUTDIR`: stage and task tables from the rows of run.py."""
import collections, csv, glob, os, re, sys
out = sys.argv[1]
q = lambda v, f: v[min(len(v) - 1, int(len(v) * f))]
import bisect
runs = collections.defaultdict(list)
cells = collections.defaultdict(lambda: collections.defaultdict(list))
near = collections.defaultdict(lambda: collections.defaultdict(list))
reactor = collections.defaultdict(lambda: collections.defaultdict(list))
ORDER = ["send->epoll_return", "epoll_return->wake", "send->wake", "wake->poll", "send->poll", "poll->read",
         "read->written", "written->received"]

def rows_of(path):
    return [l.split("\t") for l in open(path).read().split("\n")[1:] if l]

for path in sorted(glob.glob(f"{out}/*.client.tsv")):
    case, rnd, name, mode, load = os.path.basename(path).split(".")[:5]
    rows = [tuple(map(int, r)) for r in rows_of(path)]
    total = sorted((r - s) / 1e3 for _, s, r in rows)
    sched = sorted((r - a) / 1e3 for a, _, r in rows)
    runs[case, load, name, mode].append((q(total, .5), q(total, .99), q(sched, .5), q(sched, .99), len(rows)))
    if mode != "probe":
        continue
    tag = f"{out}/{case}.{rnd}.{name}.probe"
    server = {int(r[0]): tuple(map(int, r[1:])) for r in rows_of(f"{tag}.requests.tsv")}
    returns = collections.defaultdict(list)
    for tid, _, back, events, _ in rows_of(f"{tag}.epoll.tsv"):
        if int(events) > 0:
            returns[int(tid)].append(int(back))
    for v in returns.values():
        v.sort()
    c = cells[case, load, name]
    chains = []
    for _, sent, received in rows:
        if sent not in server:
            c["unjoined"].append(1)
            continue
        wake, by, ahead, ready, poll, poller, read, written, own_ahead, by_worker = server[sent]
        stages = {}
        if wake >= sent:
            back = returns.get(by, [])
            i = bisect.bisect_right(back, wake) - 1
            if i >= 0 and back[i] >= sent:
                stages["send->epoll_return"] = back[i] - sent
                stages["epoll_return->wake"] = wake - back[i]
            else:
                stages["send->wake"] = wake - sent
            stages["wake->poll"] = poll - wake
            c["#polls_between_wake_and_poll"].append(ahead)
            c["#ready_at_wake"].append(ready)
            c["#polls_between_on_polling_thread(proxy)"].append(own_ahead)
            c["#woken_by_non_worker"].append(int(not by_worker))
            if by_worker:
                c["#polled_on_another_worker(proxy_for_stolen)"].append(int(by != poller))
        else:
            stages["send->poll"] = poll - sent
        stages.update({"poll->read": read - poll, "read->written": written - read, "written->received": received - written})
        stages = {k: v / 1e3 for k, v in stages.items()}
        for k, v in stages.items():
            c[k].append(v)
        c["total"].append((received - sent) / 1e3)
        chains.append(((received - sent) / 1e3, tuple(k for k in ORDER if k in stages), stages))
    chains.sort(key=lambda x: x[0])
    for total_us, shape, stages in chains[int(len(chains) * .985):int(len(chains) * .995)]:
        near[case, load, name][shape].append(stages)

for path in sorted(glob.glob(f"{out}/*.probe.epoll.tsv")):
    case, rnd, name = os.path.basename(path).split(".")[:3]
    every = sorted((int(a), int(b), int(t), int(n), int(z)) for t, a, b, n, z in rows_of(path))
    assert every, f"the shim saw nothing from {name}"
    calls = [c[:4] for c in every]
    stamps = [int(r[0]) for r in rows_of(path.replace("epoll", "requests"))]
    low, high = min(stamps), max(stamps)
    events = sorted([(a, 1) for a, _, _, _ in calls] + [(b, -1) for _, b, _, _ in calls])
    inside, last, unwatched = 0, low, []
    for at, change in events:
        if inside == 0 and low <= at <= high and at > last:
            unwatched.append((at - last) / 1e3)
        inside += change
        if inside == 0:
            last = max(at, low)
    r = reactor[case, name]
    looks = [(a, b, n) for a, b, _, n, z in every if z == 0 and low <= a <= high]
    r["zero-timeout calls a second"].append(len(looks) * 1e9 / (high - low))
    r["zero-timeout call us"] += [(b - a) / 1e3 for a, b, _ in looks]
    r["zero-timeout events"] += [n for _, _, n in looks]
    r["no thread in epoll_wait, gap us"] += unwatched
    r["share of window with no thread in epoll_wait"].append(sum(unwatched) * 1e3 / (high - low))
    for a, b, _, n, z in every:
        if low <= a <= high and z != 0:
            r["epoll_wait us"].append((b - a) / 1e3)
            r["events a return"].append(n)

print("== client, us: median over runs [min-max]; from send p50 p99; from schedule p50 p99")
for key, v in sorted(runs.items()):
    cols = []
    for i in range(4):
        x = sorted(r[i] for r in v)
        cols.append(f"{x[len(x)//2]:.0f} [{x[0]:.0f}-{x[-1]:.0f}]")
    print(*key, *cols, f"n={len(v)} rows={sum(r[4] for r in v)}", sep="\t")
print("== stages of all joined requests, pooled: case load server stage n mean p50 p99")
for key, stages in sorted(cells.items()):
    for stage, v in sorted(stages.items()):
        v.sort()
        print(*key, stage, len(v), f"{sum(v)/len(v):.2f}", f"{q(v,.5):.1f}", f"{q(v,.99):.1f}", sep="\t")
print("== requests between p45 and p55 of each run: case load server share-with-this-chain stage=mean-us")
for key, shapes in sorted(near.items()):
    n = sum(len(v) for v in shapes.values())
    for shape, v in sorted(shapes.items(), key=lambda x: -len(x[1]))[:3]:
        print(*key, f"{100*len(v)/n:.0f}%", " ".join(f"{k}={sum(s[k] for s in v)/len(v):.1f}" for k in shape), sep="\t")
print("== reactor (epoll_wait through a shim; the async-io thread is not seen; blocking calls unless said): case server measure n mean p50 p99")
for key, measures in sorted(reactor.items()):
    for m, v in measures.items():
        v.sort()
        print(*key, m, len(v), f"{sum(v)/len(v):.3f}", f"{q(v,.5):.2f}", f"{q(v,.99):.2f}", sep="\t")
tasks = collections.defaultdict(collections.Counter)
for path in glob.glob(f"{out}/*.hist.tsv"):
    rate, _, name = os.path.basename(path).split(".")[:3]
    for row in csv.reader(open(path), delimiter="\t"):
        if row[0] != "task":
            tasks[rate, name, row[0], row[1]][int(row[2])] += int(row[3])
short = {}
def label(t):
    if t.startswith("response_"):
        return t
    if t not in short:
        short[t] = f"T{len(short)}"
    return short[t]
print("== per task (bucket floors; ns as us except counts): case server task stage n p50 p99")
for (rate, name, task, stage), h in sorted(tasks.items()):
    n = sum(h.values())
    def at(f):
        seen = 0
        for value in sorted(h):
            seen += h[value]
            if seen > n * f:
                return value
        return max(h)
    scale = 1 if stage in ("writes", "flushes", "bytes", "polls_between", "ready_at_wake", "other_thread") else 1e3
    print(rate, name, label(task), stage, n, f"{at(.5)/scale:.1f}", f"{at(.99)/scale:.1f}", sep="\t")
print("== task names")
for t, s in short.items():
    print(s, t, sep="\t")
