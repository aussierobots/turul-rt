#!/usr/bin/env python3
"""Writes docs/plans/candidate-matrix.md from the candidate TSVs, so every number in it comes from a measurement.

Usage: build_candidates.py OUTPUT.md. Reads benchmarks/runtime-contract/candidate-{micro,sites,producers,workers,bursts}.tsv
and benchmarks/concurrency/candidates.tsv. The findings are written here with every figure computed from those files, and
each qualitative claim is asserted, so a changed measurement stops the build instead of leaving a stale sentence.
"""
import csv
import statistics
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = ROOT / "benchmarks/runtime-contract"
CONCURRENCY = ROOT / "benchmarks/concurrency"

SERIES = ["plain-tokio", "turul-tokio", "reference", "borrowed", "worker-local", "borrowed-slots", "worker-local-slots"]
DIRECT = ["direct-async-executor", "direct-first-party"]
CANDIDATES = SERIES[2:]
RUN_SECONDS = 14.0  # the load's duration, DURATION of the concurrency harness's run.sh (default)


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
        "Nanoseconds per task (per yield or per pair for the last two), lower is better; the median of the process medians and its 95% "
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


def thread_group(name):
    if name.startswith("turul-rt-native-") or name == "tokio-rt-worker":
        return "workers"
    if name == "async-io":
        return "reactor thread"
    return "other threads"


def thread_data(name="candidates-threads.tsv"):
    """For each server and run, the CPU of each group of threads in microseconds for each event, split into user and system."""
    path = CONCURRENCY / name
    if not path.exists():
        return {}
    per_run = {}
    for line in path.read_text().splitlines():
        server, run, name, user, system, events = line.split("\t")
        cell = per_run.setdefault((server, run, thread_group(name)), [0.0, 0.0, float(events)])
        cell[0] += float(user)
        cell[1] += float(system)
    data = {}
    for (server, run, group), (user, system, events) in per_run.items():
        data.setdefault((server, group), []).append((user / events * 1000, system / events * 1000))
    return data


def thread_section(data, wanted, heading="###"):
    if not data:
        return []
    out = [f"{heading} Where the CPU goes on open event streams\n"]
    out.append(
        "Each server runs alone with 1,000 open event streams; the kernel's per-thread user and system times are read over eight seconds "
        "(`benchmarks/concurrency/profile_events.sh` in the `turul-http` repository), and divided by the events delivered in that time. Microseconds of CPU "
        "for each event, the median of the runs, as user + system; the workers are the threads that run tasks, the reactor thread is `async-io`'s "
        "(the native backend's timers and sockets when no worker is parked in the reactor).\n"
    )
    servers = [s for s in wanted if (s, "workers") in data]
    groups = ["workers", "reactor thread", "other threads"]
    body = []
    for server in servers:
        row = [server]
        total_user = total_sys = 0.0
        for group in groups:
            runs = data.get((server, group), [])
            user = statistics.median(r[0] for r in runs) if runs else 0.0
            sys_ = statistics.median(r[1] for r in runs) if runs else 0.0
            total_user += user
            total_sys += sys_
            row.append(f"{user + sys_:.1f} ({user:.1f} + {sys_:.1f})")
        row.append(f"{total_user + total_sys:.1f}")
        row.append(f"{total_sys / (total_user + total_sys) * 100:.0f}%")
        body.append(row)
    out.append(table(["server"] + [f"{g} µs/event" for g in groups] + ["total µs/event", "system share"], body))
    out.append("")
    return out


def load_http(path):
    data = {}
    for line in path.read_text().splitlines():
        f = line.split("\t")
        if len(f) < 31:
            continue
        server, workload, active = f[0], f[6], int(f[7])
        data.setdefault((workload, active, server), []).append({
            "per_second": number(f[9]), "p99_us": number(f[11]), "events": number(f[16]),
            "late_p99": number(f[18]), "failed": number(f[20]) + number(f[21]),
            "cpu": number(f[24].split("=")[1]), "rss": number(f[25].split("=")[1]),
            "user": number(f[27].split("=")[1]), "sys": number(f[28].split("=")[1]),
            "instructions": number(f[29].split("=")[1]), "cycles": number(f[30].split("=")[1]),
        })
    return data


