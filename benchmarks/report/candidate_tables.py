#!/usr/bin/env python3
"""The tables of the scheduler measurements, shared by the report generators."""
import csv
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = ROOT / "benchmarks/runtime-contract"

SERIES = ["plain-tokio", "turul-tokio", "reference", "borrowed", "worker-local", "borrowed-slots", "worker-local-slots"]
DIRECT = ["direct-async-executor", "direct-first-party"]
CANDIDATES = SERIES[2:]


def rows(path):
    with open(path) as f:
        return list(csv.DictReader(f, delimiter="\t"))


def number(text):
    return float(text)


class Cell:
    def __init__(self, median, lo, hi, least=None, most=None):
        self.median, self.lo, self.hi = median, lo, hi
        self.least, self.most = least, most

    def overlaps(self, other):
        return self.lo <= other.hi and other.lo <= self.hi

    def text(self, digits=0):
        return f"{self.median:.{digits}f} ({self.lo:.{digits}f}–{self.hi:.{digits}f})"


def table(header, body):
    out = ["| " + " | ".join(header) + " |", "| " + " | ".join("---" for _ in header) + " |"]
    out += ["| " + " | ".join(row) + " |" for row in body]
    return "\n".join(out)


def grid(cells, columns, series, lower_is_better=True, digits=0):
    """A table with one row for each series and one column for each key of `cells[(series, column)]`. The best cell of
    a column among `series` is bold, and one whose interval overlaps the best one's is marked with a dagger."""
    body = []
    best = {}
    for column in columns:
        present = [(cells[(s, column)], s) for s in series if (s, column) in cells]
        pick = min if lower_is_better else max
        best[column] = pick(present, key=lambda pair: pair[0].median)[0]
    for s in series:
        row = [s]
        for column in columns:
            cell = cells.get((s, column))
            if cell is None:
                row.append("")
                continue
            text = cell.text(digits)
            if cell is best[column]:
                text = f"**{text}**"
            elif cell.overlaps(best[column]):
                text += " †"
            row.append(text)
        body.append(row)
    return table(["series"] + [str(c) for c in columns], body)


def ratio_table(cells, columns, series, versus="plain-tokio", lower_is_better=True):
    """The median of each series over the median of `versus`, with whether the intervals are apart."""
    body = []
    for s in series:
        row = [s]
        for column in columns:
            cell, base = cells.get((s, column)), cells.get((versus, column))
            if cell is None or base is None:
                row.append("")
                continue
            ratio = cell.median / base.median
            apart = not cell.overlaps(base)
            better = (cell.median < base.median) == lower_is_better
            row.append(f"{ratio:.2f}×" + (" ✓" if apart and better else " ✗" if apart else " ="))
        body.append(row)
    return table(["series"] + [str(c) for c in columns], body)


def load_sched(name, key):
    cells = {}
    for r in rows(CONTRACT / name):
        cells[(r["series"], key(r))] = Cell(number(r["median_ns"]), number(r["ci_lo_ns"]), number(r["ci_hi_ns"]))
    return cells


