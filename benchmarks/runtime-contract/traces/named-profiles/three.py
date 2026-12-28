#!/usr/bin/env python3
"""`three.py confirm-mask.tsv`: the three comparisons of ADR-001, each apart, with CPU a request, the p50s, the p99s,
cancellation and held events. A ratio is native over Tokio; the letter after it is the outcome against the limit: p pass,
f fail, i inconclusive. "all" is yes where every measure passes and `control` p99, the win measure named before the
runs, is at least 5% better over its whole interval. The second comparison was added after the runs, from their rows. A second line gives the streamed requests. Rows of a
historical campaign are marked PROVISIONAL and give none: the loads of the time answered those requests with an
error."""
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2]))
import score  # noqa: E402

# Title, native server, Tokio server, the workloads the comparison is run on.
COMPARISONS = (
    ("1. native default / Tokio default", (
        ("balanced", "tokio-default", ("mcp-long", "a2a-live", "combined")),
    )),
    ("2. native profile / Tokio default", (
        ("mixed-compute", "tokio-default", ("mcp-long", "combined")),
        ("io-responsive", "tokio-default", ("a2a-live",)),
    )),
    ("3. tuned native / tuned stable Tokio", (
        ("mixed-compute", "tokio-e7-inplace", ("mcp-long", "combined")),
        ("mixed-compute", "tokio-e7-cap-pool", ("mcp-long", "combined")),
        ("io-responsive", "tokio-e7", ("a2a-live",)),
    )),
)
# Cancellation is the time to release a cancelled handler. Streaming is held events timed from when due, and on the
# second line the requests answered with a stream.
CANCELLATION = ("release_p50_us", "release_p99_us")
HELD = "live_due_p99_us"
STREAMED = ("stream_p50_us", "stream_p99_us", "progress_p50_us", "progress_p99_us")


def cell(found, measure):
    result = found.get(measure)
    return f"{result.value:.2f}{result.verdict[0]}" if result else "-"


def tally(found, suffix):
    verdicts = [r.verdict for m, r in found.items() if m.endswith(suffix)]
    return "/".join(str(verdicts.count(v)) for v in ("pass", "fail", "inconclusive"))


def main():
    rows = score.load(sys.argv[1])
    if score.provisional(rows):
        print("PROVISIONAL: a historical campaign, scored without stream and progress, which were answered with errors.")
    else:
        versions = sorted({row["workload_version"] for row in rows.values() if "workload_version" in row})
        print(f"scoring rules {score.RULES}, workload version {', '.join(versions)}")
    for title, pairs in COMPARISONS:
        print(title)
        print(f"    {'native / Tokio':36}{'load':15}{'CPU':7}{'p50 p/f/i':11}{'p99 p/f/i':11}"
              f"{'cancel p50, p99':17}{'held event p99':16}all")
        for a, b, shapes in pairs:
            for shape in shapes:
                for case in sorted((c for c in score.cases(rows) if c.rsplit("-", 1)[0] == shape),
                                   key=lambda c: int(c.rsplit("-", 1)[1][:-1])):
                    name = f"    {a + ' / ' + b:36}{case:15}"
                    try:
                        found = score.standing(rows, score.compare(rows, case, a, b))
                    except score.Refused as refused:
                        print(f"{name}not scored: {refused}")
                        continue
                    _, failed, open_ = score.counts(found)
                    every = "yes" if not failed and not open_ and score.wins(found["control_p99_us"]) else "no"
                    print(f"{name}{cell(found, score.CPU):7}{tally(found, '_p50_us'):11}{tally(found, '_p99_us'):11}"
                          f"{', '.join(cell(found, m) for m in CANCELLATION):17}"
                          f"{cell(found, HELD):16}{every}")
                    streamed = [f"{score.short(m).replace('_', ' ')} {cell(found, m)}" for m in STREAMED if m in found]
                    if streamed:
                        print(f"{'':55}{', '.join(streamed)}")
                    if not score.provisional(rows):
                        told = score.reported(rows, case, a, b)
                        print(f"{'':55}reported only: "
                              + ", ".join(f"{score.short(m).replace('_', ' ')} {cell(told, m)}" for m in told))


if __name__ == "__main__":
    main()
