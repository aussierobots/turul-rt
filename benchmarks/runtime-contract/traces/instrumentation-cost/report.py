#!/usr/bin/env python3
"""`report.py`: the counted build over the uncounted one, the ratio of each round's pair, and their median."""
import collections
import pathlib
import statistics

rows = {}
for line in (pathlib.Path(__file__).parent / "rows.tsv").read_text().splitlines():
    row = dict(field.split("=", 1) for field in line.split("\t") if "=" in field)
    if row.get("validated") != "yes":
        raise SystemExit(f"a row is not validated: {row.get('case')} {row.get('server')} {row.get('run')}")
    rows[row["case"], row["server"], row["run"]] = row
for case in sorted({key[0] for key in rows}):
    rounds = sorted({key[2] for key in rows if key[0] == case}, key=int)
    print(case, f"{len(rounds)} pairs")
    for column in ("cpu_us_per_op", "progress_p50_us", "progress_p99_us", "control_p50_us", "control_p99_us",
                   "call_p50_us", "call_p99_us"):
        if column not in rows[case, "off", rounds[0]]:
            continue
        ratios = [float(rows[case, "on", n][column]) / float(rows[case, "off", n][column]) for n in rounds]
        above = sum(ratio > 1 for ratio in ratios)
        print(f"  {column:16} median {statistics.median(ratios):.3f}  range {min(ratios):.3f} to {max(ratios):.3f}"
              f"  higher counted in {above} of {len(ratios)}")