def http_tables(data, servers, level):
    out = []
    for workload in ("Immediate", "Events"):
        levels = sorted({a for (w, a, _) in data if w == workload})
        for active in levels:
            out.append(f"{level} {workload}, {active} clients\n")
            body = []
            base = None
            for server in servers:
                runs = data.get((workload, active, server))
                if not runs:
                    continue
                med = lambda key: statistics.median(r[key] for r in runs)
                rng = lambda key: f'{min(r[key] for r in runs):.4g}–{max(r[key] for r in runs):.4g}'
                if workload == "Immediate":
                    work = med("per_second")
                    unit = "requests/s"
                else:
                    work = med("events") / RUN_SECONDS
                    unit = "events/s"
                cpu_per = med("cpu") / work * 1e6 if work else float("nan")
                if server == "tokio":
                    base = cpu_per
                total = work * RUN_SECONDS
                body.append([
                    server, f"{work:.0f}", f'{med("cpu"):.2f} ({rng("cpu")})', f"{cpu_per:.1f}",
                    f"{cpu_per / base:.2f}×" if base else "", f'{med("instructions") / total / 1000:.1f}',
                    f'{med("sys") / (med("user") + med("sys")) * 100:.0f}%',
                    f'{med("p99_us") / 1000:.1f}' if workload == "Immediate" else f'{med("late_p99") / 1000:.2f}',
                    f'{med("failed"):.0f}', f'{med("rss") / 1024:.0f}',
                ])
            what = "request" if workload == "Immediate" else "event"
            out.append(table(["server", unit, "server cores", "CPU µs per " + what, "against tokio", f"thousand instructions per {what}",
                              "system time", "p99 ms" if workload == "Immediate" else "event lateness p99 ms", "failed", "RSS MiB"], body))
            out.append("")
    return out


def http_section():
    path = CONCURRENCY / "candidates.tsv"
    if not path.exists():
        return [], {}
    data = load_http(path)
    out = ["## HTTP and open event streams\n",
           "These HTTP figures are from an earlier harness and earlier code. The current comparison is "
           "[`http-comparison.md`](http-comparison.md).\n"]
    out.append(
        "Server and load in separate processes (server four workers, load eight on Tokio), medians of the runs with their range. "
        "Server CPU is cores over the load; CPU per request is cores divided by requests a second, and CPU per event is cores "
        "divided by events a second (every run delivers the same number of events within a small margin). Throughput is closed-loop. "
        "Instructions are the processor's count for the server's whole life (`time -l`) over the requests or events of the load, so they include "
        "the connections' set-up; the system time is its share of user and system time.\n"
    )
    return out + http_tables(data, ["tokio"] + CANDIDATES, "###"), data


def apart_lower(cell, other):
    return cell.hi < other.lo


def apart_higher(cell, other):
    return cell.lo > other.hi


def spread(values):
    lo, hi = min(values), max(values)
    return f"{lo:.2f}×" if f"{lo:.2f}" == f"{hi:.2f}" else f"{lo:.2f}× to {hi:.2f}×"


