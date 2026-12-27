"""What the polling thread was doing while each woken task waited for its poll. For every wake of a task from outside
its own poll, within the traced seconds: the time from wake to poll, split by whether the thread that then polled it was
running (other work was ahead), runnable and waiting for a CPU, or asleep."""
import bisect, collections, glob, json, re, struct, subprocess
from concurrent.futures import ProcessPoolExecutor
LINE = re.compile(r"^\s*(.+?)\s+(\d+)\s+\[(\d+)\]\s+(\d+)\.(\d+):\s+sched:(\w+):\s+(.*)$")
SW = re.compile(r":(\d+) \[-?\d+\] (\S+) ==> .*:(\d+) \[-?\d+\]\s*$")
def timelines(path, workers):
    """For each worker, the times its state changed and the state from then on."""
    at = {t: [] for t in workers}; to = {t: [] for t in workers}
    def note(t, now, state): at[t].append(now); to[t].append(state)
    p = subprocess.Popen(["perf", "script", "-i", path, "-F", "comm,tid,cpu,time,event,trace"], stdout=subprocess.PIPE,
                         stderr=subprocess.DEVNULL, text=True)
    first = last = None
    for line in p.stdout:
        m = LINE.match(line)
        if not m: continue
        _, tid, c, sec, frac, ev, rest = m.groups()
        now = int(sec) * 1_000_000 + int(frac[:6]); first = first or now; last = now
        if ev == "sched_waking":
            t = int(re.search(r"pid=(\d+)", rest)[1])
            if t in at and to[t] and to[t][-1] == "asleep": note(t, now, "runnable")
        else:
            sw = SW.search(rest)
            if not sw: continue
            prev, ps, nxt = int(sw[1]), sw[2], int(sw[3])
            if prev in at: note(prev, now, "runnable" if ps.startswith("R") else "asleep")
            if nxt in at: note(nxt, now, "running")
    p.wait()
    return at, to, first, last
def run(path):
    tag = path[:-5]
    who = json.load(open(tag + ".who.json"))
    server = {int(t): n for t, n in who["server"].items()}
    name = "tokio-rt-worker" if ".tokio" in tag else "turul-rt-native"
    workers = sorted(t for t, n in server.items() if n == name)[-4:]; assert len(workers) == 4, tag
    at, to, first, last = timelines(path, workers)
    names = open(tag + ".names").read().split("\n")
    offset = who["offset"]
    waits = []
    data = open(tag + ".polls.bin", "rb").read()
    for wake, by, poll, tid, ahead, by_worker, kind in struct.iter_unpack("<7Q", data):
        a, b = (wake - offset) // 1000, (poll - offset) // 1000
        if tid not in at or a < first + 1000 or b > last or b < a or not at[tid]: continue
        i = bisect.bisect_right(at[tid], a) - 1
        if i < 0: continue
        parts = collections.Counter(); t = a
        while t < b:
            end = at[tid][i + 1] if i + 1 < len(at[tid]) else b
            parts[to[tid][i]] += min(end, b) - t
            t = min(end, b); i += 1
        task = "connection" if "serve" in names[kind] or "Connection" in names[kind] else "other"
        waits.append((b - a, parts["running"], parts["runnable"], parts["asleep"], ahead, task))
    # One reactor per runtime, held by one thread at a time: between the end of one epoll_wait and the start of the next
    # nothing is watching the sockets. A blocking wait sees an arrival at once.
    calls = []
    for line in open(tag + ".epoll").read().splitlines()[1:]:
        tid, i, o, events, _ = line.split("\t")
        t_in, t_out = (int(i) - offset) // 1000, (int(o) - offset) // 1000
        if int(tid) in server and t_out >= first and t_in <= last: calls.append((t_in, t_out, int(events)))
    calls.sort()
    gaps, end = [], None
    for t_in, t_out, _ in calls:
        if end is not None and t_in > end: gaps.append(t_in - end)
        end = t_out if end is None else max(end, t_out)
    reactor = (gaps, last - first, len(calls), max((c[2] for c in calls), default=0),
               sum(1 for c in calls if c[2] >= 32))
    polls = collections.Counter()
    for line in open(tag + ".hist.tsv").read().splitlines()[1:]:
        task, stage, value, count = line.split("\t")
        if stage == "poll" and ("serve" in task or "Connection" in task): polls[int(value) // 1000] += int(count)
    return tag, waits, reactor, polls
def at_q(v, q): return v[min(len(v) - 1, int(q * len(v)))] if v else "-"
def unseen(gaps, span, q):
    """The wait, at quantile q, of an arrival at a random instant until the next epoll_wait."""
    over = lambda x: sum(g - x for g in gaps if g > x) / span
    if over(0) <= 1 - q: return 0
    lo, hi = 0, max(gaps)
    while hi - lo > 1:
        mid = (lo + hi) // 2
        lo, hi = (mid, hi) if over(mid) > 1 - q else (lo, mid)
    return hi
def hist_q(h, q):
    total, seen = sum(h.values()), 0
    for k in sorted(h):
        seen += h[k]
        if seen >= q * total: return k
    return "-"
if __name__ == "__main__":
    with ProcessPoolExecutor(6) as ex:
        out = list(ex.map(run, sorted(glob.glob("out2/*.probe.perf"))))
    print("placement arm runs waits p50 p99 p999 | waits over 250 us: share%, then % of their time running / runnable / asleep,"
          " share% mostly running, share% mostly asleep, median polls ahead, share% connection tasks | socket arrival to the next"
          " epoll_wait, estimated: p50 p99 p999, share% of time unwatched, epoll_wait calls/s, largest batch, batches of 32+ /s"
          " | connection-task poll time p50 p99 (us)")
    for placement in ("mask", "pinned"):
        for arm in ("default", "tuned", "tokio-e7"):
            runs = [r for r in out if f".{placement}.{arm}.probe" in r[0]]
            waits = [w for r in runs for w in r[1]]; total = sorted(w[0] for w in waits)
            slow = [w for w in waits if w[0] > 250]
            spent = sum(w[0] for w in slow) or 1
            gaps = [g for r in runs for g in r[2][0]]; span = sum(r[2][1] for r in runs) or 1
            calls = sum(r[2][2] for r in runs); largest = max((r[2][3] for r in runs), default=0)
            capped = sum(r[2][4] for r in runs); polls = collections.Counter()
            for r in runs: polls.update(r[3])
            ahead = sorted(w[4] for w in slow)
            n = len(slow) or 1
            print(placement, arm, len(runs), len(waits), at_q(total, .5), at_q(total, .99), at_q(total, .999), "|",
                  f"{100 * len(slow) / max(len(waits), 1):.2f}",
                  *(f"{100 * sum(w[i] for w in slow) / spent:.0f}" for i in (1, 2, 3)),
                  f"{100 * sum(w[1] >= .9 * w[0] for w in slow) / n:.0f}", f"{100 * sum(w[3] >= .5 * w[0] for w in slow) / n:.0f}",
                  at_q(ahead, .5), f"{100 * sum(w[5] == 'connection' for w in slow) / n:.0f}", "|",
                  unseen(gaps, span, .5), unseen(gaps, span, .99), unseen(gaps, span, .999), f"{100 * sum(gaps) / span:.0f}",
                  f"{calls * 1e6 / span:.0f}", largest, f"{capped * 1e6 / span:.0f}", "|", hist_q(polls, .5), hist_q(polls, .99))
