#!/usr/bin/env python3
"""`an.py PREFIX`: each probe request's time, split by what its connection's task was doing."""
import collections
import sys

prefix = sys.argv[1]
events = collections.defaultdict(list)
for line in open(f"{prefix}.events"):
    at, kind, port, aux, _ = line.split()
    events[int(port)].append((int(at), kind, int(aux)))
for rows in events.values():
    rows.sort()


def spread(values):
    v = sorted(values)
    if not v:
        return "-"
    return "n %d mean %d p50 %d p90 %d p99 %d" % (len(v), sum(v) / len(v), v[len(v) // 2], v[int(len(v) * .9)], v[int(len(v) * .99)])


for first, name in ((61000, "4 conns 500/s"), (61100, "4 conns 50/s"), (61200, "64 conns 500/s")):
    calls = collections.defaultdict(list)
    for line in open(f"{prefix}.probe{first}"):
        port, due, sent, got = map(int, line.split())
        calls[port].append((sent, got))
    parts = collections.defaultdict(list)
    states, gap_after, yields = collections.Counter(), [], collections.defaultdict(list)
    for port, rows in calls.items():
        ev = events[port]
        for k in range(len(ev) - 1):
            if ev[k][1] == "Q" and ev[k][2] >> 28 == 4:
                start = next((e for e in ev[k + 1:k + 6] if e[1] == "P"), None)
                if start:
                    yields["yield wait"].append((start[0] - ev[k][0]) // 1000)
        i = 0
        for sent, got in sorted(rows)[5:]:
            s, e = sent, got
            while i < len(ev) and ev[i][0] < s:
                i += 1
            state, queued_as = "idle", None
            for at, kind, aux in ev[max(0, i - 8):i]:
                if kind == "Q":
                    state, queued_as = "queued", aux >> 28
                elif kind == "P":
                    state = "running"
                elif kind == "D" and state == "running":
                    state = "idle"
            window = []
            j = i
            while j < len(ev) and ev[j][0] <= e:
                window.append(ev[j])
                j += 1
            read = next((w for w in window if w[1] == "R"), None)
            if read is None:
                states["no read seen"] += 1
                continue
            before = window[:window.index(read)]
            poll = next((w for w in reversed(before) if w[1] == "P"), None)
            written = next((w for w in window if w[1] == "W"), None)
            states[state] += 1
            total = (e - s) // 1000
            parts[f"total|{state}"].append(total)
            parts["total"].append(total)
            if poll is None:
                parts["read by a poll already running"].append((read[0] - s) // 1000)
                continue
            queued = next((w for w in reversed(before) if w[1] == "Q"), None)
            if state == "idle" and queued:
                parts["sent to queued (noticing the socket)"].append((queued[0] - s) // 1000)
                parts[f"queued to polled, as {queued[2] >> 28}"].append((poll[0] - queued[0]) // 1000)
            else:
                parts[f"sent to polled, was {state}" + (f" as {queued_as}" if state == "queued" else "")].append((poll[0] - s) // 1000)
            parts["polled to read"].append((read[0] - poll[0]) // 1000)
            if written:
                parts["read to written"].append((written[0] - read[0]) // 1000)
                parts["written to received"].append((e - written[0]) // 1000)
    print(f"== {name}: state of the task when the request was sent {dict(states)}")
    for key in sorted(parts):
        print(f"   {key:42s} {spread(parts[key])}")
    print(f"   {'every wait after a wake-up during a poll':42s} {spread(yields['yield wait'])}")