def findings(sched, micro, http, skew, threads, experiment):
    c, p, w, b = sched["sites"], sched["producers"], sched["workers"], sched["bursts"]
    out = ["## What the measurements say\n"]
    out.append(
        "No candidate is best at everything. Which one wins depends on the workload class. The reference is behind the first-party candidates "
        "on spawn, yield and message-pair cost and on HTTP request tail latency. Medians of process medians with 95% intervals; the tables below have them.\n"
    )

    # Spawn-dominated workloads.
    spawn_cols = ["outside/trivial (6)", "inside/trivial (6)", "producers4/trivial (6)"]
    ratios = {s: [c[(s, col)].median / c[("plain-tokio", col)].median for col in spawn_cols] for s in ["worker-local", "borrowed", "reference"]}
    for col in spawn_cols:
        assert apart_lower(c[("worker-local", col)], c[("plain-tokio", col)]), col
        assert apart_lower(c[("borrowed", col)], c[("plain-tokio", col)]), col
        assert apart_higher(c[("reference", col)], c[("plain-tokio", col)]), col
    for producers in (1, 2, 4, 8):
        assert apart_lower(p[("worker-local", producers)], p[("plain-tokio", producers)]), producers
        assert apart_lower(p[("borrowed", producers)], p[("plain-tokio", producers)]), producers
        assert apart_higher(p[("reference", producers)], p[("plain-tokio", producers)]), producers
    prod_ratio = {s: [p[(s, n)].median / p[("plain-tokio", n)].median for n in (1, 2, 4, 8)] for s in ["worker-local", "borrowed", "reference"]}
    out.append(
        "- **Spawning and joining tasks: the first-party executor beats plain Tokio, the reference does not.** At the three spawn sites "
        f"(from outside, from a worker, from four workers) `worker-local` costs {spread(ratios['worker-local'])} of plain Tokio's time, `borrowed` "
        f"{spread(ratios['borrowed'])} and the reference {spread(ratios['reference'])}; with one to eight producers `worker-local` costs "
        f"{spread(prod_ratio['worker-local'])}, `borrowed` {spread(prod_ratio['borrowed'])} and the reference {spread(prod_ratio['reference'])}. "
        "Every interval is apart from plain Tokio's. *(high: seven processes a cell, one machine)*"
    )

    # The handle.
    handle_cols = spawn_cols
    for col in handle_cols:
        assert apart_lower(c[("worker-local", col)], c[("borrowed", col)]), col
    saved = [c[("borrowed", col)].median - c[("worker-local", col)].median for col in handle_cols]
    out.append(
        f"- **Making the runtime current once per worker saves {min(saved):.0f} to {max(saved):.0f} ns a spawn.** `worker-local` is below `borrowed` at "
        "all three spawn sites with the intervals apart, with and without a slot at four producers "
        f"({c[('borrowed-slots', 'producers4/trivial (6)')].median:.0f} against {c[('worker-local-slots', 'producers4/trivial (6)')].median:.0f} ns). "
        "It does not change yields or message pairs (the intervals overlap). *(high)*"
    )
    for col in ("inside/yields (12)", "inside/pingpong (12)"):
        assert c[("borrowed", col)].overlaps(c[("worker-local", col)]), col

    # Message passing.
    y, pr = "inside/yields (12)", "inside/pingpong (12)"
    for s in ["borrowed", "worker-local", "borrowed-slots", "worker-local-slots"]:
        assert apart_higher(c[(s, y)], c[("plain-tokio", y)]), (s, y)
        assert apart_higher(c[(s, pr)], c[("plain-tokio", pr)]), (s, pr)
        assert apart_lower(c[(s, y)], c[("reference", y)]) and apart_lower(c[(s, pr)], c[("reference", pr)]), s
    for s in ["borrowed", "worker-local"]:
        assert apart_lower(c[(s + "-slots", y)], c[(s, y)]) and apart_lower(c[(s + "-slots", pr)], c[(s, pr)]), s
    out.append(
        "- **Message passing is where plain Tokio is ahead, and a slot narrows the gap without closing it.** With twelve workers a yield costs "
        f"{c[('plain-tokio', y)].median:.0f} ns on plain Tokio, {c[('worker-local', y)].median:.0f} on `worker-local`, {c[('worker-local-slots', y)].median:.0f} with a slot "
        f"and {c[('reference', y)].median:.0f} on the reference; a message pair costs {c[('plain-tokio', pr)].median:.0f}, {c[('worker-local', pr)].median:.0f}, "
        f"{c[('worker-local-slots', pr)].median:.0f} and {c[('reference', pr)].median:.0f} ns. The first-party candidates are "
        f"{spread([c[(s, pr)].median / c[('plain-tokio', pr)].median for s in ['borrowed', 'worker-local', 'borrowed-slots', 'worker-local-slots']])} plain Tokio on pairs "
        f"and the reference takes {spread([c[('reference', pr)].median / c[(s, pr)].median for s in ['borrowed', 'worker-local', 'borrowed-slots', 'worker-local-slots']])} their time; a slot takes "
        f"{(1 - c[('worker-local-slots', y)].median / c[('worker-local', y)].median) * 100:.0f}% off yields and "
        f"{(1 - c[('worker-local-slots', pr)].median / c[('worker-local', pr)].median) * 100:.0f}% off pairs. A slot only one worker can see cut pairs by a third "
        "and failed the fairness test (`performance-investigation.md`), so it is not a candidate. *(high)*"
    )

    # Slots cost spawning.
    slot_cost = {n: p[("worker-local-slots", n)].median / p[("worker-local", n)].median for n in (4, 8)}
    assert apart_higher(p[("worker-local-slots", 4)], p[("worker-local", 4)])
    assert apart_higher(p[("worker-local-slots", 8)], p[("worker-local", 8)])
    for n in (1, 2):
        assert p[("worker-local-slots", n)].overlaps(p[("worker-local", n)]), n
    out.append(
        f"- **The slot costs spawning.** At four and eight producers `worker-local-slots` is {slot_cost[4]:.2f}× and {slot_cost[8]:.2f}× `worker-local`, "
        "the intervals apart; at one and two producers the cost is within noise. So a slot trades spawn cost for message passing, "
        "as the earlier study of the variant found. *(high)*"
    )

    # Worker scaling.
    cols = [k[1] for k in w if k[0] == "worker-local" and "trivial" in k[1]]
    cols.sort(key=lambda k: int(k.split("(")[1].rstrip(")")))
    wl = [w[("worker-local", k)].median for k in cols]
    ref = [w[("reference", k)].median for k in cols]
    pt = [w[("plain-tokio", k)].median for k in cols]
    assert ref[-1] > 2 * ref[0], ref
    assert all(apart_lower(w[("worker-local", k)], w[("plain-tokio", k)]) for k in cols)
    out.append(
        "- **The reference gets slower as workers are added; `worker-local` does not.** Four producers spawning, from "
        f"{cols[0].split('(')[1].rstrip(')')} to {cols[-1].split('(')[1].rstrip(')')} workers: the reference goes from {ref[0]:.0f} to {ref[-1]:.0f} ns, plain Tokio from {pt[0]:.0f} to {pt[-1]:.0f}, "
        f"`worker-local` from {wl[0]:.0f} to {wl[-1]:.0f}. `worker-local` is below plain Tokio at every worker count measured. *(high)*"
    )

    # Latency, memory.
    t = lambda s: micro[(s, "timer_accuracy [ms_late]")]
    assert apart_lower(t("worker-local"), t("plain-tokio"))
    cl = lambda s: micro[(s, "cancel_latency [us_to_observe]")]
    mem = lambda s: micro[(s, "idle_memory [bytes_per_idle_task]")]
    assert apart_higher(mem("worker-local"), mem("plain-tokio")) and apart_lower(mem("worker-local"), mem("turul-tokio"))
    pp = lambda s: micro[(s, "wake_pingpong [ns_per_roundtrip]")]
    out.append(
        f"- **Timers are {t('plain-tokio').median / t('worker-local').median:.0f}× more precise on native; an idle task is not cheaper.** A 1 ms timer fires "
        f"{t('worker-local').median:.2f} ms late on `worker-local` and {t('plain-tokio').median:.2f} ms on plain Tokio (Tokio's timer wheel ticks at 1 ms). A cancelled task is seen to stop in "
        f"{cl('worker-local').median:.1f} µs against {cl('plain-tokio').median:.1f}. An idle task costs {mem('worker-local').median:.0f} bytes on `worker-local`, {mem('reference').median:.0f} on the reference, "
        f"{mem('plain-tokio').median:.0f} on plain Tokio and {mem('turul-tokio').median:.0f} on the Turul Tokio backend. A wake-up across threads, the ping-pong workload, costs "
        f"{min(pp(s).median for s in SERIES):.0f} to {max(pp(s).median for s in SERIES):.0f} ns over all series. *(high for timers, medium for the rest)*"
    )

    # Bursts.
    cols = sorted(k[1] for k in b if k[0] == "worker-local")
    big = [k for k in cols if k >= 256]
    assert all(apart_lower(b[("worker-local", k)], b[("plain-tokio", k)]) for k in cols)
    assert all(apart_higher(b[("reference", k)], b[("plain-tokio", k)]) for k in cols)
    out.append(
        "- **Burst size does not change the order.** Four producers spawning 64 to 1,024 tasks each: `worker-local` is below plain Tokio at every size "
        f"({spread([b[('worker-local', k)].median / b[('plain-tokio', k)].median for k in cols])} of its time), and the reference above it. *(medium: seven processes)*"
    )

    out += skew_findings(skew)
    out += event_cost_findings(http, threads)
    out += experiment_findings(experiment)
    out += http_findings(http, c[("reference", "outside/trivial (6)")].median / c[("worker-local", "outside/trivial (6)")].median)
    return out


