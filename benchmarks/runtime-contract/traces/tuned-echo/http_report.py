#!/usr/bin/env python3
"""`http.py`: paired ratios over http.tsv with 95% t intervals; a measure passes wholly within the limit, fails wholly
beyond it, and is otherwise inconclusive. Held-stream delivery is timed from when an event was due."""
import collections
import pathlib
import math, statistics, sys
T = [12.71, 4.30, 3.18, 2.78, 2.57, 2.45, 2.36, 2.31, 2.26]
LABELS = ("send", "poll", "call", "list", "notify", "control", "stream", "progress", "live", "release")

def load(f):
    rows = {}
    for line in open(f):
        r = dict(x.split("=", 1) for x in line.rstrip("\n").split("\t") if "=" in x)
        rows[r["case"], r["server"], r["run"]] = r
    return rows

def metrics(rows, case):
    r = next(v for (c, _, _), v in rows.items() if c == case)
    return [f"{l}_{p}_us" for l in LABELS for p in ("p50", "p99") if f"{l}_{p}_us" in r] + ["cpu_us_per_op"]

def ratio(rows, case, a, b, m):
    logs = [math.log(float(v[m]) / float(rows[case, b, k][m])) for (c, s, k), v in rows.items() if c == case and s == a]
    mu = statistics.fmean(logs)
    h = T[len(logs) - 2] * statistics.stdev(logs) / math.sqrt(len(logs))
    return math.exp(mu), math.exp(mu - h), math.exp(mu + h)

def limit(m): return 1.03 if m.startswith("cpu") else 1.05
def verdict(m, lo, hi): return "pass" if hi <= limit(m) else "fail" if lo > limit(m) else "inc"
def short(m): return m.replace("_us_per_op", "").replace("_us", "")



rows = load(pathlib.Path(__file__).parent / 'http.tsv')
for a, b in (('native-default', 'tokio-default'), ('native-short', 'tokio-default'), ('native', 'tokio-default'),
             ('native-short', 'native-default'), ('native-default', 'tokio-pool4'), ('native-short', 'tokio-pool4'), ('native', 'tokio-pool4')):
    total, parts = collections.Counter(), []
    for c in ('mcp-long-60k', 'a2a-live-100k', 'combined-100k'):
        n = collections.Counter(); fails = []
        for m in metrics(rows, c):
            m = 'live_due_' + m[5:] if m.startswith('live_') else m
            v, lo, hi = ratio(rows, c, a, b, m); k = verdict(m, lo, hi); n[k] += 1
            if k == 'fail': fails.append(f'{short(m)}={v:.2f}')
        total += n
        parts.append(f"    {c:14}{n['pass']}/{n['fail']}/{n['inc']} {' '.join(fails)}")
    print(f"{a} / {b}: {total['pass']}/{total['fail']}/{total['inc']}")
    print('\n'.join(parts))
