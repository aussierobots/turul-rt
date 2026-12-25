import collections, glob, json, re, statistics as st, subprocess
from concurrent.futures import ProcessPoolExecutor
LINE = re.compile(r"^\s*(.+?)\s+(\d+)\s+\[(\d+)\]\s+(\d+)\.(\d+):\s+sched:(\w+):\s+(.*)$")
SW = re.compile(r":(\d+) \[-?\d+\] (\S+) ==> .*:(\d+) \[-?\d+\]\s*$")
def run(path):
    tag = path[:-5]
    who = json.load(open(tag + ".who.json"))
    server = {int(t): n for t, n in who["server"].items()}
    load = {int(t) for t in who["load"]}
    tokio = tag.endswith("tokio-e7")
    named = sorted(t for t, n in server.items() if n == ("tokio-rt-worker" if tokio else "turul-rt-native"))
    workers = set(named[-4:]); assert len(workers) == 4
    watcher = None if tokio else named[0]
    def kind(tid):
        if tid in workers: return "another worker"
        if tid == watcher: return "watcher"
        if server.get(tid) == "async-io": return "async-io"
        if tid in server: return "other server thread"
        if tid in load: return "load generator"
        if tid == 0: return "idle CPU (timer or interrupt)"
        return "other"
    state, cpu, woke, pending, early, stopped = {}, {}, {}, {}, {}, {}
    n = collections.Counter(); first = last = None; since = None; cause = None; stacked = 0
    def shared():
        # A woken worker counts only once it is placed: the wake names the CPU it last had.
        seen = [cpu[t] for t in workers if t not in pending and state.get(t) in ("woken", "running", "waiting")]
        return len(seen) != len(set(seen))
    def update(now, how):
        nonlocal since, cause, stacked
        now_shared = shared()
        if now_shared and since is None:
            since, cause = now, how; n["onset", how] += 1
        elif not now_shared and since is not None:
            n["episode_us", min(int(now - since), 100000)] += 1; n["time_by", cause] += now - since
            stacked += now - since; since = None
    def settle(t, now):
        how = pending.pop(t)[1]; update(now, how)
    def wake(t, waker, target, now):
        k = kind(waker)
        state[t] = "woken"; cpu[t] = target; woke[t] = (waker, now, k)
        pending[t] = (now, f"wake by {k}, not moved")
    p = subprocess.Popen(["perf", "script", "-i", path, "-F", "comm,tid,cpu,time,event,trace"], stdout=subprocess.PIPE,
                         stderr=subprocess.DEVNULL, text=True)
    for line in p.stdout:
        m = LINE.match(line)
        if not m: n["unparsed"] += 1; continue
        _, tid, c, sec, frac, ev, rest = m.groups()
        tid, c, now = int(tid), int(c), int(sec) * 1_000_000 + int(frac[:6])
        first = first or now; last = now
        for t, (at, _) in list(pending.items()):
            if now - at > 50: settle(t, now)
        if ev == "sched_switch":
            sw = SW.search(rest)
            if not sw: n["unparsed"] += 1; continue
            prev, ps, nxt = int(sw[1]), sw[2], int(sw[3])
            how = None
            if prev in workers:
                pending.pop(prev, None)
                cpu[prev] = c
                if ps.startswith("R"):
                    state[prev] = "waiting"
                    by = "the stopper (migration/N)" if "migration/" in rest.split("==>")[1] else kind(nxt)
                    stopped[prev] = by.startswith("the stopper")
                    n["preemptions"] += 1; n["preempter", by] += 1
                    early.pop(prev, None)
                else:
                    state[prev] = "sleeping"
                    if prev in early:
                        waker, target = early.pop(prev); wake(prev, waker, target, now)
                how = "a worker leaving"
            if nxt in workers:
                was = pending.pop(nxt, (None, None))[1]
                state[nxt] = "running"; cpu[nxt] = c; early.pop(nxt, None)
                how = was or how or "a worker resuming"
            if how: update(now, how)
        elif ev == "sched_waking":
            t = int(re.search(r"pid=(\d+)", rest)[1])
            if t in workers:
                target = int(re.search(r"target_cpu=(\d+)", rest)[1])
                n["wake", kind(tid)] += 1
                if state.get(t) == "sleeping": wake(t, tid, target, now); update(now, "a worker leaving")
                elif state.get(t) == "running": early[t] = (tid, target)
        elif ev == "sched_migrate_task":
            t = int(re.search(r"pid=(\d+)", rest)[1])
            if t in workers:
                dest = int(re.search(r"dest_cpu=(\d+)", rest)[1])
                w = woke.get(t); cpu[t] = dest
                if state.get(t) == "woken" and w and w[0] == tid and now - w[1] <= 50:
                    how = f"wake by {w[2]}, moved"; n["move", f"wake by {w[2]}"] += 1
                else:
                    if state.get(t) == "waiting":
                        how = "stopper moving a running worker" if stopped.get(t) else "balancer moving a preempted worker"
                    elif state.get(t) == "woken": how = "balancer moving a woken worker not yet run"
                    else: how = "no wake, other"
                    n["move", how] += 1
                pending.pop(t, None); update(now, how)
    p.wait()
    return tag, (last - first) / 1e6, stacked / (last - first), n