def measured_at():
    """The revision each set of results records, with the files that had changed and were not committed."""
    env = dict(line.split("\t", 1) for line in (CONTRACT / "candidate-env.tsv").read_text().splitlines()[1:])
    http = dict(line.split("=", 1) for line in (CONCURRENCY / "candidates.env").read_text().splitlines() if "=" in line)
    assert env["revision"] == http["revision"]
    return (
        f"Revision measured: `{env['revision'][:12]}`; files changed and not committed at the time: {env['dirty_files']} for the "
        f"scheduler results and {http['dirty']} for the HTTP results (result files, documents and scripts, no crate source)."
    )


def skew_findings(skew):
    if not skew:
        return []
    out = []
    first_party = ["borrowed", "worker-local", "borrowed-slots", "worker-local-slots"]
    loads = sorted({k[1].split(" at ")[1] for k in skew})
    low, high = loads[0], loads[-1]
    units = ("short_p99_us", "short_p999_us", "control_p99_us")
    others = ("reference", "plain-tokio")
    cell = lambda s, unit: skew[(s, f"{unit} at {high}")]
    assert all(cell(s, unit).median < cell(other, unit).median for s in first_party for unit in units for other in others)
    apart = [s for s in first_party if all(cell(s, unit).hi < cell(other, unit).lo for unit in units for other in others)]
    assert len(apart) < len(first_party), apart
    heavy = [skew[(s, f"heavy_p50_us at {high}")].median / skew[("reference", f"heavy_p50_us at {high}")].median for s in first_party]
    assert max(abs(h - 1) for h in heavy) < 0.05, heavy
    ratio = lambda unit, other: [cell(s, unit).median / cell(other, unit).median for s in first_party]
    low_spread = [skew[(s, f"short_p99_us at {low}")].median for s in SERIES]
    separated = ", ".join(f"`{s}`" for s in apart) if apart else "none of them"
    out.append(
        f"- **Under a skewed load at {high} of capacity the first-party candidates have lower tail medians, not all of them separably.** Short requests' 99th percentile is "
        f"{spread(ratio('short_p99_us', 'reference'))} of the reference's and {spread(ratio('short_p99_us', 'plain-tokio'))} of plain Tokio's; the 99.9th is "
        f"{spread(ratio('short_p999_us', 'reference'))} and {spread(ratio('short_p999_us', 'plain-tokio'))}; the control requests' (status and cancel, almost no work) "
        f"99th is {spread(ratio('control_p99_us', 'reference'))} and {spread(ratio('control_p99_us', 'plain-tokio'))}. Intervals are apart from both the reference and plain Tokio "
        f"on all three for {separated}. The median of the heavy requests (1 ms of work) is within {max(abs(h - 1) for h in heavy) * 100:.0f}% of the reference's. "
        f"At {low} the medians of the short requests' 99th percentile lie within {(max(low_spread) / min(low_spread) - 1) * 100:.0f}% of one another over all series. "
        "Nothing was lost in any run. *(low to medium: five processes a cell, and the size of the effect differs between sessions)*"
    )
    return out


