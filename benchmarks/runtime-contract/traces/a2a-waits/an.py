"""How long each wake of a server thread took to run, by what woke it, and how long preempted threads waited.
Run beside out/; prints, for each placement and arm, over all its runs."""
import collections, glob, json, re, subprocess
from concurrent.futures import ProcessPoolExecutor
LINE = re.compile(r"^\s*(.+?)\s+(\d+)\s+\[(\d+)\]\s+(\d+)\.(\d+):\s+sched:(\w+):\s+(.*)$")
SW = re.compile(r":(\d+) \[-?\d+\] (\S+) ==> .*:(\d+) \[-?\d+\]\s*$")
def run(path):
    tag = path[:-5]
    who = json.load(open(tag + ".who.json"))
    server = {int(t): n for t, n in who["server"].items()}
    load = {int(t) for t in who["load"]}
    worker_name = "tokio-rt-worker" if ".tokio" in tag else "turul-rt-native"
    workers = set(sorted(t for t, n in server.items() if n == worker_name)[-4:]); assert len(workers) == 4, tag
    def kind(tid, other="another"):
        if tid in workers: return f"{other} worker"
        if tid in server: return server[tid]
        if tid in load: return "load generator"
        return "idle CPU (timer or interrupt)" if tid == 0 else "other"
    woken, preempted = {}, {}
    waits = collections.defaultdict(list)
    n = collections.Counter(); first = last = None
    p = subprocess.Popen(["perf", "script", "-i", path, "-F", "comm,tid,cpu,time,event,trace"], stdout=subprocess.PIPE,
                         stderr=subprocess.DEVNULL, text=True)
    for line in p.stdout:
        m = LINE.match(line)
        if not m: n["unparsed"] += 1; continue
        _, tid, c, sec, frac, ev, rest = m.groups()
        tid, now = int(tid), int(sec) * 1_000_000 + int(frac[:6])
        first = first or now; last = now
        if ev == "sched_waking":
            t = int(re.search(r"pid=(\d+)", rest)[1])
            # A wake of a thread that has not yet run again is the same wait.
            if t in server and t not in woken and t not in preempted:
                woken[t] = (now, kind(tid))
        else:
            sw = SW.search(rest)
            if not sw: n["unparsed"] += 1; continue
            prev, ps, nxt = int(sw[1]), sw[2], int(sw[3])
            if prev in server and ps.startswith("R"):
                preempted[prev] = (now, kind(nxt))
            if nxt in server:
                role = "worker" if nxt in workers else server[nxt]
                if nxt in preempted:
                    at, by = preempted.pop(nxt); waits["preempted", role, by].append(now - at)
                if nxt in woken:
                    at, by = woken.pop(nxt); waits["woken", role, by].append(now - at)
    p.wait()
    return tag, (last - first) / 1e6, dict(waits), n
def at(v, q): return v[min(len(v) - 1, int(q * len(v)))]
if __name__ == "__main__":
    with ProcessPoolExecutor(8) as ex:
        out = list(ex.map(run, sorted(glob.glob("out/*.perf"))))
    for placement in ("mask", "pinned"):
        for arm in ("default", "tuned", "tokio", "tokio-e7"):
            runs = [r for r in out if r[0].endswith(f".{placement}.{arm}")]
            total = collections.defaultdict(list); secs = sum(r[1] for r in runs)
            for r in runs:
                for k, v in r[2].items(): total[k] += v
            everything = sum(sum(v) for v in total.values())
            print(f"== {placement} {arm}: {len(runs)} runs, {secs:.1f} s, unparsed {sum(r[3]['unparsed'] for r in runs)}, waiting {everything / secs / 1000:.1f} ms a second")
            print("what\tthread\tby\tper s\tp50 us\tp99 us\tp999 us\tover 100 us /s\tshare of waiting")
            for k, v in sorted(total.items(), key=lambda x: -sum(x[1])):
                v.sort()
                if len(v) / secs < 1: continue
                print(*k, f"{len(v) / secs:.0f}", at(v, .5), at(v, .99), at(v, .999), f"{sum(x > 100 for x in v) / secs:.0f}",
                      f"{100 * sum(v) / everything:.1f}%", sep="\t")
