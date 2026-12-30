#!/usr/bin/env python3
"""`report.py`: the median of each arm at each core count: processors used, CPU a request, delivery and control p99."""
import collections
import pathlib
import statistics

rows = collections.defaultdict(list)
for line in (pathlib.Path(__file__).parent / "rows.tsv").read_text().splitlines():
    row = dict(field.split("=", 1) for field in line.split("\t") if "=" in field)
    family = row["case"].rsplit("-", 1)[0]
    rows[family, int(row["workers"]), row["server"]].append(row)
print("family cores arm valid offered/s answered/s cores_used cpu_us control_p99_us")
for (family, cores, arm), mine in sorted(rows.items()):
    good = [row for row in mine if row.get("validated") == "yes"]
    median = lambda key: statistics.median(float(row[key]) for row in good) if good else float("nan")
    print(family, cores, arm, f"{len(good)}/{len(mine)}", f"{median('offered_per_s'):.0f} {median('per_s'):.0f}",
          f"{median('server_cores'):.2f} {median('cpu_us_per_op'):.1f} {median('control_p99_us'):.0f}")