def event_cost_findings(http, threads):
    if not http or not threads:
        return []
    candidates = CANDIDATES

    def instructions(server):
        runs = http[("Events", 1000, server)]
        return statistics.median(r["instructions"] for r in runs) / (statistics.median(r["events"] for r in runs))

    ratios = {s: instructions(s) / instructions("tokio") for s in candidates}
    assert max(ratios.values()) / min(ratios.values()) < 1.05 and min(ratios.values()) > 1.5, ratios
    user = lambda s: statistics.median(r[0] for r in threads[(s, "workers")])
    system = lambda s: statistics.median(r[1] for r in threads[(s, "workers")])
    assert all(user(s) > 1.2 * user("tokio") and system(s) > 1.3 * system("tokio") for s in candidates), [
        (user(s), system(s)) for s in ["tokio"] + candidates
    ]
    reactor = [statistics.median(r[0] + r[1] for r in threads[(s, "reactor thread")]) for s in candidates]
    assert max(reactor) < 2.0, reactor
    return [
        "- **The extra cost of an event on native is on the workers, in both user and system time.** "
        f"A server running any native candidate executes {spread(list(ratios.values()))} Tokio's instructions for each event (the candidates within "
        f"{(max(ratios.values()) / min(ratios.values()) - 1) * 100:.0f}% of one another). By the kernel's per-thread counters the workers' user time for an event is "
        f"{min(user(s) for s in candidates):.1f} to {max(user(s) for s in candidates):.1f} µs on the candidates and {user('tokio'):.1f} on Tokio, while their system time is "
        f"{min(system(s) for s in candidates):.1f} to {max(system(s) for s in candidates):.1f} µs against {system('tokio'):.1f}; the reactor thread adds {min(reactor):.1f} to {max(reactor):.1f} µs. "
        "Which code and which calls take it is not measured here (the next paragraph tests one source). An earlier session, in which each server "
        "was loaded by a client of its own backend, showed no difference in user time, so the split is sensitive to how the load arrives. *(low to medium)*"
    ]


