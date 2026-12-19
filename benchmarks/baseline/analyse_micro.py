# Microbenchmark analysis. Input: raw-micro-samples.tsv (run, workload, flavour, unit, value).
# Per run and series: median and p99 of the samples. Across runs: median of the per-run medians
# with a 95% bootstrap confidence interval (10,000 resamples, fixed seed), plus the same for p99.
# Output: micro-summary.tsv.
import csv, random, statistics, sys
from collections import defaultdict

raw, out = sys.argv[1], sys.argv[2]
series = defaultdict(lambda: defaultdict(list))  # (workload, flavour, unit) -> run -> values
with open(raw) as f:
    for row in csv.DictReader(f, delimiter="\t"):
        series[(row["workload"], row["flavour"], row["unit"])][row["run"]].append(float(row["value"]))

def pct(values, p):
    s = sorted(values)
    k = (len(s) - 1) * p
    lo, hi = int(k), min(int(k) + 1, len(s) - 1)
    return s[lo] + (s[hi] - s[lo]) * (k - lo)

def boot_ci(values, rng):
    if len(values) < 2:
        return values[0], values[0]
    means = sorted(statistics.median(rng.choice(values) for _ in values) for _ in range(10000))
    return means[int(0.025 * 10000)], means[int(0.975 * 10000) - 1]

rng = random.Random(20261219)
with open(out, "w") as f:
    f.write("workload\tflavour\tunit\truns\tsamples_per_run\tmedian\tci95_low\tci95_high\tp99\tp99_ci95_low\tp99_ci95_high\n")
    for (workload, flavour, unit), runs in sorted(series.items()):
        med = [statistics.median(v) for v in runs.values()]
        p99 = [pct(v, 0.99) for v in runs.values()]
        m_lo, m_hi = boot_ci(med, rng)
        p_lo, p_hi = boot_ci(p99, rng)
        n = len(next(iter(runs.values())))
        f.write(f"{workload}\t{flavour}\t{unit}\t{len(runs)}\t{n}\t"
                f"{statistics.median(med):.4g}\t{m_lo:.4g}\t{m_hi:.4g}\t"
                f"{statistics.median(p99):.4g}\t{p_lo:.4g}\t{p_hi:.4g}\n")
