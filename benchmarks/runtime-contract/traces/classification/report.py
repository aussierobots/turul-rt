#!/usr/bin/env python3
"""`report.py ROWS.tsv [OVERLOAD.tsv]`: of each load, every native arm against the first and against each Tokio arm,
and each arm's medians."""
import pathlib
import statistics
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
import score

SHOWN = ("control", "call", "poll", "send", "stream", "progress", "live_due", "release", "tool", "busy")
BURST = ("control_during_p99_us", "short_during_p50_us", "short_during_p99_us", "short_after_p99_us", "control_p99_us",
         "cancel_p99_us", "release_p99_us", "tick_delivery_p99_us", "backlog_s", "long_per_s", "long_p99_us",
         "server_cores", "recovery_cores", "failures")


def natives_and_tokios(servers):
    natives = sorted((s for s in servers if not s.startswith("tokio")), key=len)
    return natives, [s for s in servers if s.startswith("tokio")]


def main(path, overload=None):
    rows = score.load(path)
    for case in score.cases(rows):
        servers = list(dict.fromkeys(s for c, s, _ in rows if c == case))
        natives, tokios = natives_and_tokios(servers)
        print(case)
        for native, other in [(n, natives[0]) for n in natives[1:]] + [(n, t) for n in natives for t in tokios]:
            try:
                found = score.standing(rows, score.compare(rows, case, native, other))
            except score.Refused as refused:
                print(f"  {native} / {other}: not compared, {refused}")
                continue
            passed, failed, unsettled = score.counts(found)
            print(f"  {native} / {other}: {passed}/{failed}/{unsettled}")
            print("    fails: " + " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if r.verdict == "fail"))
            print("    wins:  " + " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if score.wins(r)))
        for server in natives + tokios:
            mine = [row for (c, s, _), row in rows.items() if (c, s) == (case, server)]
            median = lambda key: statistics.median(float(row[key]) for row in mine)
            shown = " ".join(f"{o}={median(o + '_p50_us'):.0f}/{median(o + '_p99_us'):.0f}"
                             for o in SHOWN if o + "_p99_us" in mine[0])
            print(f"  {server:25} {shown} cpu={median('cpu_us_per_op'):.1f} cores={median('server_cores'):.2f}")
    if not overload:
        return
    print("overload (medians)")
    bursts = [dict(f.split("=", 1) for f in line.split("\t")) for line in pathlib.Path(overload).read_text().splitlines()]
    natives, tokios = natives_and_tokios(list(dict.fromkeys(r["server"] for r in bursts)))
    for server in natives + tokios:
        mine = [r for r in bursts if r["server"] == server]
        shown = [f"{key}={statistics.median(float(r[key]) for r in mine):g}" for key in BURST if mine[0].get(key, "-") != "-"]
        print(f"  {server:25} runs={len(mine)} validated={sum(r.get('validated') == 'yes' for r in mine)} " + " ".join(shown))


if __name__ == "__main__":
    main(*sys.argv[1:])