if __name__ == "__main__":
    with ProcessPoolExecutor(8) as ex:
        out = list(ex.map(run, sorted(glob.glob("out/*.perf"))))
    for arm in ("uncapped", "tokio-e7"):
        runs = [r for r in out if r[0].endswith(arm)]
        total = collections.Counter()
        for r in runs: total.update(r[3])
        secs = sum(r[1] for r in runs)
        print(f"== {arm}: {len(runs)} runs, {secs:.1f} s traced, unparsed {total['unparsed']}")
        print("time with two workers on one CPU, % per run:", [f"{100*r[2]:.1f}" for r in runs])
        print("preemptions of workers /s", f"{total['preemptions']/secs:.0f}")
        for what, label in (("wake", "wakes of workers"), ("move", "worker migrations"), ("onset", "onsets of sharing"), ("time_by", "shared time by what started the episode"), ("preempter", "what preempts a worker")):
            items = {k[1]: v for k, v in total.items() if isinstance(k, tuple) and k[0] == what}
            all_ = sum(items.values())
            print(f"-- {label}: {all_/secs:.0f} /s")
            for k, v in sorted(items.items(), key=lambda x: -x[1]):
                extra = f"  (moved {100*total['move', 'wake by '+k]/v:.1f}% of its wakes)" if what == "wake" else ""
                print(f"  {100*v/all_:5.1f}%  {k}{extra}")
        for key in (("move", "wake by another worker"), ("move", "stopper moving a running worker"), ("move", "wake by async-io"), ("preempter", "the stopper (migration/N)"), ("preempter", "async-io")):
            print("  per run", key, [f"{r[3][key]/r[1]:.0f}/s" for r in runs])
        for how in ("wake by another worker, not moved", "stopper moving a running worker"):
            print("  per run share of shared time started by", how, [f"{100*r[3]['time_by', how]/max(sum(v for k,v in r[3].items() if isinstance(k,tuple) and k[0]=='time_by'),1):.0f}%" for r in runs])
        ep = sorted((k[1], v) for k, v in total.items() if isinstance(k, tuple) and k[0] == "episode_us")
        cnt, tim = sum(v for _, v in ep), sum(k * v for k, v in ep)
        for lim in (10, 100, 500, 1000):
            print(f"  sharing episodes over {lim} us: {100*sum(v for k,v in ep if k>lim)/max(cnt,1):.1f}% of episodes, {100*sum(k*v for k,v in ep if k>lim)/max(tim,1):.0f}% of shared time")
