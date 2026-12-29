#!/usr/bin/env python3
"""`pick.py [TSV]`: the one arm a side and load family that the confirmation runs, by the choice rule in the README."""
import pathlib
import statistics
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
import score

# The arms of each side by load family, the one the others are taken against first.
NATIVE = ("balanced", "mixed-compute", "short-shared", "short-private", "mixed-isolated")
ARMS = {
    "mcp-long": (NATIVE, ("tokio-e7", "tokio-e7-cap", "tokio-e7-inplace", "tokio-e7-pool", "tokio-e7-cap-pool")),
    "a2a-live": (("balanced", "io-responsive", "short-shared", "short-private"),
                 ("tokio-default", "tokio-e7", "tokio-cap", "tokio-e7-cap", "tokio-e7-global")),
}
ARMS["combined"] = ARMS["mcp-long"]
CPU_WITHIN = 1.03


def choose(rows, family, arms):
    """The arm of `arms` to confirm on `family`, and each arm's figure with whether its CPU allows it."""
    mine = {key: row for key, row in rows.items() if key[0].startswith(family + "-") and key[1] in arms}
    for key, row in list(mine.items()):
        try:
            score.check(row)
        except score.Refused as refused:
            print(f"left out: {refused}", file=sys.stderr)
            del mine[key]
    cases = sorted({case for case, _, _ in mine})

    def median(case, arm, measure):
        return statistics.median(float(row[measure]) for (c, a, _), row in mine.items() if (c, a) == (case, arm))

    def against_first(arm, measures):
        return statistics.geometric_mean(
            median(case, arm, m) / median(case, arms[0], m) for case in cases for m in measures(case))

    def latencies(case):
        row = next(row for (c, a, _), row in mine.items() if (c, a) == (case, arms[0]))
        return [m for m in score.measures(row) if m != score.CPU]

    cpu = {arm: against_first(arm, lambda case: [score.CPU]) for arm in arms}
    found = {arm: (against_first(arm, latencies), cpu[arm] <= CPU_WITHIN * min(cpu.values())) for arm in arms}
    return min((arm for arm in arms if found[arm][1]), key=lambda arm: found[arm][0]), found


def main(arguments):
    rows = score.load(arguments[0] if arguments else HERE / "rows.tsv")
    for family, sides in ARMS.items():
        for side, arms in zip(("native", "tokio"), sides):
            chosen, found = choose(rows, family, arms)
            shown = "  ".join(f"{a}={v:.2f}{'' if ok else ' (cpu)'}" for a, (v, ok) in found.items())
            print(f"{family:9} {side:6} {chosen:18} {shown}")


if __name__ == "__main__":
    main(sys.argv[1:])
