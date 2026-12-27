#!/usr/bin/env python3
"""`report.py confirm-mask.tsv`: the comparisons written in README.md. A case qualifies where every measure passes and
`control` p99, the win measure named beforehand, is at least 5% better over its whole interval."""
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2]))
import score  # noqa: E402

WIN = "control_p99_us"
COMPARISONS = (
    ("out of the box", "native-default", "tokio-default", ("mcp-long", "a2a-live", "combined")),
    ("mixed-compute", "native-slots-adaptive", "tokio-e7-inplace", ("mcp-long", "combined")),
    ("mixed-compute, second Tokio arm", "native-slots-adaptive", "tokio-e7-cap-pool", ("mcp-long", "combined")),
    ("io-responsive", "native-tuned", "tokio-e7", ("a2a-live",)),
    ("research (unstable Tokio), no win measure", "native-slots-adaptive", "tokio-research", ("mcp-long",)),
)

rows = score.load(sys.argv[1])
for title, a, b, shapes in COMPARISONS:
    print(f"{title}: {a} / {b}")
    for shape in shapes:
        for case in sorted((c for c in score.cases(rows) if c.rsplit("-", 1)[0] == shape),
                           key=lambda c: int(c.rsplit("-", 1)[1][:-1])):
            try:
                found = score.compare(rows, case, a, b)
            except score.Refused as refused:
                print(f"    {case:15}not scored, does not qualify: {refused}")
                continue
            passed, failed, open_ = score.counts(found)
            control = found[WIN]
            verdict = "QUALIFIES" if not failed and not open_ and score.wins(control) else "does not qualify"
            fails = " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if r.verdict == "fail")
            wins = " ".join(f"{score.short(m)}={r.value:.2f}" for m, r in found.items() if score.wins(r))
            print(f"    {case:15}{passed}/{failed}/{open_}  control_p99 {control.value:.2f}"
                  f" [{control.low:.2f},{control.high:.2f}]  {verdict}")
            print(f"        fails: {fails or '-'}")
            print(f"        wins:  {wins or '-'}")