def experiment_findings(data):
    if not data:
        return []

    def per_unit(workload, server, key):
        runs = data[(workload, 1000, server)]
        count = statistics.median(r["per_second" if workload == "Immediate" else "events"] for r in runs)
        return statistics.median(r[key] for r in runs) / count

    out = []
    gains, shares = [], []
    for base in ("reference", "worker-local"):
        before, after, floor = (per_unit("Events", s, "instructions") for s in (base, base + "+experiment", "tokio"))
        gains.append(1 - after / before)
        shares.append((before - after) / (before - floor))
    assert all(0.05 < g < 0.2 for g in gains) and all(0.1 < x < 0.35 for x in shares), (gains, shares)
    requests = [per_unit("Immediate", s, "instructions") for s in ("reference", "reference+experiment", "worker-local", "worker-local+experiment")]
    assert abs(requests[1] / requests[0] - 1) < 0.01 and abs(requests[3] / requests[2] - 1) < 0.01, requests
    out.append(
        "- **Waking the reactor only for an earlier timer removes about a tenth of an event's instructions and none of a request's, and leaves most of the gap to Tokio.** "
        "On a patched copy of `async-io` (an experiment, not kept; the last section), the processor's instructions for an event fall by "
        f"{min(gains) * 100:.0f}% to {max(gains) * 100:.0f}% on the reference and `worker-local`, which is {min(shares) * 100:.0f}% to {max(shares) * 100:.0f}% of the difference between each and Tokio. "
        "A request's instructions do not change (within 1%); timer lateness is compared in the last section. "
        "Most of what native spends on an event beyond Tokio is therefore not explained: it does not change with the choice among these candidates, and this wake-up is a fifth of it. *(medium)*"
    )
    return out


def http_findings(http, c_spawn_ratio):
    if not http:
        return []
    servers = ["tokio"] + CANDIDATES
    out = []

    def runs(workload, server):
        return http[(workload, 1000, server)]

    def median(workload, server, key):
        return statistics.median(r[key] for r in runs(workload, server))

    def span(workload, server, key):
        values = [r[key] for r in runs(workload, server)]
        return min(values), max(values)

    def per_unit(workload, server):
        work = median(workload, server, "per_second" if workload == "Immediate" else "events")
        work = work if workload == "Immediate" else work / RUN_SECONDS
        return median(workload, server, "cpu") / work

    # Closed-loop requests.
    rps = [median("Immediate", s, "per_second") for s in CANDIDATES]
    assert (max(rps) - min(rps)) / min(rps) < 0.02, rps
    cost = [per_unit("Immediate", s) / per_unit("Immediate", "tokio") for s in CANDIDATES]
    served = [r / median("Immediate", "tokio", "per_second") for r in rps]
    assert all(span("Immediate", s, "per_second")[1] < span("Immediate", "tokio", "per_second")[0] for s in CANDIDATES)
    assert all(r["failed"] == 0 for server in servers for r in runs("Immediate", server) + runs("Events", server))
    out.append(
        "- **No candidate changes HTTP throughput.** With 1,000 clients on four workers every native candidate serves "
        f"{min(rps):.0f} to {max(rps):.0f} requests a second, {spread(served)} of Tokio's {median('Immediate', 'tokio', 'per_second'):.0f}, with no run's range reaching Tokio's, and costs "
        f"{spread(cost)} of Tokio's CPU for each request. The candidates are within {(max(rps) - min(rps)) / min(rps) * 100:.1f}% of one another while their spawn costs differ "
        f"by a factor of {c_spawn_ratio:.0f}: that difference in spawn cost does not show in HTTP throughput here. No failed request in any run. *(medium: five runs a cell)*"
    )

    # p99 of closed-loop requests.
    first_party = [s for s in CANDIDATES if s != "reference"]
    assert all(span("Immediate", s, "p99_us")[1] < span("Immediate", "reference", "p99_us")[0] for s in first_party)
    assert all(span("Immediate", s, "p99_us")[1] < span("Immediate", "tokio", "p99_us")[0] for s in first_party)
    p99 = lambda s: median("Immediate", s, "p99_us") / 1000
    assert max(p99(s) for s in first_party) < 0.55 * min(p99("reference"), p99("tokio"))
    out.append(
        "- **The first-party candidates halve the 99th-percentile request latency at that load.** "
        f"{min(p99(s) for s in first_party):.1f} to {max(p99(s) for s in first_party):.1f} ms against {p99('reference'):.1f} on the reference and {p99('tokio'):.1f} on Tokio; every first-party run is below every run of the other two. "
        "A closed loop at full load measures queueing, so this is a tail and fairness result, not a speed result. *(medium)*"
    )

    # Events.
    ev = {s: per_unit("Events", s) / per_unit("Events", "tokio") for s in CANDIDATES}
    cpu_span = {s: span("Events", s, "cpu") for s in servers}
    for s in first_party:
        lo, hi = cpu_span[s]
        rlo, rhi = cpu_span["reference"]
        assert lo <= rhi and rlo <= hi, s
    assert all(median("Events", s, "late_p99") < median("Events", "tokio", "late_p99") for s in CANDIDATES)
    overlapping = [s for s in CANDIDATES if span("Events", s, "late_p99")[1] >= span("Events", "tokio", "late_p99")[0]]
    ranges = (
        "every run of every candidate is below every run of Tokio"
        if not overlapping
        else "the runs overlap Tokio's for " + ", ".join(f"`{s}`" for s in overlapping)
    )
    out.append(
        "- **Open event streams cost native more CPU than Tokio, and no candidate is shown to change that.** With 1,000 open streams every native candidate costs "
        f"{spread(list(ev.values()))} of Tokio's CPU for each event (`{min(ev, key=ev.get)}` the lowest at {min(ev.values()):.2f}×, `{max(ev, key=ev.get)}` the highest at {max(ev.values()):.2f}×); "
        "the runs of each first-party candidate overlap the reference's, so the order among them is not established. The median 99th percentile of event lateness is lower on every native candidate "
        f"({min(median('Events', s, 'late_p99') for s in CANDIDATES) / 1000:.2f} to {max(median('Events', s, 'late_p99') for s in CANDIDATES) / 1000:.2f} ms against Tokio's {median('Events', 'tokio', 'late_p99') / 1000:.2f}); {ranges}, "
        "and no run failed. *(medium)*"
    )
    return out


