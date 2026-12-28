#!/usr/bin/env python3
"""`report.py echo.tsv http.tsv`: paired ratios with 95% intervals. Echo CPU a request against the queued hand-off
without a slot, and each A2A comparison's `control` p99, the measure named beforehand, with what else fails or wins."""
import collections
import csv
import pathlib
import statistics
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2]))
import score  # noqa: E402

PRIMARY = "control_p99_us"
CASE = "a2a-live-100k"
# A candidate, then what it is compared with: the same turn and event settings without it, and tuned Tokio.
COMPARISONS = (
    ("plain-private", "plain"),
    ("short-private", "short"),
    ("short-shared", "short"),
    ("io-responsive", "short"),
    ("plain-private", "tokio-e7"),
    ("short-private", "tokio-e7"),
    ("short", "tokio-e7"),
)


def echo(path):
    with open(path, encoding="utf-8") as lines:
        rows = list(csv.DictReader(lines, delimiter="\t"))
    cpu = collections.defaultdict(dict)
    switches = collections.defaultdict(list)
    for row in rows:
        key = int(row["load"]), row["series"]
        cpu[key][row["run"]] = float(row["user_us"]) + float(row["system_us"])
        switches[key].append(float(row["switches"]))
    print("echo, CPU a request against handoff, paired")
    for load, series in sorted(cpu):
        runs = sorted(cpu[load, series])
        value, low, high = score.interval([(cpu[load, series][r], cpu[load, "handoff"][r]) for r in runs])
        print(f"    {load:>7} {series:16}{statistics.median(cpu[load, series].values()):6.2f} us"
              f"  {value:.3f} [{low:.3f},{high:.3f}]  switches {statistics.median(switches[load, series]):.3f}")


def http(path):
    rows = score.load(path)
    print(f"{CASE}, {PRIMARY} against its comparison, paired")
    for a, b in COMPARISONS:
        try:
            found = score.compare(rows, CASE, a, b)
        except score.Refused as refused:
            print(f"    {a} / {b}: not scored: {refused}")
            continue
        control = found[PRIMARY]
        passed, failed, open_ = score.counts(found)
        fails = " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if r.verdict == "fail")
        wins = " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if score.wins(r))
        print(f"    {a} / {b}: {control.value:.2f} [{control.low:.2f},{control.high:.2f}]  {passed}/{failed}/{open_}")
        print(f"        fails: {fails or '-'}")
        print(f"        wins:  {wins or '-'}")
    for server in sorted({server for _, server, _ in rows}):
        found = [row for (case, name, _), row in rows.items() if name == server]
        print(f"    {server:16}control p99 {statistics.median(float(r[PRIMARY]) for r in found):.0f} us,"
              f" CPU {statistics.median(float(r[score.CPU]) for r in found):.2f} us an operation, {len(found)} runs")


echo(sys.argv[1])
http(sys.argv[2])
