#!/usr/bin/env python3
"""`pick.py screen.tsv`: which native arms the screen promotes and which Tokio arm each load is confirmed against,
written to confirm.loads. The rule was fixed before the screen ran.

A native arm with classes is promoted for a kind of load if, against the first native arm of that load, on medians over
the rounds: some named p99 is at least 10% lower at one of the rates; the geometric mean of every p50 and p99 ratio is
at most 1.02; and CPU a request is at most 1.05 times. Of the Tokio arms, the one with the lowest geometric mean of
every p50 and p99, among those within 1.03 times the lowest CPU a request.

The overload case (overload.tsv beside the screen) is confirmed if a native arm with classes has, on medians, control or
short-request p99 during the burst, or a backlog of at least 0.1 s, at least 10% under the first native arm's; both
Tokio arms are kept beside it."""
import math
import pathlib
import re
import statistics
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
import score

NAMED = {
    "mcp-long": ("control", "release", "call"),
    "a2a-live": ("control", "release", "stream", "send", "poll"),
    "combined": ("control", "release", "live_due"),
    "mcp-stream": ("control", "release", "progress"),
}
RATES = {"mcp-long": (30000, 40000), "a2a-live": (50000, 100000), "combined": (50000, 75000), "mcp-stream": (18600,)}


def never_served(row):
    """Whether the row's one failure is the cancel driver's: clients that left before any handler had started for them,
    with every handler that did start released. That is the server being behind, which the case is there to show."""
    said = re.search(r"(\d+) clients left .*live: 0, entered: (\d+), released: (\d+), .*for (\d+) operations",
                     row.get("cancel_errors", ""))
    if row.get("invalid") != "failures 1" or row.get("cancel_failures") != "1" or not said:
        return False
    left, entered, released, offered = map(int, said.groups())
    return entered == released and left == offered - entered


def overload(path):
    rows = [dict(f.split("=", 1) for f in line.split("\t")) for line in path.read_text().splitlines()]
    if bad := [row for row in rows if row.get("validated") != "yes" and not never_served(row)]:
        raise SystemExit(f"overload rows not validated: {[(r['server'], r.get('invalid', r.get('error'))) for r in bad]}")
    median = lambda server, key: statistics.median(float(r[key]) for r in rows if r["server"] == server)
    servers = list(dict.fromkeys(r["server"] for r in rows))
    base, *arms = sorted((s for s in servers if not s.startswith("tokio")), key=len)
    promoted = []
    for arm in arms:
        ratios = {key: median(arm, key) / median(base, key)
                  for key in ("control_during_p99_us", "short_during_p99_us", "backlog_s")
                  if key != "backlog_s" or median(base, key) >= 0.1}
        better = min(ratios.values()) <= 0.9
        print(f"overload {arm}:", " ".join(f"{k}={v:.2f}" for k, v in ratios.items()), "promoted" if better else "")
        if better:
            promoted.append(arm)
    return [f"overload {' '.join([base, *promoted, *(s for s in servers if s.startswith('tokio'))])}"] if promoted else []


def main(path):
    rows = score.load(path)
    for row in rows.values():
        score.evidence(row)
    lines = []
    for family, named in NAMED.items():
        cases = [c for c in score.cases(rows) if c.rsplit("-", 1)[0] == family]
        servers = list(dict.fromkeys(s for (c, s, _) in rows if c in cases))
        median = lambda case, server, key: statistics.median(
            float(row[key]) for (c, s, _), row in rows.items() if (c, s) == (case, server))
        keys = [f"{o}_{p}_us" for o in score.MADE[family] for p in ("p50", "p99")]
        def mean(server, against):
            logs = [math.log(median(c, server, k) / median(c, against, k)) for c in cases for k in keys]
            return math.exp(statistics.fmean(logs))
        cpu = lambda server: statistics.fmean(median(c, server, "cpu_us_per_op") for c in cases)
        native = sorted((s for s in servers if not s.startswith("tokio")), key=len)
        tokio = [s for s in servers if s.startswith("tokio")]
        best, promoted = native[0], []
        for arm in native[1:]:
            gain = min(median(c, arm, f"{o}_p99_us") / median(c, best, f"{o}_p99_us") for c in cases for o in named)
            kept = mean(arm, best) <= 1.02 and cpu(arm) <= 1.05 * cpu(best)
            print(f"{family} {arm}: best named p99 ratio {gain:.2f}, all {mean(arm, best):.2f}, "
                  f"cpu {cpu(arm) / cpu(best):.2f}{', promoted' if gain <= 0.9 and kept else ''}")
            if gain <= 0.9 and kept:
                promoted.append(arm)
        within = [s for s in tokio if cpu(s) <= 1.03 * min(map(cpu, tokio))]
        chosen = min(within, key=lambda s: mean(s, tokio[0]))
        for s in tokio:
            print(f"{family} {s}: all {mean(s, tokio[0]):.2f}, cpu {cpu(s):.2f}{', chosen' if s == chosen else ''}")
        if promoted:
            lines += [f"{family}-{rate} {' '.join([best, *promoted, chosen])}" for rate in RATES[family]]
    lines += overload(pathlib.Path(path).with_name("overload.tsv"))
    (HERE / "confirm.loads").write_text("".join(line + "\n" for line in lines))
    print("".join(line + "\n" for line in lines) or "nothing promoted")


if __name__ == "__main__":
    main(sys.argv[1])
