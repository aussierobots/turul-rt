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
    def wake(t, waker, waker_cpu, prev, now):
        on_prev = current.get(prev)
        row = dict(by=kind(waker), waker=waker, waker_cpu=waker_cpu, prev=prev, at=now,
                   busy=None if on_prev is None else on_prev != 0,
                   on=None if on_prev is None else "the waker itself" if on_prev == waker else "a server worker" if on_prev in workers else kind(on_prev) if on_prev else "nothing",
                   worker_there=any(w != t and state.get(w) in ("running", "waiting", "woken") and cpu.get(w) == prev
                                    for w in workers),
                   slept=now - slept[t] if t in slept else None,
                   idle=None if any(c not in current for c in SERVER) else any(current[c] == 0 for c in SERVER),
                   dest=prev, moved=False, delay=None)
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
    arms = {a: [r for *_, t, rows in out if t == a for r in rows] for a in (False, True)}
    for a, rows in arms.items():
        name = "tokio-e7" if a else "native"
        known = [r for r in rows if None not in (r["busy"], r["idle"], r["slept"])]
        print(f"== {name}: {len(rows)} wakes, {len(rows)-len(known)} with a condition unknown")
        for by in sorted({r["by"] for r in known}):
            s = [r for r in known if r["by"] == by]
            d = sorted(r["delay"] for r in s if r["delay"] is not None)
            sl = sorted(r["slept"] for r in s)
            q = lambda v, f: v[int(f * (len(v) - 1))] if v else 0
            print(f"  {by}: n={len(s)} moved={100*st.mean(r['moved'] for r in s):.2f}% prev_busy={100*st.mean(r['busy'] for r in s):.1f}% "
                  f"worker_on_prev={100*st.mean(r['worker_there'] for r in s):.1f}% idle_cpu={100*st.mean(r['idle'] for r in s):.1f}% "
                  f"waker_on_prev={100*st.mean(r['waker_cpu']==r['prev'] for r in s):.1f}% slept p50/p90={q(sl,.5)}/{q(sl,.9)}us "
                  f"delay p50/p99={q(d,.5)}/{q(d,.99)}us moved_to_waker_cpu={100*st.mean(r['dest']==r['waker_cpu'] for r in s if r['moved']) if any(r['moved'] for r in s) else 0:.0f}%")
    for label, keep in (("wakes by another worker", lambda r: r["by"] == "another worker"), ("all wakes", lambda r: True)):
        for busy_name, busy in (("previous CPU busy", lambda r: r["busy"]),
                                ("previous CPU idle / busy with a server worker / busy otherwise",
                                 lambda r: "idle" if not r["busy"] else "worker" if r["worker_there"] else "other")):
            bins = {}
            for a, rows in arms.items():
                c = collections.defaultdict(lambda: [0, 0])
                for r in rows:
                    if keep(r) and None not in (r["busy"], r["idle"], r["slept"]):
                        k = (busy(r), sleep_bin(r["slept"]), r["idle"]); c[k][0] += 1; c[k][1] += r["moved"]
                bins[a] = c
            n, t = bins[False], bins[True]
            total = sum(v[0] for v in n.values()); comp = [k for k in n if n[k][0] >= 100 and t.get(k, [0])[0] >= 100]
            m = sum(n[k][0] for k in comp)
            nat = 100 * sum(n[k][1] for k in comp) / m; tok = 100 * sum(t[k][1] for k in comp) / sum(t[k][0] for k in comp)
            rew = 100 * sum(n[k][0] * t[k][1] / t[k][0] for k in comp) / m
            print(f"== {label}; bins: {busy_name} x sleep x idle CPU")
            print("bin\tnative_n\tnative_moved%\ttokio_n\ttokio_moved%")
            for k in sorted(n, key=lambda k: -n[k][0]):
                tn, tm = t.get(k, [0, 0])
                print(f"{k}\t{n[k][0]}\t{100*n[k][1]/n[k][0]:.2f}\t{tn}\t{100*tm/tn if tn else 0:.2f}{'' if k in comp else '  (not comparable)'}")
            print(f"native wakes in comparable bins {100*m/total:.1f}%; on those: native {nat:.2f}%, tokio {tok:.2f}%, tokio reweighted to native's mix {rew:.2f}%")
            print(f"gap {nat-tok:.2f} points; after reweighting {nat-rew:.2f} points; over all wakes native {100*sum(v[1] for v in n.values())/total:.2f}% tokio {100*sum(v[1] for v in t.values())/sum(v[0] for v in t.values()):.2f}%")
    for a, rows in arms.items():
        s = [r for r in rows if r["by"] == "another worker" and r["busy"]]
        print("tokio" if a else "native", "worker wakes with previous CPU busy, what runs there:", {k: f"{100*v/len(s):.1f}%" for k, v in collections.Counter(r["on"] for r in s).most_common()})
    for path, _, _, tok, rows in out:
        s = [r for r in rows if r["by"] == "another worker"]
        print("per run", path.split("/")[-1], f"previous CPU busy {100*st.mean(r['busy'] for r in s):.2f}% of worker wakes; moved {100*st.mean(r['moved'] for r in s if r['busy']):.0f}% of those, {100*st.mean(r['moved'] for r in s if not r['busy']):.2f}% otherwise")
    for path, *_, tok, rows in out:
        s = [r for r in rows if r["by"] == "another worker"]
        print("per run", path.split("/")[-1], f"worker wakes moved {100*st.mean(r['moved'] for r in s):.2f}%")

if __name__ == "__main__":
    main()
