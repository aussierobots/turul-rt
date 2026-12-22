#!/usr/bin/env python3
"""Writes docs/plans/scheduler-results.md from the scheduler, wake-up and compile-time TSVs.

Usage: build_schedulers.py OUTPUT.md. Every figure is computed from the files under benchmarks/runtime-contract/, and
each qualitative claim is asserted, so a changed measurement stops the build instead of leaving a stale sentence.
"""
import statistics
import sys
from pathlib import Path

import candidate_tables as tables
from candidate_tables import CONTRACT, Cell, grid, number, ratio_table, rows, table

CANDIDATES = [
    "reference", "borrowed", "worker-local", "borrowed-slots", "worker-local-slots", "worker-local-handoff",
    "worker-local-watched", "worker-local-selective", "owned", "owned-lending",
]
tables.SERIES = ["plain-tokio", "turul-tokio", *CANDIDATES]
FIRST_PARTY = CANDIDATES[1:]


def measured(name):
    env = {r["key"]: r["value"] for r in rows(CONTRACT / name)}
    return f"`{name}`: revision `{env['revision'][:12]}`, {env['dirty_files']} files changed and not committed"


def against_tokio(groups):
    """For each candidate, the scheduler cells in which it is apart below, apart above or overlapping the Tokio backend."""
    body, counts = [], {}
    for candidate in CANDIDATES:
        lower = higher = same = 0
        for cells in groups.values():
            for (series, column), cell in cells.items():
                if series != candidate:
                    continue
                base = cells[("turul-tokio", column)]
                if cell.overlaps(base):
                    same += 1
                elif cell.median < base.median:
                    lower += 1
                else:
                    higher += 1
        counts[candidate] = (lower, higher, same)
        body.append([candidate, str(lower), str(higher), str(same)])
    return table(["candidate", "cheaper than the Tokio backend", "dearer", "not distinguished"], body), counts


def wake_ups():
    data = rows(CONTRACT / "wake-ups.tsv")
    series = list(dict.fromkeys(r["series"] for r in data))
    out, cells = ["## Messages between tasks\n"], {}
    out.append(
        "A pair of tasks passing messages: workers, channel, placement and pairs name the column. `slot` is a hand-written "
        "channel, `frames` and `async-channel` are the two the transports use. Nanoseconds a message; lower is better. Six of the "
        "ten candidates are measured here (not `borrowed`, `borrowed-slots`, `owned` or `owned-lending`), against plain Tokio "
        "and not the Tokio backend.\n"
    )
    for unit, title in [("ns_per_message", "Elapsed time"), ("cpu_ns_per_message", "CPU time")]:
        picked = {}
        for r in data:
            if r["unit"] == unit and r["build"] == "timed":
                column = f"{r['workers']}w {r['link']} {r['placement']} {r['pairs']}p"
                picked[(r["series"], column)] = Cell(number(r["median"]), number(r["low"]), number(r["high"]))
        cells[unit] = picked
        columns = list(dict.fromkeys(k[1] for k in picked))
        out.append(f"### {title}\n")
        body = []
        for column in columns:
            best = min(picked[(s, column)].median for s in series)
            body.append([column] + [
                f"**{picked[(s, column)].median:.0f}**" if picked[(s, column)].median == best else f"{picked[(s, column)].median:.0f}"
                for s in series
            ])
        out.append(table(["case"] + series, body))
        out.append("")
    return out, cells


def server_load():
    data = rows(CONTRACT / "wake-ups-load.tsv")
    out = ["## A connection server at equal offered load\n"]
    out.append("Four workers, 1,024 connections. Latency in microseconds of the short requests, median of the runs with its range. The "
        "series are those of the message study.\n")
    body = [[
        r["load"], r["series"], f"{number(r['short_p50_us']):.0f}",
        f"{number(r['short_p99_us']):.0f} ({number(r['short_p99_low']):.0f}–{number(r['short_p99_high']):.0f})",
        f"{number(r['short_p999_us']):.0f}", f"{number(r['server_cpu_us_per_request']):.1f}", r["runs"],
    ] for r in data]
    out.append(table(["load", "series", "p50", "p99 (range)", "p999", "server CPU µs/request", "runs"], body))
    return out, {(r["load"], r["series"]): r for r in data}


TIMERS = 200 * 100


