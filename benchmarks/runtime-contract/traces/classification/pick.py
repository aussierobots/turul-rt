#!/usr/bin/env python3
"""`pick.py screen.tsv`: which native arms the screen promotes and which Tokio arm each load is confirmed against,
written to confirm.loads. The rule was fixed before the screen ran.

A native arm with classes is promoted for a kind of load if, against the first native arm of that load, on medians over
the rounds: some named p99 is at least 10% lower at one of the rates; the geometric mean of every p50 and p99 ratio is
at most 1.02; and CPU a request is at most 1.05 times. Of the Tokio arms, the one with the lowest geometric mean of
every p50 and p99, among those within 1.03 times the lowest CPU a request."""
import math
import pathlib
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
        keys = [f"{o}_{p}_us" for o in score.MADE[family].split() for p in ("p50", "p99")]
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
    (HERE / "confirm.loads").write_text("".join(line + "\n" for line in lines))
    print("".join(line + "\n" for line in lines) or "nothing promoted")


if __name__ == "__main__":
    main(sys.argv[1])