def http_cells(data):
    """Cells over the runs of each HTTP server: the median, with the smallest and largest run as the interval."""
    cells = {}
    for (workload, active, server), runs in data.items():
        if active != 1000:
            continue
        def make(values):
            return Cell(statistics.median(values), min(values), max(values))
        if workload == "Immediate":
            work = [r["per_second"] for r in runs]
            cells[(server, "requests a second")] = make(work)
            cells[(server, "CPU µs per request")] = make([r["cpu"] / r["per_second"] * 1e6 for r in runs])
            cells[(server, "request p99 ms")] = make([r["p99_us"] / 1000 for r in runs])
        else:
            cells[(server, "CPU µs per event")] = make([r["cpu"] / (r["events"] / RUN_SECONDS) * 1e6 for r in runs])
            cells[(server, "instructions per event")] = make([r["instructions"] / r["events"] for r in runs])
            cells[(server, "event lateness p99 ms")] = make([r["late_p99"] / 1000 for r in runs])
    return cells


def leaders_section(sched, micro, skew, http):
    """For each workload, the candidate with the best median, the candidates the data do not separate from it, and how plain Tokio compares."""
    groups = [
        ("spawn and join", sched["sites"], [k for k in dict.fromkeys(k[1] for k in sched["sites"]) if "trivial" in k], True),
        ("producers (ns a task)", sched["producers"], [1, 2, 4, 8], True),
        ("worker scaling (ns)", sched["workers"], list(dict.fromkeys(k[1] for k in sched["workers"])), True),
        ("burst size (ns a task)", sched["bursts"], sorted({k[1] for k in sched["bursts"]}), True),
        ("yields and message pairs (ns)", sched["sites"], [k for k in dict.fromkeys(k[1] for k in sched["sites"]) if "trivial" not in k], True),
    ]
    micro_columns = list(dict.fromkeys(k[1] for k in micro))
    groups += [("latency, throughput, memory", micro, [c for c in micro_columns if not c.startswith(("spawn_join", "mpsc_throughput"))], True)]
    groups += [("channel throughput (higher is better)", micro, [c for c in micro_columns if c.startswith("mpsc_throughput")], False)]
    if skew:
        groups += [("tail under skew", skew, [k for k in dict.fromkeys(k[1] for k in skew) if k.split(" at ")[0] in ("short_p99_us", "short_p999_us", "control_p99_us", "control_p999_us")], True)]
    if http:
        cells = http_cells(http)
        groups += [("HTTP and event streams", cells, ["CPU µs per request", "request p99 ms", "CPU µs per event", "instructions per event", "event lateness p99 ms"], True)]
        groups += [("HTTP throughput (higher is better)", cells, ["requests a second"], False)]
    body = []
    for name, cells, columns, lower in groups:
        for column in columns:
            present = [(cells[(s, column)], s) for s in CANDIDATES if (s, column) in cells]
            if not present:
                continue
            pick = min if lower else max
            leader, who = pick(present, key=lambda pair: pair[0].median)
            level = [s for cell, s in present if s != who and cell.overlaps(leader)]
            tokio = cells.get(("plain-tokio" if ("plain-tokio", column) in cells else "tokio", column))
            if tokio is None or str(column).startswith("mpsc_throughput"):
                versus = "not like with like" if str(column).startswith("mpsc_throughput") else ""
            elif (leader.hi < tokio.lo) if lower else (leader.lo > tokio.hi):
                versus = "leader ahead"
            elif (tokio.hi < leader.lo) if lower else (tokio.lo > leader.hi):
                versus = "Tokio ahead"
            else:
                versus = "level"
            body.append([name, str(column), who, ", ".join(level) or "none", versus])
            name = ""
    out = ["## Which candidate leads each workload\n"]
    out.append(
        "The candidate with the best median in each column, the candidates whose intervals overlap its (the data do not separate them), and "
        "whether the leader is apart from plain Tokio (the Turul Tokio backend is in the tables below). Intervals are 95% bootstrap intervals "
        "for the process medians, and the smallest to largest run for the HTTP rows. `reference` is the default.\n"
    )
    out.append(table(["workload", "column", "leader", "not separated from it", "against plain Tokio"], body))
    out.append("")
    return out