def sections():
    out = []
    sites = load_sched("candidate-sites.tsv", lambda r: f'{r["workload"]} ({r["workers"]})')
    columns = list(dict.fromkeys(f'{r["workload"]} ({r["workers"]})' for r in rows(CONTRACT / "candidate-sites.tsv")))
    every = SERIES + DIRECT
    out.append("## Spawn, yield and message-pair cost\n")
    out.append(
        "Nanoseconds per task, lower is better (in `yields` each task yields four times; in `pingpong` a pair is two tasks); the median of the process medians and its 95% "
        "interval; the workers are in brackets. **Bold** is the lowest in the column and † marks one whose interval overlaps it. "
        "The direct rows run the executor alone, with no turul-rt layer.\n"
    )
    out.append(grid(sites, columns, every))
    out.append("\nThe same against plain Tokio (✓ the interval is apart and lower, ✗ apart and higher, = overlapping):\n")
    out.append(ratio_table(sites, columns, every))

    producers = load_sched("candidate-producers.tsv", lambda r: int(r["producers"]))
    out.append("\n### Producers\n")
    out.append("A trivial task spawned by one to eight tasks on workers at once, six workers, 1,000 tasks a round.\n")
    out.append(grid(producers, [1, 2, 4, 8], every))
    out.append("")
    out.append(ratio_table(producers, [1, 2, 4, 8], every))

    workers = load_sched("candidate-workers.tsv", lambda r: f'{r["workload"]} ({r["workers"]})')
    columns = list(dict.fromkeys(f'{r["workload"]} ({r["workers"]})' for r in rows(CONTRACT / "candidate-workers.tsv")))
    out.append("\n### Workers\n")
    out.append(grid(workers, columns, every))
    out.append("")
    out.append(ratio_table(workers, columns, every))

    bursts = load_sched("candidate-bursts.tsv", lambda r: int(r["tasks_per_producer"]))
    columns = sorted({int(r["tasks_per_producer"]) for r in rows(CONTRACT / "candidate-bursts.tsv")})
    out.append("\n### Burst size\n")
    out.append("Four producers, each spawning this many tasks in a round, six workers. Tokio's local queue holds 256 tasks.\n")
    out.append(grid(bursts, columns, every))
    return out, {"sites": sites, "producers": producers, "workers": workers, "bursts": bursts}


def micro_section():
    cells = {}
    units = {}
    for r in rows(CONTRACT / "candidate-micro.tsv"):
        key = (r["workload"], r["unit"])
        units[key] = r["unit"]
        cells[(r["series"], f'{r["workload"]} [{r["unit"]}]')] = Cell(number(r["median"]), number(r["ci_lo"]), number(r["ci_hi"]))
    out = ["## Latency, throughput and memory\n"]
    out.append(
        "One process of each series in turn, seven rounds, six workers on the multi-thread flavour. Lower is better except for "
        "`mpsc_throughput`. The channel of plain Tokio is Tokio's own, and every other series uses the Turul channel, so that row "
        "does not compare schedulers.\n"
    )
    for workload, digits, lower in [
        ("wake_pingpong", 0, True), ("timer_accuracy", 3, True), ("cancel_latency", 1, True), ("idle_memory", 0, True),
        ("runtime_init", 1, True), ("mpsc_throughput", 0, False), ("spawn_join", 0, True),
    ]:
        columns = [c for c in dict.fromkeys(k[1] for k in cells) if c.startswith(workload + " ")]
        out.append(f"### {workload}\n")
        out.append(grid(cells, columns, SERIES, lower_is_better=lower, digits=digits))
        out.append("")
    return out, cells


def skew_section():
    path = CONTRACT / "candidate-skew.tsv"
    if not path.exists():
        return [], {}
    cells = {}
    for r in rows(path):
        load = r["workload"].rsplit("/", 1)[1]
        cells[(r["series"], f'{r["unit"]} at {load}')] = Cell(number(r["median"]), number(r["ci_lo"]), number(r["ci_hi"]), number(r["min"]), number(r["max"]))
    loads = sorted({k[1].split(" at ")[1] for k in cells})
    out = ["## Tail latency under a skewed load\n"]
    out.append(
        "Open-loop arrivals at a fraction of four workers' capacity (the load in the column): 94% short requests (20 µs of work), 5% heavy "
        "(1 ms) and 1% control (almost none), each stamped with its intended arrival so a slow server cannot hide its tail. "
        "Latency in microseconds from the intended arrival to completion; the median of five processes with its interval; lower is better. "
        "Every run completed every request (`lost` is 0).\n"
    )
    for unit in ("short_p50_us", "short_p99_us", "short_p999_us", "control_p99_us", "control_p999_us", "heavy_p50_us"):
        out.append(f"### {unit}\n")
        out.append(grid(cells, [f"{unit} at {load}" for load in loads], SERIES))
        out.append("")
    return out, cells
