# Compares the turul-rt summary with the tokio baseline summary, series by series.
# Usage: compare.py <baseline summary.tsv> <contract summary.tsv> <comparison.tsv>
# A series is (workload, flavour, unit). Only series present in both are compared. `ratio` is contract median over
# baseline median. `intervals_overlap` is whether the two 95% bootstrap confidence intervals of the median overlap;
# when it is `no`, the difference is larger than the spread across the runs of each series.
import csv, sys

baseline_path, contract_path, out_path = sys.argv[1:4]

def load(path):
    with open(path) as f:
        return {(r["workload"], r["flavour"], r["unit"]): r for r in csv.DictReader(f, delimiter="\t")}

baseline, contract = load(baseline_path), load(contract_path)
columns = ["workload", "flavour", "unit", "baseline_median", "baseline_ci95_low", "baseline_ci95_high",
           "contract_median", "contract_ci95_low", "contract_ci95_high", "ratio", "intervals_overlap"]
with open(out_path, "w") as f:
    f.write("\t".join(columns) + "\n")
    for key in sorted(set(baseline) & set(contract)):
        b, c = baseline[key], contract[key]
        b_lo, b_hi = float(b["ci95_low"]), float(b["ci95_high"])
        c_lo, c_hi = float(c["ci95_low"]), float(c["ci95_high"])
        overlap = "yes" if c_lo <= b_hi and b_lo <= c_hi else "no"
        ratio = float(c["median"]) / float(b["median"])
        row = [*key, b["median"], b["ci95_low"], b["ci95_high"], c["median"], c["ci95_low"], c["ci95_high"],
               f"{ratio:.3f}", overlap]
        f.write("\t".join(row) + "\n")