def idle():
    cells = {}
    for r in rows(CONTRACT / "wake-ups-idle.tsv"):
        cells[(r["workload"], r["series"], r["unit"])] = Cell(number(r["median"]), number(r["low"]), number(r["high"]))
    series = list(dict.fromkeys(k[1] for k in cells))
    out = ["## Idle and sparse work\n"]
    out.append(
        "`idle` sleeps for five seconds; `sparse` does 1,000 rounds of a 5 ms sleep and one trivial spawn and join; `timers` has "
        "200 tasks each take 100 sleeps of 1 to 10 ms, 20,000 timers that all fire. CPU time "
        "of the whole process in milliseconds and its involuntary context switches, median (range). The candidates are those of "
        "the message study, against the Tokio backend.\n"
    )
    body = [[s] + [cells[(w, s, u)].text() for w in ("idle", "sparse", "timers") for u in ("cpu_ms", "involuntary_switches")]
            + [f"{(cells[('timers', s, 'cpu_ms')].median - cells[('idle', s, 'cpu_ms')].median) / TIMERS * 1e3:.2f}"] for s in series]
    out.append(table(["series", "idle CPU ms", "idle switches", "sparse CPU ms", "sparse switches", "timers CPU ms", "timers switches",
                      "CPU µs a timer above idle"], body))
    return out, cells


def compile_times():
    groups = {}
    for r in rows(CONTRACT / "facade-compile-times.tsv"):
        groups.setdefault((r["consumer"], r["command"], r["state"]), []).append((number(r["seconds"]), r["crates"]))
    out = ["## What an application compiles through the facade\n"]
    out.append("Median seconds of the runs, with the number of crates compiled.\n")
    body = [
        [consumer, command, state, f"{statistics.median(s for s, _ in runs):.2f}", runs[0][1], str(len(runs))]
        for (consumer, command, state), runs in groups.items()
    ]
    out.append(table(["backends", "command", "state", "seconds", "crates", "runs"], body))
    return out


