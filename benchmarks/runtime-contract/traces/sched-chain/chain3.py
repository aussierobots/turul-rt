#!/usr/bin/env python3
"""`wake.py TRACEDIR`: one row for each wake of a server worker in every *.perf under TRACEDIR, then migrations per wake by
condition at the wake, and Tokio's per-bin rates reweighted to native's mix of bins."""
import collections, glob, json, re, statistics as st, subprocess, sys
from concurrent.futures import ProcessPoolExecutor
LINE = re.compile(r"^\s*(.+?)\s+(\d+)\s+\[(\d+)\]\s+(\d+)\.(\d+):\s+sched:(\w+):\s+(.*)$")
SW = re.compile(r":(\d+) \[-?\d+\] (\S+) ==> .*:(\d+) \[-?\d+\]\s*$")
SERVER = (0, 1, 2, 3)

def run(path):
    who = json.load(open(path[:-5] + ".who.json"))
    server = {int(t): n for t, n in who["server"].items()}
    load = {int(t) for t in who["load"]}
    tokio = path.endswith("tokio-e7.perf")
    named = sorted(t for t, n in server.items() if n == ("tokio-rt-worker" if tokio else "turul-rt-native"))
    workers = set(named[-4:]); assert len(workers) == 4
    watcher = None if tokio else named[0]
    def kind(tid):
        if tid in workers: return "another worker"
        if tid == watcher: return "watcher"
        if server.get(tid) == "async-io": return "async-io"
        if tid in load: return "load generator"
        return "idle CPU" if tid == 0 else "other"
    current, state, cpu, slept, early, open_wake = {}, {}, {}, {}, {}, {}
    rows, start = [], None
    woken_by, issued = {}, collections.defaultdict(list)
    last_row = {}
    def wake(t, waker, waker_cpu, prev, now):
        on_prev = current.get(prev)
        row = dict(by=kind(waker), waker=waker, waker_cpu=waker_cpu, prev=prev, at=now,
                   busy=None if on_prev is None else on_prev != 0,
                   on=None if on_prev is None else "the waker itself" if on_prev == waker else "a server worker" if on_prev in workers else kind(on_prev) if on_prev else "nothing",
                   worker_there=any(w != t and state.get(w) in ("running", "waiting", "woken") and cpu.get(w) == prev
                                    for w in workers),
                   slept=now - slept[t] if t in slept else None,
                   idle=None if any(c not in current for c in SERVER) else any(current[c] == 0 for c in SERVER),
                   dest=prev, moved=False, delay=None,
                   wakee=t, waker_woken_by=woken_by.get(waker, (None, None))[0],
                   waker_woken_at=woken_by.get(waker, (None, None))[1], wakee_slept_at=slept.get(t),
                   waker_sleeps_after=None)
        row['wakers_own'] = last_row.get(waker)
        last_row[t] = row
        woken_by[t] = (waker, now)
        if waker in workers: issued[waker].append(row)
        state[t] = "woken"; cpu[t] = prev; open_wake[t] = row; rows.append(row)
    p = subprocess.Popen(["perf", "script", "-i", path, "-F", "comm,tid,cpu,time,event,trace"], stdout=subprocess.PIPE,
                         stderr=open(path + ".script.err", "w"), text=True)
    for line in p.stdout:
        m = LINE.match(line)
        if not m: continue
        _, tid, c, sec, frac, ev, rest = m.groups()
        tid, c, now = int(tid), int(c), int(sec) * 1_000_000 + int(frac[:6])
        start = start or now
        if ev == "sched_switch":
            sw = SW.search(rest)
            prev, ps, nxt = int(sw[1]), sw[2], int(sw[3])
            current[c] = nxt
            if prev in workers:
                cpu[prev] = c
                if ps.startswith("R"): state[prev] = "waiting"; early.pop(prev, None)
                else:
                    state[prev] = "sleeping"; slept[prev] = now
                    for row in issued.pop(prev, []): row["waker_sleeps_after"] = now - row["at"]
                    if prev in early:
                        waker, wc, target = early.pop(prev); wake(prev, waker, wc, target, now)
            if nxt in workers:
                if nxt in open_wake:
                    row = open_wake.pop(nxt); row["delay"] = now - row["at"]; row["dest"] = c
                state[nxt] = "running"; cpu[nxt] = c; early.pop(nxt, None)
        elif ev == "sched_waking":
            t = int(re.search(r"pid=(\d+)", rest)[1])
            if t in workers:
                target = int(re.search(r"target_cpu=(\d+)", rest)[1])
                if state.get(t) == "sleeping": wake(t, tid, c, target, now)
                elif state.get(t) == "running": early[t] = (tid, c, target)
        elif ev == "sched_migrate_task":
            t = int(re.search(r"pid=(\d+)", rest)[1])
            if t in workers:
                dest = int(re.search(r"dest_cpu=(\d+)", rest)[1]); cpu[t] = dest
                row = open_wake.get(t)
                if row and row["waker"] == tid and now - row["at"] <= 50: row["moved"] = True; row["dest"] = dest
    rc = p.wait()
    rows = [r for r in rows if r["at"] - start > 10_000]
    return path, rc, open(path + ".script.err").read().count("\n"), tokio, rows

SLEEPS = [(10, "<10us"), (50, "10-50us"), (200, "50-200us"), (1000, "0.2-1ms"), (10**12, ">1ms")]
def sleep_bin(v): return next(n for lim, n in SLEEPS if v < lim)

def main():
    with ProcessPoolExecutor(8) as ex:
        out = list(ex.map(run, sorted(glob.glob(f"{sys.argv[1]}/*.perf"))))
    for path, rc, err, *_ in out: print(path.split("/")[-1], "perf script rc", rc, "stderr lines", err)
    for tokio in (False, True):
        rows = [r for *_, t, rr in out if t == tokio for r in rr if r["by"] == "another worker" and r["busy"] is not None]
        print(f"== {'tokio-e7' if tokio else 'native'}: {len(rows)} wakes of a worker by a worker")
        busy = [r for r in rows if r["busy"] and r["worker_there"]]
        def how(r):
            own = r["wakers_own"] if r["on"] == "the waker itself" else None
            if r["on"] != "the waker itself": return "another worker (not the waker)"
            if own is None: return "waker: unknown"
            if own["dest"] != r["prev"]: return "waker: moved there since its wake (balancer)"
            if own["moved"]: return "waker: its own wake moved it there"
            return "waker: woke in place, so it shares this home CPU"
        c = collections.Counter(how(r) for r in busy)
        for k, v in c.most_common():
            print(f"  previous CPU held by a worker: {k}: {v} = {100*v/len(busy):.1f}% of those, {100*v/len(rows):.2f} points of all wakes")

if __name__ == "__main__":
    main()