def experiment_section():
    http_path, threads, accuracy = CONCURRENCY / "timer-notify.tsv", thread_data("timer-notify-threads.tsv"), CONTRACT / "timer-notify-timer-accuracy.tsv"
    if not (http_path.exists() and threads and accuracy.exists()):
        return [], None
    data = load_http(http_path)
    servers = ["tokio", "reference", "reference+experiment", "worker-local", "worker-local+experiment"]
    out = ["## Experiment: waking the reactor only for an earlier timer\n"]
    out.append(
        "`async-io` 2.7.0's `insert_timer` calls the reactor's `notify` on every timer it registers, which is a `kevent` system call on the "
        "registering worker and a wake-up of the thread blocked in the reactor. The experiment (`benchmarks/concurrency/async-io-timer-notify.patch`, "
        "a patch to a scratch copy of the crate that the workspace does not use) notifies only when the new timer is earlier than the time the blocked "
        "reactor would wake by itself, and makes the reactor look at the queue again after arming. Each candidate below runs on both "
        "(`<candidate>+experiment` is the patched crate); the order of the servers rotates each run.\n"
    )
    out += http_tables(data, servers, "###")
    out += thread_section(threads, servers, "###")
    late = {r["series"]: r for r in rows(accuracy)}
    out.append(
        f"Timers stay punctual: a 1 ms timer fires {number(late['base']['median']):.3f} ms late without the patch and {number(late['exp']['median']):.3f} ms with it "
        "(`timer_accuracy`, six workers, five processes each).\n"
    )
    return out, data


LIMITS = """## Limits

- One host (macOS, Apple M5 Max, 18 cores); no Linux, no Lambda, and a 2 to 18 worker range. The kernel's wake-up, timer and socket paths differ on Linux.
- Every cell runs on the multi-thread flavour. There is no current-thread data here.
- Five to seven fresh processes for each cell of the micro and scheduler studies, five runs for each HTTP cell, and five for the skew cells. An interval that overlaps another's does not show a difference, and the ordering of candidates the intervals do not separate is not established.
- Plain Tokio's channel is Tokio's own, so channel throughput is not a scheduler comparison. The Turul tokio backend and the native candidates share one channel.
- The HTTP load is closed-loop with one client process of eight workers on the same host; the skew study is open-loop with dispatch from one thread.
- Adaptive placement (thread-per-core, connections owned by a worker) is not built, so it is not in this matrix; class-aware scheduling and worker affinity are not built either (ADR-009 D3).
- The worker-identity experiment for reactor wake-ups (ADR-009 D7) is not run. The one reactor experiment here changes `async-io`, a dependency that the workspace does not patch.
- The tail and fairness data are the skew study's and the HTTP latency percentiles; the executor's own fairness tests (`crates/turul-rt-executor/tests/fairness.rs`) pass on every mode but are correctness tests, not measurements.
- No candidate is selected as the default by this document. The rule that would select one is ADR-009 D10, and the maintainer approves it.
"""


def main():
    target = sys.argv[1]
    parts = [
        "# Runtime candidate matrix\n",
        "Generated by `benchmarks/report/build_candidates.py` from the TSVs under `benchmarks/runtime-contract/` "
        f"(`candidate-*.tsv`, produced by `run_candidates.sh`) and `benchmarks/concurrency/candidates.tsv`, measured with the HTTP harness before it moved to the `turul-http` repository. {measured_at()} Do not edit by hand.\n",
    ]
    sched, sched_cells = sections()
    micro, micro_cells = micro_section()
    skew, skew_cells = skew_section()
    http, http_data = http_section()
    http += thread_section(thread_data(), ["tokio"] + CANDIDATES)
    experiment, experiment_data = experiment_section()
    leaders = leaders_section(sched_cells, micro_cells, skew_cells, http_data)
    parts += findings(sched_cells, micro_cells, http_data, skew_cells, thread_data(), experiment_data) + [""] + leaders + sched + [""] + micro + skew + http + experiment + [LIMITS]
    Path(target).write_text("\n".join(parts) + "\n")


if __name__ == "__main__":
    main()