def findings(groups, counts, wake, load, rest):
    sites, producers = groups["sites"], groups["producers"]
    out = ["## What the measurements say\n"]

    spawn = [producers[("worker-local", n)].median / producers[("turul-tokio", n)].median for n in (1, 2, 4, 8)]
    slow = [producers[("reference", n)].median / producers[("turul-tokio", n)].median for n in (1, 2, 4, 8)]
    for n in (1, 2, 4, 8):
        assert producers[("worker-local", n)].hi < producers[("turul-tokio", n)].lo
        assert producers[("reference", n)].lo > producers[("turul-tokio", n)].hi
    out.append(
        f"- **Spawn and join, one to eight producers.** `worker-local` takes {min(spawn):.2f}× to {max(spawn):.2f}× the Tokio "
        f"backend's time and the reference {min(slow):.2f}× to {max(slow):.2f}×."
    )

    column = "inside/pingpong (12)"
    base = sites[("turul-tokio", column)].median
    pair = {s: sites[(s, column)].median / base for s in CANDIDATES}
    assert min(pair, key=pair.get) == "worker-local-watched" and pair["worker-local-watched"] > 1
    others = [v for s, v in pair.items() if s != "worker-local-watched"]
    out.append(
        f"- **Message pairs on the scheduler harness, twelve workers.** No candidate reaches the Tokio backend: the watched "
        f"mode is nearest at {pair['worker-local-watched']:.2f}× its time, and the others take {min(others):.2f}× to {max(others):.2f}×."
    )

    ns = wake["ns_per_message"]
    cases = ["4w async-channel spread 1p", "14w slot spread 1p", "4w slot spread 1p"]
    watched = "worker-local-watched"
    for case in cases:
        assert min((s for s, c in ns if c == case), key=lambda s: ns[(s, case)].median) == watched
    for case in cases[:2]:
        assert all(ns[(watched, case)].hi < cell.lo for (s, c), cell in ns.items() if c == case and s != watched)
    frames = "4w frames spread 1p"
    assert ns[("plain-tokio", frames)].median < ns[(watched, frames)].median
    assert ns[("plain-tokio", frames)].overlaps(ns[(watched, frames)])
    said = ", ".join(f"{ns[(watched, c)].median:.0f} ns against {ns[('plain-tokio', c)].median:.0f} on plain Tokio (`{c}`)" for c in cases)
    out.append(
        f"- **A lone pair on several workers**, on the `slot` and `async-channel` channels, has its lowest median in the watched "
        f"mode: {said}. The ranges are apart for the first two. On `frames` plain Tokio's median is lower "
        f"({ns[('plain-tokio', frames)].median:.0f} against {ns[(watched, frames)].median:.0f} ns, ranges overlapping)."
    )

    cpu = {s: rest[("sparse", s, "cpu_ms")] for s in dict.fromkeys(k[1] for k in rest)}
    for s in ("worker-local-handoff", "worker-local-selective"):
        assert cpu[s].hi < cpu["turul-tokio"].lo
    assert cpu["worker-local-watched"].lo > cpu["reference"].hi
    ratio = {s: c.median / cpu["turul-tokio"].median for s, c in cpu.items()}
    assert all(rest[("idle", s, "cpu_ms")].overlaps(rest[("idle", "turul-tokio", "cpu_ms")]) for s in cpu)
    out.append(
        f"- **Sparse work costs the watched mode the most CPU**: {ratio['worker-local-watched']:.2f}× the Tokio backend. The "
        f"hand-off and selective modes take {ratio['worker-local-handoff']:.2f}× and {ratio['worker-local-selective']:.2f}×, and "
        f"the reference {ratio['reference']:.2f}×. A runtime that only sleeps costs about the same on every series."
    )

    idle_cpu = {s: rest[("idle", s, "cpu_ms")].median for s in cpu}
    timer = {s: (rest[("timers", s, "cpu_ms")].median - idle_cpu[s]) / TIMERS * 1e3 for s in cpu}
    native = [s for s in cpu if s != "turul-tokio"]
    for s in native:
        assert rest[("timers", s, "cpu_ms")].lo > rest[("timers", "turul-tokio", "cpu_ms")].hi
        assert rest[("timers", s, "cpu_ms")].overlaps(rest[("timers", "reference", "cpu_ms")])
    out.append(
        f"- **A fired timer costs more CPU on every native form measured**: {min(timer[s] for s in native):.2f} to "
        f"{max(timer[s] for s in native):.2f} µs above idle against {timer['turul-tokio']:.2f} µs on the Tokio backend. Each "
        "range overlaps the reference's, so no scheduling policy changes it."
    )

    first = [s for s in dict.fromkeys(k[1] for k in load) if s.startswith("worker-local")]
    ceiling = max(number(load[("0.8", s)]["short_p99_high"]) for s in first)
    floors = [number(load[("0.8", s)]["short_p99_low"]) for s in ("reference", "plain-tokio")]
    assert ceiling >= min(floors)
    worst = max(number(load[("0.8", s)]["short_p99_us"]) for s in first)
    assert worst < min(number(load[("0.8", s)]["short_p99_us"]) for s in ("reference", "plain-tokio"))
    out.append(
        f"- **Server tail at load 0.8.** Every `worker-local` mode measured has a lower median p99 than the reference and "
        f"plain Tokio; their ranges overlap, so this run does not resolve the difference. At 0.3 and 0.6 the ranges are wide and no order is claimed."
    )

    lower = max(FIRST_PARTY, key=lambda s: counts[s][0] - counts[s][1])
    every = [c for cells in groups.values() for (s, c) in cells if s == "turul-tokio"]
    total, spawning = len(every), sum("yields" not in str(c) and "pingpong" not in str(c) for c in every)
    out.append(f"- **Over every scheduler cell**, the counts below; `{lower}` has the best balance. Most cells measure spawning ({spawning} of {total}), so the counts weigh it heavily. No candidate wins all of them.")
    return out


def main():
    body, groups = tables.sections()
    micro, _ = tables.micro_section()
    skew, _ = tables.skew_section()
    summary, counts = against_tokio(groups)
    wake, wake_cells = wake_ups()
    load, load_rows = server_load()
    rest, rest_cells = idle()
    head = [
        "# Scheduler results\n",
        "Generated by `benchmarks/report/build_schedulers.py`; do not edit by hand. One macOS host (Apple M5 Max, 18 cores), "
        "no Linux. Other processes were running on the host, and the environment files do not record the load. No default is selected here. "
        "HTTP and event-stream figures are kept in the `turul-http` repository.\n",
        "Measured at: " + "; ".join(measured(n) for n in ("candidate-env.tsv", "wake-ups-env.tsv", "wake-ups-idle-env.tsv", "facade-compile-times-env.tsv")) + ".\n",
    ]
    parts = head + findings(groups, counts, wake_cells, load_rows, rest_cells) + ["", summary, ""]
    parts += body + [""] + micro + skew + [""] + wake + load + [""] + rest + [""] + compile_times()
    Path(sys.argv[1]).write_text("\n".join(parts) + "\n")


if __name__ == "__main__":
    main()
