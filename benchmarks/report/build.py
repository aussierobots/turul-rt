#!/usr/bin/env python3
"""Fills the report template's placeholders with tables computed from the study files. Every number on the page comes from here.

Usage: build.py OUTPUT_HTML. Reads the .tsv files under benchmarks/; reads nothing outside the repository."""
import collections, csv, glob, os, re, statistics, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
LC = REPO + "/benchmarks/listen-control"


def tsv(path):
    with open(path) as handle:
        return list(csv.DictReader(handle, delimiter="\t"))


def kv(text):
    out = {}
    for part in text.split(";"):
        if "=" in part:
            key, value = part.split("=", 1)
            out[key] = value
    return out


def table(headers, rows, numeric_from=1, note=None):
    head = "".join(f'<th class="{"n" if i >= numeric_from else ""}">{h}</th>' for i, h in enumerate(headers))
    body = ""
    for row in rows:
        body += "<tr>" + "".join(f'<td class="{"n" if i >= numeric_from else ""}">{c}</td>' for i, c in enumerate(row)) + "</tr>"
    html = f'<div class="frame"><table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>'
    if note:
        html += f'<p class="note">{note}</p>'
    return html


def med(values):
    return f"{statistics.median(values):g}" if values else "-"


def colocation():
    rows = [r for f in ("colocation-untraced.tsv", "colocation.tsv") for r in tsv(f"{LC}/{f}") if r["failed"].isdigit()]
    cell = collections.defaultdict(list)
    for r in rows:
        cell[(r["server"], r["client"], int(r["clients"]))].append(int(r["failed"]))
    names = [
        ("shared", "tokio", "One shared runtime, tokio"),
        ("shared", "native", "One shared runtime, native"),
        ("split", "tokio", "Separate runtimes, one process, tokio"),
        ("split", "native", "Separate runtimes, one process, native"),
        ("threads", "tokio", "Server on a runtime, plain-thread clients, tokio"),
        ("threads", "native", "Server on a runtime, plain-thread clients, native"),
        ("mio", "control", "Control server and clients, one process"),
        ("control", "control", "Control, separate processes"),
    ]
    out = []
    for s, c, label in names:
        cells = []
        for n in (500, 1000, 2000):
            v = cell[(s, c, n)]
            cells.append(f"{sum(1 for x in v if x)} of {len(v)} ({med(v)})")
        out.append([label] + cells)
    return table(["Configuration", "500 clients", "1,000", "2,000"], out,
                 note="Runs with failures out of 12 (two independent sets of six), and the median failures a run in brackets.")


def pooled_levels(first, second, level=4500):
    rows = tsv(f"{LC}/{first}")
    if second and os.path.exists(f"{LC}/{second}"):
        rows += [r for r in tsv(f"{LC}/{second}") if int(r["clients"]) == level]
    return [r for r in rows if r["failed"].isdigit()]


SERVER_LABELS = {"control": "Independent Rust control (one event-loop thread)", "tokio": "Tokio backend", "native": "Native backend"}


def pairs_at(level):
    return [r for r in tsv(f"{LC}/pairs.tsv") if r["failed"].isdigit() and int(r["clients"]) == level]


def pairs_table():
    rows = []
    for server in ("control", "tokio", "native"):
        failed = [int(r["failed"]) for r in pairs_at(4500) if r["server"] == server]
        rows.append([SERVER_LABELS[server], f"{sum(1 for x in failed if x)} of {len(failed)}", f"{sum(failed):,}", f"{100 * sum(failed) / (4500 * len(failed)):.2f}%"])
    return table(["Server", "Runs with failures", "Failed in all", "Rate"], rows)


def burst_sentences():
    n = {}
    every = [int(r["failed"]) for r in pairs_at(4500)]
    failing = [x for x in every if x]
    n["pairs_runs"] = len(every)
    n["pairs_median_all"] = f"{statistics.median(every):g}"
    n["pairs_pct_all"] = f"{100 * statistics.median(every) / 4500:.2f}"
    n["pairs_median_failing"] = f"{statistics.median(failing):g}"
    at3000 = [int(r["failed"]) for r in pairs_at(3000)]
    n["pairs_3000"] = f"{sum(1 for x in at3000 if x)} in {len(at3000)}"
    for server in ("tokio", "native"):
        n[f"idle_{server}_med"] = f"{statistics.median([int(r['failed']) for r in pairs_at(4500) if r['server'] == server]):g}"
    work = [int(m) for r in pairs_at(4500) if r["server"] in ("tokio", "native") for m in re.findall(r"work_p99_us=(\d+)", r["server_stats"])]
    n["accept_work"] = f"{min(work)} to {max(work)}"
    # backlog study
    rows = [r for r in tsv(f"{LC}/backlog.tsv") if r["failed"].isdigit()]
    levels = sorted({int(r["clients"]) for r in rows})
    clean_to = max(level for level in levels if all(int(r["failed"]) == 0 for r in rows if int(r["clients"]) <= level))
    first_bad = min(level for level in levels if level > clean_to)
    backlogs = sorted({int(r["backlog"]) for r in rows})
    reps = len({r["rep"] for r in rows})
    per = "; ".join(f"backlog {b}, {sum(1 for r in rows if int(r['clients']) == first_bad and int(r['backlog']) == b and int(r['failed']))} of {reps}" for b in backlogs)
    n["backlog_text"] = f"{reps} runs each. No run failed at any backlog, including {backlogs[0]}, up to {clean_to:,} clients. At {first_bad:,} clients, runs with failures: {per}."
    return n


def drain_table():
    rows = [r for r in tsv(f"{LC}/drain.tsv") if r["failed"].isdigit()]
    levels = sorted({int(r["clients"]) for r in rows})
    out = []
    for pause in sorted({int(r["pause_us"]) for r in rows}):
        line = ["none" if pause == 0 else (f"{pause} µs" if pause < 1000 else f"{pause / 1000:g} ms")]
        for level in levels:
            mine = [int(r["failed"]) for r in rows if int(r["pause_us"]) == pause and int(r["clients"]) == level]
            bad = [x for x in mine if x]
            line.append(f"{len(bad)} of {len(mine)}" + (f" ({min(bad)} to {max(bad)})" if bad else ""))
        out.append(line)
    return table(["Pause after each accept batch"] + [f"{level:,} clients" for level in levels], out,
                 note="Runs with failures, and the failed requests in them. Control server, one event-loop thread.")


def busy():
    rows = pooled_levels("busy-levels.tsv", "busy-4500.tsv")
    cell = collections.defaultdict(list)
    for r in rows:
        stats = kv(r["server_stats"])
        cell[(int(r["clients"]), r["server"])].append((int(r["failed"]), int(stats["lateness_p99_us"])))
    out = []
    for n in sorted({k[0] for k in cell}):
        line = [f"{n:,}" if n else "none"]
        for server in ("tokio", "native"):
            v = cell[(n, server)]
            fails = [x[0] for x in v]
            line.append(f"{sum(1 for x in fails if x)} of {len(v)}")
            line.append(f"{sum(fails):,}")
            line.append(f"{statistics.median([x[1] for x in v]) / 1000:.1f}")
        out.append(line)
    return table(["Burst clients", "Tokio runs failing", "failed", "stream p99 ms", "Native runs failing", "failed", "stream p99 ms"], out,
                 note="A server carrying 500 open event streams (100 events, 50 ms apart) takes a burst of one-request clients from another process. "
                      "Stream p99 is the median over runs of the 99th-percentile lateness of an event against its 50 ms schedule.")


def sharedbusy():
    rows = pooled_levels("sharedbusy-levels.tsv", "sharedbusy-4500.tsv")
    cell = collections.defaultdict(list)
    for r in rows:
        cell[(int(r["clients"]), r["server"])].append(int(r["failed"]))
    out = []
    for n in sorted({k[0] for k in cell}):
        line = [f"{n:,}" if n else "none"]
        for server in ("tokio", "native"):
            v = cell[(n, server)]
            line.append(f"{sum(1 for x in v if x)} of {len(v)}")
            line.append(f"{sum(v):,}")
        out.append(line)
    return table(["Burst clients", "Tokio runs failing", "failed", "Native runs failing", "failed"], out,
                 note="The server under test also reads 500 open event streams from another server, on its own runtime, while a burst of inbound one-request clients arrives.")


SUMMARY = REPO + "/benchmarks/runtime-contract/scheduler-summary.tsv"
NAMES = {
    "plain-tokio": "Plain tokio",
    "turul-tokio": "Turul, tokio backend",
    "turul-native": "Turul, native backend",
    "direct-executor": "async-executor used directly",
    "direct-static": "async-executor, static (no registry)",
    "direct-tracked": "static plus sharded registry",
    "direct-owned": "worker-owned executors",
    "direct-roundrobin": "one executor per worker, round-robin",
}
LINES = ["plain-tokio", "turul-tokio", "turul-native", "direct-executor", "direct-static"]


def summary():
    out = {}
    for r in tsv(SUMMARY):
        if r["flavour"] != "mt":
            continue
        out[(r["workload"], int(r["workers"]), r["unit"], r["series"])] = (int(r["median"]), int(r["min"]), int(r["max"]), int(r["runs"]))
    return out


def value(table_, workload, workers, series, unit="ns_per_task"):
    entry = table_.get((workload, workers, unit, series))
    return entry[0] if entry else None


def line_chart(title, workload, table_, workers=(1, 2, 4, 6, 8, 12)):
    width, height, left, right, top, bottom = 480, 270, 46, 14, 12, 38
    top_value = max(value(table_, workload, w, s) or 0 for w in workers for s in LINES)
    step = 200 if top_value > 800 else 100
    y_max = ((top_value // step) + 1) * step
    def x(i):
        return left + i * (width - left - right) / (len(workers) - 1)
    def y(v):
        return height - bottom - v / y_max * (height - top - bottom)
    parts = [f'<svg viewBox="0 0 {width} {height}" role="img" aria-label="{title}: nanoseconds per task against workers">']
    for tick in range(0, y_max + 1, step * (2 if y_max > 800 else 1)):
        parts.append(f'<line class="grid" x1="{left}" x2="{width - right}" y1="{y(tick):.1f}" y2="{y(tick):.1f}"/>')
        parts.append(f'<text class="tick" x="{left - 6}" y="{y(tick) + 4:.1f}" text-anchor="end">{tick}</text>')
    for i, w in enumerate(workers):
        parts.append(f'<text class="tick" x="{x(i):.1f}" y="{height - bottom + 16}" text-anchor="middle">{w}</text>')
    parts.append(f'<text class="axis" x="{(left + width - right) / 2:.1f}" y="{height - 4}" text-anchor="middle">worker threads</text>')
    parts.append(f'<text class="axis" x="12" y="{(top + height - bottom) / 2:.1f}" transform="rotate(-90 12 {(top + height - bottom) / 2:.1f})" text-anchor="middle">ns per task</text>')
    for series in LINES:
        points = [(x(i), y(value(table_, workload, w, series))) for i, w in enumerate(workers) if value(table_, workload, w, series) is not None]
        if not points:
            continue
        path = " ".join(f"{px:.1f},{py:.1f}" for px, py in points)
        parts.append(f'<polyline class="ln {series}" points="{path}" fill="none"/>')
        for px, py in points:
            parts.append(f'<circle class="dot {series}" cx="{px:.1f}" cy="{py:.1f}" r="2.6"/>')
    parts.append("</svg>")
    return f'<figure><figcaption>{title}</figcaption>{"".join(parts)}</figure>'


def legend():
    items = "".join(f'<li><span class="sw {s}"></span>{NAMES[s]}</li>' for s in LINES)
    return f'<ul class="legend">{items}</ul>'


def scaling_charts():
    t = summary()
    charts = [
        line_chart("Spawned from a thread outside the runtime", "outside/immediate/trivial", t),
        line_chart("Spawned by a task on a worker", "inside/immediate/trivial", t),
        line_chart("Four tasks spawning at once", "producers4/immediate/trivial", t),
    ]
    return '<div class="charts">' + "".join(charts) + "</div>" + legend()


def scaling_table():
    t = summary()
    series = LINES + ["direct-owned"]
    rows = []
    for site, label in (("outside", "outside"), ("inside", "on a worker"), ("producers4", "four spawners")):
        for w in (1, 2, 4, 6, 8, 12):
            rows.append([f"{label}, {w}"] + [str(value(t, f"{site}/immediate/trivial", w, s) or "-") for s in series])
    return table(["Spawn site, workers"] + [NAMES[s] for s in series], rows,
                 note="Nanoseconds per task, spawn and join of a trivial task, median of runs (5 to 10 independent processes per cell). Worker-owned executors keep a task on the spawner's worker, so the figure for tasks spawned on a worker is a single thread's speed, not a balanced load.")


def phases_table():
    t = summary()
    series = ["plain-tokio", "turul-tokio", "turul-native", "direct-executor", "direct-static"]
    rows = []
    for unit, label in (("spawn_ns_per_task", "Submitting"), ("open_to_done_ns_per_task", "Completing and joining"), ("ns_per_task", "Whole run")):
        rows.append([label] + [str(value(t, "outside/gated/trivial", 6, s, unit) or "-") for s in series])
    return table(["Phase, six workers"] + [NAMES[s] for s in series], rows,
                 note="Every task waits at a gate until all are spawned, so submission is timed alone and completion afterwards. Nanoseconds per task, outside spawner.")


def shapes_table():
    t = summary()
    series = LINES + ["direct-owned"]
    rows = []
    for shape, label in (("cpu", "5 µs of computing"), ("yields", "four yields"), ("nested", "spawns and joins two children"), ("pingpong", "pairs trading eight messages")):
        for site in ("outside", "inside"):
            rows.append([f"{label}, {'outside' if site == 'outside' else 'on a worker'}"] + [str(value(t, f"{site}/immediate/{shape}", 6, s) or "-") for s in series])
    return table(["Task shape, six workers"] + [NAMES[s] for s in series], rows, note="Nanoseconds per task, median of runs.")


def wake_table():
    t = summary()
    series = ["plain-tokio", "turul-tokio", "turul-native", "direct-executor", "direct-static", "direct-owned"]
    rows = []
    for shape, label in (("yields", "four yields"), ("pingpong", "message pairs")):
        for w in (1, 2, 4, 8, 12):
            rows.append([f"{label}, {w}"] + [str(value(t, f"inside/immediate/{shape}", w, s) or "-") for s in series])
    return table(["Shape, workers"] + [NAMES[s] for s in series], rows, note="Nanoseconds per task, tasks spawned on a worker. Worker-owned executors run every task on one thread here.")


def skew_mix():
    """The offered mix of the skew workload, read from the harness that defines it."""
    mix = dict(re.findall(r"const (\w+): f64 = ([0-9.]+);", open(REPO + "/benchmarks/runtime-contract/harness/src/skew.rs").read()))
    return {key: float(value) for key, value in mix.items()}


def skew_table():
    t = summary()
    rows = []
    for load in ("0.4", "0.7"):
        wanted = [("plain-tokio", p) for p in ("shared", "local", "p2c", "classes")] + [("turul-tokio", "shared"), ("turul-native", "shared")] + [("direct-executor", p) for p in ("shared", "local", "p2c", "hybrid", "jiq", "spill", "classes")]
        for series, policy in wanted:
            key = f"skew:{policy}/{load}"
            def cell(unit):
                entry = t.get((key, 4, unit, series))
                return entry
            short, control, heavy = cell("short_p99_us"), cell("control_p99_us"), cell("heavy_p50_us")
            if not short:
                continue
            rows.append([load, f"{NAMES[series]}, {policy}", f"{short[0] / 1000:.1f} ({short[1] / 1000:.1f} to {short[2] / 1000:.1f})",
                         f"{control[0] / 1000:.1f}", f"{heavy[0] / 1000:.1f}", str(short[3])])
    return table(["Load", "Executor, policy", "Short p99 ms (range)", "Control p99 ms", "Heavy p50 ms", "Runs"], rows, numeric_from=2,
                 note=f"Four workers, open-loop arrivals: {100 * (1 - skew_mix()['HEAVY_FRACTION'] - skew_mix()['CONTROL_FRACTION']):g}% short ({skew_mix()['SHORT_MICROS']:g} µs), {100 * skew_mix()['HEAVY_FRACTION']:g}% heavy ({skew_mix()['HEAVY_MICROS'] / 1000:g} ms), {100 * skew_mix()['CONTROL_FRACTION']:g}% control. Load is the fraction of the four workers' capacity offered. "
                      "Policies: shared (one executor), local (a request pinned to a random worker, never moves), p2c (less loaded of two random workers), hybrid (as p2c weighted by work, control to the least loaded), "
                      "jiq (an idle worker if any), spill (hybrid that overflows to a shared executor), classes (heavy requests on two workers, the rest on the other two).")


CONC = REPO + "/benchmarks/concurrency"


def timers_data():
    path = CONC + "/timers.tsv"
    if not os.path.exists(path):
        return None
    cell = collections.defaultdict(list)
    for line in open(path):
        parts = line.rstrip("\n").split("\t")
        if len(parts) >= 9 and parts[1] == "timers":
            cell[(parts[0], int(parts[2]), parts[3].lower())].append(tuple(float(x) for x in parts[4:9]))
    return cell


def matrix_data(name="matrix"):
    path = f"{CONC}/{name}.tsv"
    if not os.path.exists(path) or os.path.getsize(path) == 0:
        return None
    cell = collections.defaultdict(list)
    for line in open(path):
        parts = line.rstrip("\n").split("\t")
        if len(parts) < 27:
            continue
        kv_ = {p.split("=", 1)[0]: p.split("=", 1)[1] for p in parts if "=" in p and p.split("=", 1)[0] in ("cpu_cores", "ramp_ms")}
        server, workload, active = parts[0], parts[6].lower(), int(parts[7])
        # columns after the five key=value fields: backend, workload, active, operations, per_second, p50, p99, max, ...
        base = 5
        fields = parts[base:]
        cell[(workload, active, server)].append({"rps": float(fields[4]), "p50": float(fields[5]), "p99": float(fields[6]), "failed": int(fields[15]) + int(fields[16]), "late99": float(fields[13]), "events": float(fields[11]), "cpu": float(kv_.get("cpu_cores", 0))})
    return cell


def timers_table():
    cell = timers_data()
    if not cell:
        return None
    rows = []
    for tasks in sorted({k[1] for k in cell}):
        for expiry in ("together", "random"):
            line = [f"{tasks:,} tasks, {expiry}"]
            for backend in ("tokio", "native"):
                v = cell.get((backend, tasks, expiry), [])
                if v:
                    line.append(f"{statistics.median([x[1] for x in v]):,.0f}")
                    line.append(f"{statistics.median([x[3] for x in v]) / 1000:.2f}")
                else:
                    line += ["-", "-"]
            rows.append(line)
    return table(["Timer-only run, 4 workers", "Tokio sleeps/s", "p99 late ms", "Native sleeps/s", "p99 late ms"], rows,
                 note="Tasks that only sleep 5 ms, in a loop, with no network. Together: all expire at the same instant. Random: expiries spread.")


def matrix_table():
    cell = matrix_data()
    if not cell:
        return None
    rows = []
    for workload in ("immediate", "timer", "events"):
        for active in sorted({k[1] for k in cell if k[0] == workload}):
            line = [f"{workload}, {active:,} active"]
            for server in ("tokio", "native"):
                v = cell.get((workload, active, server), [])
                if v:
                    if workload == "events":
                        line += [f"{statistics.median([x['events'] for x in v]):,.0f} events", f"{statistics.median([x['late99'] for x in v]) / 1000:.1f} late", f"{statistics.median([x['cpu'] for x in v]):.2f}", f"{sum(x['failed'] for x in v)}"]
                        continue
                    line += [f"{statistics.median([x['rps'] for x in v]):,.0f}", f"{statistics.median([x['p99'] for x in v]) / 1000:.1f}", f"{statistics.median([x['cpu'] for x in v]):.2f}", f"{sum(x['failed'] for x in v)}"]
                else:
                    line += ["-", "-", "-", "-"]
            rows.append(line)
    return table(["Workload, clients", "Tokio req/s", "p99 ms", "server CPU cores", "failed", "Native req/s", "p99 ms", "server CPU cores", "failed"], rows,
                 note="Server and load in separate processes (server 4 workers, load 8), tokio client throughout, medians of three runs; failed is the total over the runs. For the events workload (open streams) the columns give the events delivered and the p99 lateness of an event in milliseconds.")


def prune_table():
    cell = matrix_data("prune")
    if not cell:
        return None
    rows = []
    for active in sorted({k[1] for k in cell}):
        line = [f"{active:,} active"]
        for server in ("tokio", "tokio-noprune", "native", "native-noprune"):
            v = cell.get(("immediate", active, server), [])
            line.append(f"{statistics.median([x['rps'] for x in v]):,.0f} ({statistics.median([x['cpu'] for x in v]):.2f} cores)" if v else "-")
        rows.append(line)
    return table(["Immediate workload", "Tokio", "Tokio, no pruning", "Native", "Native, no pruning"], rows,
                 note="Requests a second, medians of three runs, server and load in separate processes. No pruning: the cancellation token keeps every child token for the life of its parent.")


def timers_block():
    parts = []
    timers = timers_table()
    return timers or '<p class="note">Timer-only study: pending.</p>'


def eventworkers_block():
    return eventworkers_table() or '<p class="note">Worker-count study: pending.</p>'


def http_block():
    return matrix_table() or '<p class="note">HTTP matrix: pending.</p>'


def sample_tops(backend):
    """Top-of-stack sample counts by function for the stack sample of one backend's events server."""
    counts = {}
    for line in open(f"{CONC}/events-sample-tops.tsv"):
        name, function, count = line.rstrip("\n").split("\t")
        if name == backend:
            counts[function] = int(count)
    return counts


def eventworkers_data():
    return matrix_data("eventworkers")


def eventworkers_table():
    cell = eventworkers_data()
    if not cell:
        return None
    rows = []
    for w in (1, 2, 4, 8):
        line = [f"{w} worker" + ("s" if w > 1 else "")]
        cores = {}
        for server in ("tokio", "native"):
            v = cell.get(("events", 1000, f"{server}-w{w}"), [])
            cores[server] = statistics.median([x["cpu"] for x in v]) if v else None
            line.append(f"{cores[server]:.2f}" if v else "-")
        line.append(f"{cores['native'] / cores['tokio']:.2f}" if all(cores.values()) else "-")
        rows.append(line)
    return table(["Server workers", "Tokio CPU cores", "Native CPU cores", "Native over tokio"], rows,
                 note="1,000 open event streams, medians of three runs. Every run delivered the same number of events (within 100), so the ratio is also the ratio of CPU time per event.")


def span_text(row):
    return f'{row["median_ns"]} <span class="note">({row["ci_lo_ns"]} to {row["ci_hi_ns"]})</span>'


def tsv_rows(name):
    with open(RUNTIME + name) as f:
        return list(csv.DictReader(f, delimiter="\t"))


LAYER_ROWS = (
    ("plain-tokio", "Plain tokio"),
    ("turul-tokio", "Turul tokio backend"),
    ("turul-native-today", "Turul native backend today (<code>async-executor</code>)"),
    ("slot-mutex", "First-party executor, first connection: a mutex and a shared count on every spawn"),
    ("shared-count", "The mutex removed: the executor behind a shared reference count"),
    ("borrowed", "The executor borrowed (the connected design)"),
    ("no-handle-count", "Borrowed, and a task's body does not clone the runtime handle"),
    ("no-install", "Also not installing the handle in the thread's context around each poll"),
    ("no-catch", "Also not catching a panic around each poll"),
    ("direct-reclaimable-local", "The executor alone, without the Turul layer"),
    ("extra-dispatch", "Borrowed, with eight more virtual calls to <code>Backend::executor</code> on each spawn"),
)


def layer_table():
    scaling = {(r["series"], int(r["producers"])): r for r in tsv_rows("producer-scaling.tsv")}
    rows = [[label] + [span_text(scaling[(series, producers)]) for producers in (1, 2, 4, 8)] for series, label in LAYER_ROWS]
    return table(["Trivial task, nanoseconds each (95% interval of the median), six workers", "One producer", "Two", "Four", "Eight"], rows,
                 note="One process of each series in turn, in one session, " + scaling[("borrowed", 4)]["runs"] + " processes of one second each. A producer is a task on a worker that spawns its share of 1,000 tasks; one producer is the same site as 'on a worker'.")


def burst_table():
    sweep = {(r["series"], int(r["producers"]), int(r["tasks_per_producer"])): r for r in tsv_rows("queue-size-sweep.tsv")}
    sizes = sorted({key[2] for key in sweep})
    series = (("plain-tokio", "Plain tokio"), ("turul-tokio", "Turul tokio"), ("borrowed", "Native on the first-party executor"), ("direct-reclaimable-local", "The executor alone"))
    rows = []
    for producers in (4, 2):
        for size in sizes:
            rows.append([f"{producers} producers, {size} tasks each"] + [span_text(sweep[(name, producers, size)]) for name, _ in series])
    return table(["Trivial task, nanoseconds each, six workers"] + [label for _, label in series], rows,
                 note="Each producer spawns the number of tasks shown in every round, so a round spawns that many times the number of producers. " + sweep[("borrowed", 4, 64)]["runs"] + " processes of 0.8 seconds each, one process of each series in turn.")


VARIANT_ROWS = (
    ("borrowed", "The borrowed design (reference)"),
    ("padded", "Registry shards and idle-worker state each on their own cache lines"),
    ("batch-steal", "A worker that steals takes up to half of the victim's queue (at most 32)"),
    ("lifo", "The task a running task woke runs next, from a cell no other worker can see"),
    ("lifo-visible", "The same from a queue of one that any worker can steal from"),
    ("direct-local", "The executor alone"),
    ("direct-lifo-visible", "The executor alone with the stealable slot"),
    ("plain-tokio", "Plain tokio"),
    ("turul-tokio", "Turul tokio backend"),
)


def variants_table():
    cells = {(r["series"], r["workers"], r["workload"]): r for r in tsv_rows("executor-variants.tsv")}
    scaling = {(r["series"], int(r["producers"])): r for r in tsv_rows("executor-variants-scaling.tsv")}
    rows = []
    for series, label in VARIANT_ROWS:
        rows.append([label] + [span_text(cells[(series, workers, workload)]) for workers, workload in (("6", "outside/trivial"), ("6", "inside/trivial"), ("6", "producers4/trivial"))]
                    + [span_text(scaling[(series, 8)])] + [span_text(cells[(series, "12", workload)]) for workload in ("inside/yields", "inside/pingpong")])
    return table(["Nanoseconds a task (95% interval of the median)", "Outside, 6 workers", "On a worker, 6", "Four producers, 6", "Eight producers, 6", "Yields, 12", "Message pairs, 12"], rows,
                 note="One process of each series in turn, in one session, " + cells[("borrowed", "6", "outside/trivial")]["runs"] + " processes of one second each.")


def eventexec_table():
    cell = matrix_data("eventworkers-executor")
    rows = []
    for w in (1, 4, 8):
        runs = {server: [x["cpu"] for x in cell[("events", 1000, f"{server}-w{w}")]] for server in ("tokio", "native", "native-executor")}
        text = lambda server: f"{statistics.median(runs[server]):.2f} <span class=\"note\">({min(runs[server]):.2f} to {max(runs[server]):.2f})</span>"
        rows.append([f"{w} worker" + ("s" if w > 1 else ""), text("tokio"), text("native"), text("native-executor"),
                     f"{statistics.median(runs['native']) / statistics.median(runs['tokio']):.2f}",
                     f"{statistics.median(runs['native-executor']) / statistics.median(runs['tokio']):.2f}"])
    return table(["Server workers", "Tokio, CPU cores (range)", "Native today", "Native on the first-party executor", "Native today over tokio", "Executor over tokio"], rows,
                 note="1,000 open event streams, medians of " + str(len(runs["tokio"])) + " runs with the range of the runs, each run delivering the same number of events (within " + str(event_spread(cell)) + "), so the ratio of medians is also the ratio of CPU time per event. The tokio and native-today servers are the unpatched build; the native-executor server is the same source with the executor patch applied.")


def event_spread(cell):
    events = [x["events"] for runs in cell.values() for x in runs]
    return int(max(events) - min(events))


RUNTIME = REPO + "/benchmarks/runtime-contract/"
SITES = (("outside", "outside"), ("inside", "on a worker"), ("producers4", "four spawners"))


def study(name):
    """One study's results: (workload, workers, unit, series) -> (median, min, max, runs)."""
    return {(r["workload"], int(r["workers"]), r["unit"], r["series"]): (int(r["median"]), int(r["min"]), int(r["max"]), int(r["runs"]))
            for r in tsv(RUNTIME + f"{name}-summary.tsv")}


def cell(results, workload, workers, series, unit="ns_per_task"):
    entry = results.get((workload, workers, unit, series))
    return entry[0] if entry else None


def lock_table():
    results = study("registry")
    series = [("direct-executor", "<code>async-executor</code>"),
              ("direct-static-locked", "static executor given the ordinary executor's structure: one lock held across the spawn and taken again at the end, two shared reference counts"),
              ("direct-static-counted", "static executor with the two shared reference counts only"),
              ("direct-tracked-one", "static executor with one registry list, entered at the first poll"),
              ("direct-static", "static executor")]
    rows = [[label] + [str(cell(results, f"{site}/immediate/trivial", 6, name)) for site, _ in SITES] for name, label in series]
    held = {site: cell(results, f"{site}/immediate/trivial", 6, "direct-static-locked", "registry_contended_pct") for site, _ in SITES}
    return table(["Six workers, ns per task"] + [label for _, label in SITES], rows,
                 note=f"Spawn and join of a trivial task, median of five processes. The single lock found the lock held on {min(held.values())}% to {max(held.values())}% of its acquisitions.")


CHOICES = [("direct-tracked-spawner", "The spawning worker's shard"), ("direct-tracked-rotating", "The next shard in turn, from a counter each thread keeps"),
           ("direct-tracked-hashed", "A hash of the task's address at its first poll"), ("direct-tracked-counter", "The next in turn, from one shared counter"),
           ("direct-tracked-poller", "The shard of the worker that first polls the task"), ("direct-tracked-one", "A single shard"),
           ("direct-tracked-hashed-s4", "Hash, 4 shards"), ("direct-tracked-hashed-s64", "Hash, 64 shards"),
           ("direct-tracked-rotating-leaked", "Rotating, registry held by reference rather than a count")]


def shard_table():
    results = study("registry")
    rows = []
    for name, label in CHOICES:
        held = cell(results, "inside/immediate/trivial", 6, name, "registry_contended_pct")
        rows.append([label, str(cell(results, "inside/immediate/trivial", 6, name)), str(cell(results, "producers4/immediate/trivial", 6, name)),
                     str(cell(results, "inside/immediate/trivial", 12, name)), str(cell(results, "producers4/immediate/trivial", 12, name)), f"{held}%"])
    return table(["Where a task's entry goes", "On a worker, 6", "Four spawners, 6", "On a worker, 12", "Four spawners, 12", "Lock found held (on a worker, 6)"], rows,
                 note="Nanoseconds per trivial task on the static executor plus a registry of 16 shards (the last three rows differ as named), 6 and 12 workers. When one worker spawns many tasks, the spawning worker's shard takes them all.")


EXECUTORS = [("direct-executor", "<code>async-executor</code>"), ("direct-static", "Static executor (no registry, cannot shut down)"),
             ("direct-tracked-poller", "Static executor plus sharded registry (cost model, no shutdown)"), ("direct-reclaimable", "Reclaimable executor, one shared queue"),
             ("direct-reclaimable-local", "Reclaimable executor, a queue for each worker")]


def executor_table():
    results = study("executor")
    rows = []
    for name, label in EXECUTORS:
        rows.append([label] + [str(cell(results, w, n, name)) for w, n in (("outside/immediate/trivial", 6), ("inside/immediate/trivial", 6), ("producers4/immediate/trivial", 6),
                                                                       ("producers4/immediate/trivial", 12), ("inside/immediate/yields", 12), ("inside/immediate/pingpong", 12),
                                                                       ("outside/immediate/nested", 6))])
    return table(["Executor", "Outside, 6", "On a worker, 6", "Four spawners, 6", "Four spawners, 12", "Yields, 12", "Message pairs, 12", "Nested, outside, 6"], rows,
                 note="Nanoseconds per task, median of five processes. Plain tokio, from the scheduler study: yields and message pairs at twelve workers {{tokio_yield_pair_12}}, nested spawns outside at six workers {{tokio_nested}} ns.")


def lifecycle_table():
    results = study("lifecycle")
    rows = []
    for name, label in (("direct-static", "Static executor, abandoned (it cannot be dropped)"), ("direct-executor", "<code>async-executor</code>, dropped"),
                        ("direct-reclaimable", "Reclaimable executor, dropped"), ("direct-reclaimable-local", "Reclaimable executor with local queues, dropped")):
        got = lambda unit: results[("lifecycle", 4, unit, name)][0]
        rows.append([label, f"{got('futures_dropped_pct')}%", str(got("resident_kib_per_cycle")), f"{got('ns_per_cycle') / 1000:.0f}"])
    return table(["Executor", "Futures dropped", "Memory growth a cycle, KiB", "Microseconds a cycle"], rows,
                 note="400 cycles, each creating an executor, spawning 1,000 tasks that wait for ever, polling 500 of them and dropping the executor. Growth is measured after 100 cycles of warm-up.")


def borrow_table():
    if not os.path.exists(RUNTIME + "borrow-summary.tsv"):
        return ""
    results = study("borrow")
    rows = []
    for load in ("0.4", "0.7"):
        for policy, label in (("shared", "One shared executor"), ("classes", "Fixed split: heavy on two workers"), ("borrow", "Split, one worker kept for control, idle workers lent")):
            got = lambda unit: results[(f"skew:{policy}/{load}", 4, unit, "direct-executor")][0] / 1000
            rows.append([load, label] + [f"{got(unit):.1f}" for unit in ("short_p99_us", "control_p99_us", "heavy_p50_us")])
    return table(["Load", "Placement", "Short p99, ms", "Control p99, ms", "Heavy p50, ms"], rows, numeric_from=2,
                 note="Four workers, open-loop arrivals, medians of three runs. The dispatcher knows each request's class in advance.")


def numbers():
    t = summary()
    g = lambda wl, w, s, u="ns_per_task": value(t, wl, w, s, u)
    n = {}
    o = "outside/immediate/trivial"
    n["native_6"], n["exec_6"], n["static_6"], n["tokio_6"], n["tracked_6"] = (g(o, 6, s) for s in ("turul-native", "direct-executor", "direct-static", "plain-tokio", "direct-tracked"))
    n["exec_1"], n["exec_12"] = g(o, 1, "direct-executor"), g(o, 12, "direct-executor")
    n["native_nested"] = g("outside/immediate/nested", 6, "turul-native")
    n["static_nested"] = g("outside/immediate/nested", 6, "direct-static")
    n["tracked_nested"] = g("outside/immediate/nested", 6, "direct-tracked")
    n["tokio_nested"] = g("outside/immediate/nested", 6, "plain-tokio")
    n["nested_inline_native"] = g("outside/immediate/nested_inline", 6, "turul-native")
    n["exec_nested_inside"] = g("inside/immediate/nested", 6, "direct-executor")
    for shape, key in (("yields", "yields"), ("pingpong", "pingpong")):
        for series, short in (("turul-native", "native"), ("plain-tokio", "tokio"), ("direct-static", "static")):
            n[f"{key}_{short}_12"] = g(f"inside/immediate/{shape}", 12, series)
    n["layer_ns"] = n["native_6"] - n["exec_6"]
    n["layer_pct"] = round(100 * n["layer_ns"] / n["native_6"])
    i, p4 = "inside/immediate/trivial", "producers4/immediate/trivial"
    n["inside_native_6"], n["p4_native_6"] = g(i, 6, "turul-native"), g(p4, 6, "turul-native")
    n["tokio_in_6"], n["tokio_p4_6"] = g(i, 6, "plain-tokio"), g(p4, 6, "plain-tokio")
    n["turul_tokio_6"], n["turul_tokio_in_6"], n["turul_tokio_p4_6"] = g(o, 6, "turul-tokio"), g(i, 6, "turul-tokio"), g(p4, 6, "turul-tokio")
    n["layer_in"] = n["inside_native_6"] - g(i, 6, "direct-executor")
    n["layer_p4"] = n["p4_native_6"] - g(p4, 6, "direct-executor")
    n["layer_in_pct"] = round(100 * n["layer_in"] / n["inside_native_6"])
    n["layer_p4_pct"] = round(100 * n["layer_p4"] / n["p4_native_6"])
    n["layer_tokio_out"] = n["turul_tokio_6"] - n["tokio_6"]
    n["layer_tokio_in"] = n["turul_tokio_in_6"] - n["tokio_in_6"]
    n["layer_tokio_p4"] = n["turul_tokio_p4_6"] - n["tokio_p4_6"]
    n["static_1"], n["static_12"] = g(o, 1, "direct-static"), g(o, 12, "direct-static")
    n["exec_nested"] = g("outside/immediate/nested", 6, "direct-executor")
    n["tracked_1"], n["tracked_12"] = g(o, 1, "direct-tracked"), g(o, 12, "direct-tracked")
    for w in (1, 6, 12):
        n[f"tracked_in_{w}"], n[f"tracked_p4_{w}"] = g(i, w, "direct-tracked"), g(p4, w, "direct-tracked")
    n["imm_spawn_native"] = g(o, 6, "turul-native", "spawn_ns_per_task")
    n["imm_spawn_exec"] = g(o, 6, "direct-executor", "spawn_ns_per_task")
    n["imm_spawn_static"] = g(o, 6, "direct-static", "spawn_ns_per_task")
    n["imm_join_native"] = g(o, 6, "turul-native", "join_ns_per_task")
    n["rr_gated_spawn"] = g("outside/gated/trivial", 6, "direct-roundrobin", "spawn_ns_per_task")
    n["yields_gain"] = round(100 * (1 - n["yields_static_12"] / n["yields_native_12"]))
    n["pingpong_gain"] = round(100 * (1 - n["pingpong_static_12"] / n["pingpong_native_12"]))
    n["yields_ratio"] = f"{n['yields_native_12'] / n['yields_tokio_12']:.1f}"
    n["pingpong_ratio"] = f"{n['pingpong_native_12'] / n['pingpong_tokio_12']:.1f}"
    n["tokio_pingpong_1"] = g("inside/immediate/pingpong", 1, "plain-tokio")
    n["tokio_pingpong_12"] = n["pingpong_tokio_12"]
    n["detached_native"] = g("outside/detached/trivial", 6, "turul-native")
    n["detached_tracked"] = g("outside/detached/trivial", 6, "direct-tracked")
    n["phase_spawn_native"] = g("outside/gated/trivial", 6, "turul-native", "spawn_ns_per_task")
    n["phase_spawn_tokio"] = g("outside/gated/trivial", 6, "plain-tokio", "spawn_ns_per_task")
    n["phase_done_native"] = g("outside/gated/trivial", 6, "turul-native", "open_to_done_ns_per_task")
    n["phase_done_tokio"] = g("outside/gated/trivial", 6, "plain-tokio", "open_to_done_ns_per_task")
    n["phase_done_static"] = g("outside/gated/trivial", 6, "direct-static", "open_to_done_ns_per_task")
    n["owned_outside_6"] = g(o, 6, "direct-owned")
    n["owned_ratio"] = f"{n['owned_outside_6'] / n['exec_6']:.1f}"
    n["owned_inside_6"] = g("inside/immediate/trivial", 6, "direct-owned")
    n["owned_yield"] = g("inside/immediate/yields", 6, "direct-owned")
    n["owned_nested"] = g("inside/immediate/nested", 6, "direct-owned")
    n["owned_cpu"] = g("inside/immediate/cpu", 6, "direct-owned")
    n["exec_cpu"] = g("inside/immediate/cpu", 6, "direct-executor")
    def sk(series, policy, load, unit):
        entry = t.get((f"skew:{policy}/{load}", 4, unit, series))
        return entry
    def ms(entry):
        return f"{entry[0] / 1000:.1f}" if entry else "-"
    n["local_04"] = ms(sk("direct-executor", "local", "0.4", "short_p99_us"))
    n["shared_04"] = ms(sk("direct-executor", "shared", "0.4", "short_p99_us"))
    n["classes_04"] = ms(sk("direct-executor", "classes", "0.4", "short_p99_us"))
    n["classes_control_04"] = ms(sk("direct-executor", "classes", "0.4", "control_p99_us"))
    n["shared_control_04"] = ms(sk("direct-executor", "shared", "0.4", "control_p99_us"))
    n["classes_heavy_07"] = f"{sk('direct-executor', 'classes', '0.7', 'heavy_p50_us')[0] / 1000:,.0f}"
    n["p2c_04"] = ms(sk("direct-executor", "p2c", "0.4", "short_p99_us"))
    n["hybrid_04"] = ms(sk("direct-executor", "hybrid", "0.4", "short_p99_us"))
    n["jiq_04"] = ms(sk("direct-executor", "jiq", "0.4", "short_p99_us"))
    n["spill_04"] = ms(sk("direct-executor", "spill", "0.4", "short_p99_us"))
    n["classes_heavy_04"] = ms(sk("direct-executor", "classes", "0.4", "heavy_p50_us"))
    n["shared_heavy_04"] = ms(sk("direct-executor", "shared", "0.4", "heavy_p50_us"))
    # The offered mix is defined once, by the harness: its fractions and service times.
    mix = skew_mix()
    heavy, control = mix["HEAVY_FRACTION"], mix["CONTROL_FRACTION"]
    mean_service_us = (1 - heavy - control) * mix["SHORT_MICROS"] + heavy * mix["HEAVY_MICROS"] + control * mix["CONTROL_MICROS"]
    n["heavy_need_07"] = f"{0.7 * 4 / (mean_service_us * 1e-6) * heavy * mix['HEAVY_MICROS'] * 1e-6:.2f}"
    n["skew_heavy_pct"], n["skew_heavy_ms"] = f"{heavy * 100:g}", f"{mix['HEAVY_MICROS'] / 1000:g}"
    few = t.get(("skew:hybrid/0.4", 4, "short_p99_us", "direct-executor"))
    n["skew_runs_few"] = few[3] if few else "-"
    entry = sk("direct-executor", "shared", "0.4", "short_p99_us")
    n["skew_runs"] = entry[3] if entry else "-"
    # bursts
    def pooled(files, level=4500):
        out = {"tokio": [], "native": []}
        for f in files:
            for r in tsv(f"{LC}/{f}"):
                if r["failed"].isdigit() and int(r["clients"]) == level:
                    out[r["server"]].append(int(r["failed"]))
        return out
    b = pooled(["busy-levels.tsv", "busy-4500.tsv"])
    n["busy_native_med"], n["busy_tokio_med"] = statistics.median(b["native"]), statistics.median(b["tokio"])
    c = pooled(["sharedbusy-levels.tsv", "sharedbusy-4500.tsv"])
    n["shared_native_med"], n["shared_tokio_med"] = statistics.median(c["native"]), statistics.median(c["tokio"])
    import random

    def permutation_p(low, high, rounds=20000):
        observed = statistics.mean(high) - statistics.mean(low)
        pool = list(low) + list(high)
        random.seed(1)
        hits = 0
        for _ in range(rounds):
            random.shuffle(pool)
            if statistics.mean(pool[len(low):]) - statistics.mean(pool[:len(low)]) >= observed:
                hits += 1
        return hits / rounds

    def span(values):
        return f"range {min(values):,} to {max(values):,}"
    n["busy_native_runs"], n["busy_tokio_runs"] = span(b["native"]), span(b["tokio"])
    n["busy_native_failing"] = f"{sum(1 for x in b['native'] if x)} of {len(b['native'])}"
    n["busy_tokio_failing"] = f"{sum(1 for x in b['tokio'] if x)} of {len(b['tokio'])}"
    n["shared_native_failing"] = f"{sum(1 for x in c['native'] if x)} of {len(c['native'])}"
    n["shared_tokio_failing"] = f"{sum(1 for x in c['tokio'] if x)} of {len(c['tokio'])}"
    n["busy_tokio_min"] = min(b["tokio"])
    n["busy_native_min"], n["busy_native_max"], n["busy_tokio_max"] = min(b["native"]), max(b["native"]), max(b["tokio"])
    n["shared_native_runs"], n["shared_tokio_runs"] = span(c["native"]), span(c["tokio"])
    m = matrix_data()
    if m:
        def unit_cpu(workload, active, server):
            v = m[(workload, active, server)]
            rate = statistics.median([x["events" if workload == "events" else "rps"] for x in v])
            return statistics.median([x["cpu"] for x in v]), rate
        for workload in ("timer", "events"):
            used = [statistics.median([x["cpu"] for x in m[(workload, active, server)]]) for active in (500, 1000) for server in ("tokio", "native")]
            n[f"cores_{workload}_range"] = f"{min(used):.1f} to {max(used):.1f}"
        for workload in ("immediate", "timer", "events"):
            for active in (500, 1000):
                (ct, rt), (cn, rn) = unit_cpu(workload, active, "tokio"), unit_cpu(workload, active, "native")
                n[f"cpu_ratio_{workload}_{active}"] = f"{(cn / rn) / (ct / rt):.2f}"
                n[f"cpu_cores_{workload}_{active}_tokio"], n[f"cpu_cores_{workload}_{active}_native"] = f"{ct:.2f}", f"{cn:.2f}"
        for workload, key in (("immediate", "imm"), ("timer", "timer")):
            ratios = [float(n[f"cpu_ratio_{workload}_{active}"]) for active in (500, 1000)]
            n[f"{key}_ratio_lo"], n[f"{key}_ratio_hi"] = f"{min(ratios):.2f}", f"{max(ratios):.2f}"
        n["events_extra_pct"] = round(100 * (float(n["cpu_ratio_events_500"]) + float(n["cpu_ratio_events_1000"]) - 2) / 2)
        n["rps_ratio_immediate_500"] = f"{statistics.median([x['rps'] for x in m[('immediate', 500, 'native')]]) / statistics.median([x['rps'] for x in m[('immediate', 500, 'tokio')]]):.2f}"
    pm = matrix_data("prune")
    if pm:
        for server in ("tokio", "native"):
            for active in (500, 1000):
                for tag, key in (("", ""), ("-noprune", "_np")):
                    n[f"prune_{server}{key}_{active}"] = f"{statistics.median([x['rps'] for x in pm[('immediate', active, server + tag)]]):,.0f}"
    tokens = collections.defaultdict(list)
    for line in open(f"{CONC}/token.tsv"):
        parts = line.rstrip("\n").split("\t")
        if len(parts) >= 5 and parts[1] == "token":
            tokens[(parts[0], int(parts[2]))].append(int(parts[4]))
    n["token_0"], n["token_1000"] = (f"{statistics.median(tokens[('native', live)] + tokens[('tokio', live)]):,.0f}" for live in (0, 1000))
    for server in ("tokio", "native"):
        tops = sample_tops(server)
        n[f"sample_signal_{server}"] = tops.get("__psynch_cvsignal", 0)
        n[f"sample_busy_{server}"] = sum(count for function, count in tops.items() if function not in ("__psynch_cvwait", "kevent", "read"))
    ew = eventworkers_data()
    if ew:
        cores = lambda server, w: statistics.median([x["cpu"] for x in ew[("events", 1000, f"{server}-w{w}")]])
        n["ew_1"], n["ew_4"] = f"{cores('native', 1) / cores('tokio', 1):.2f}", f"{cores('native', 4) / cores('tokio', 4):.2f}"
        n["ew_fixed"] = f"{cores('native', 1) - cores('tokio', 1):.2f}"
        n["ew_extra"] = f"{(cores('native', 4) - cores('native', 1)):.2f}"
        n["ew_tokio_extra"] = f"{(cores('tokio', 4) - cores('tokio', 1)):.2f}"
        every = [x["events"] for runs in ew.values() for x in runs]
        n["ew_events"] = f"{min(every):,.0f} to {max(every):,.0f}"
        n["ew_w8"] = f"{cores('native', 8) / cores('tokio', 8):.2f}"
        ratios = [cores("native", w) / cores("tokio", w) for w in (1, 2, 4, 8)]
        n["ew_lo"], n["ew_hi"] = f"{min(ratios):.1f}", f"{max(ratios):.1f}"
        late = [x["late99"] / 1000 for x in m[("events", 500, "native")]]
        n["events_late_native_500"] = f"{min(late):.1f} to {max(late):.1f}"
        n["ew_2"] = f"{cores('native', 2) / cores('tokio', 2):.2f}"
        n["ew_tokio_cores_4"] = f"{cores('tokio', 4):.2f}"
        n["ew_matrix_4"] = n.get("cpu_ratio_events_1000", "-")
    reg, ex, life = study("registry"), study("executor"), study("lifecycle")
    at = lambda results, site, workers, series, shape="immediate/trivial", unit="ns_per_task": cell(results, f"{site}/{shape}", workers, series, unit)
    for site, key in (("outside", "out"), ("inside", "in"), ("producers4", "p4")):
        n[f"lock_{key}"] = at(reg, site, 6, "direct-static-locked")
        n[f"counted_{key}"] = at(reg, site, 6, "direct-static-counted")
        n[f"one_{key}"] = at(reg, site, 6, "direct-tracked-one")
        n[f"spawner_{key}"] = at(reg, site, 6, "direct-tracked-spawner")
        n[f"poller_{key}"] = at(reg, site, 6, "direct-tracked-poller")
        n[f"rotating_{key}"] = at(reg, site, 6, "direct-tracked-rotating")
        n[f"hashed_{key}"] = at(reg, site, 6, "direct-tracked-hashed")
        n[f"regstatic_{key}"] = at(reg, site, 6, "direct-static")
        n[f"regexec_{key}"] = at(reg, site, 6, "direct-executor")
        for series, name in (("direct-executor", "xexec"), ("direct-static", "xstatic"), ("direct-reclaimable", "rec"), ("direct-reclaimable-local", "recl")):
            n[f"{name}_{key}"] = at(ex, site, 6, series)
            n[f"{name}_{key}_12"] = at(ex, site, 12, series)
    n["lock_pct"] = f"{100 * n['lock_out'] / n['regexec_out']:.0f}"
    n["lock_pct_lo"] = f"{min(100 * n[f'lock_{k}'] / n[f'regexec_{k}'] for k in ('out', 'in', 'p4')):.0f}"
    n["lock_pct_hi"] = f"{max(100 * n[f'lock_{k}'] / n[f'regexec_{k}'] for k in ('out', 'in', 'p4')):.0f}"
    n["counted_ns_lo"] = min(n[f"counted_{k}"] - n[f"regstatic_{k}"] for k in ("out", "in", "p4"))
    n["counted_ns_hi"] = max(n[f"counted_{k}"] - n[f"regstatic_{k}"] for k in ("out", "in", "p4"))
    n["counted_pct"] = f"{100 * (n['counted_out'] - n['regstatic_out']) / (n['regexec_out'] - n['regstatic_out']):.0f}"
    for series, name in (("direct-static", "xstatic"), ("direct-executor", "xexec"), ("direct-reclaimable", "rec"), ("direct-reclaimable-local", "recl"), ("direct-tracked-poller", "xpoller")):
        for shape, key in (("yields", "y"), ("pingpong", "pp")):
            n[f"{name}_{key}_12"] = at(ex, "inside", 12, series, f"immediate/{shape}")
    cells = {}
    for (workload, workers, unit, series), (median, low, high, *_rest) in ex.items():
        if unit == "ns_per_task":
            cells.setdefault((workload, workers), {})[series] = (median, low, high)
    both = [c for c in cells.values() if "direct-reclaimable" in c and "direct-reclaimable-local" in c]
    shared_faster = [c for c in both if c["direct-reclaimable"][2] < c["direct-reclaimable-local"][1]]
    local_faster = [c for c in both if c["direct-reclaimable-local"][2] < c["direct-reclaimable"][1]]
    n["modes_cells"], n["shared_wins"], n["local_wins"] = len(both), len(shared_faster), len(local_faster)
    n["shared_best_pct"] = max((round(100 * (c["direct-reclaimable-local"][0] / c["direct-reclaimable"][0] - 1)) for c in shared_faster), default=0)
    n["local_best_x"] = f"{max(c['direct-reclaimable'][0] / c['direct-reclaimable-local'][0] for c in local_faster):.1f}" if local_faster else "0"
    with open(RUNTIME + "producer-scaling.tsv") as f:
        scaling = {(r["series"], int(r["producers"])): r for r in csv.DictReader(f, delimiter="\t")}
    steps = (("slot-mutex", "mutex"), ("shared-count", "count"), ("borrowed", "neither"), ("no-handle-count", "nohandle"), ("no-install", "noinstall"),
             ("no-catch", "nocatch"), ("extra-dispatch", "dispatch"), ("direct-reclaimable-local", "alone"), ("direct-executor", "ae"),
             ("plain-tokio", "pt"), ("turul-tokio", "tt"), ("turul-native-today", "today"))
    for producers in (1, 2, 4, 8):
        for label, key in steps:
            row = scaling[(label, producers)]
            n[f"abl_{key}_{producers}"] = row["median_ns"]
            n[f"abl_{key}_{producers}_lo"], n[f"abl_{key}_{producers}_hi"] = row["ci_lo_ns"], row["ci_hi_ns"]
    for producers in (1, 4, 8):
        n[f"abl_over_mutex_{producers}"] = int(n[f"abl_mutex_{producers}"]) - int(n[f"abl_alone_{producers}"])
        n[f"abl_over_neither_{producers}"] = int(n[f"abl_neither_{producers}"]) - int(n[f"abl_alone_{producers}"])
    n["abl_mutex_pct_4"] = f"{100 * (int(n['abl_mutex_4']) - int(n['abl_count_4'])) / (int(n['abl_mutex_4']) - int(n['abl_alone_4'])):.0f}"
    span = lambda series, producers: (int(scaling[(series, producers)]["median_ns"]), int(scaling[(series, producers)]["ci_lo_ns"]), int(scaling[(series, producers)]["ci_hi_ns"]))
    overlaps = lambda a, b: a[1] <= b[2] and b[1] <= a[2]
    for producers in (1, 4, 8):
        for key, upper, lower in (("mutex", "slot-mutex", "shared-count"), ("count", "shared-count", "borrowed"), ("handle", "borrowed", "no-handle-count"), ("install", "no-handle-count", "no-install"),
                                  ("catch", "no-install", "no-catch"), ("rest", "no-catch", "direct-reclaimable-local"), ("dispatch", "extra-dispatch", "borrowed"), ("context", "borrowed", "no-install")):
            upper_span, lower_span = span(upper, producers), span(lower, producers)
            n[f"lay_{key}_{producers}"] = upper_span[0] - lower_span[0]
            n[f"lay_{key}_{producers}_t"] = f"{upper_span[0] - lower_span[0]} ns" + (", which the intervals do not separate from zero" if overlaps(upper_span, lower_span) else "")
        n[f"lay_context_pct_{producers}"] = f"{100 * n[f'lay_context_{producers}'] / span('borrowed', producers)[0]:.0f}"
    n["lay_context_max_4"] = span("borrowed", 4)[2] - span("no-install", 4)[1]
    n["lay_dispatch_max_4"] = span("extra-dispatch", 4)[2] - span("borrowed", 4)[1]
    n["lay_dispatch_each_4"] = f"{n['lay_dispatch_max_4'] / 8:.1f}"
    n["lay_runs"], n["lay_seconds"] = scaling[("borrowed", 4)]["runs"], scaling[("borrowed", 4)]["seconds"]
    assert overlaps(span("extra-dispatch", 4), span("borrowed", 4)), "eight extra virtual calls are now a measured cost; the text says they are not"
    assert not overlaps(span("slot-mutex", 4), span("shared-count", 4)) and not overlaps(span("no-handle-count", 4), span("borrowed", 4)), "the mutex and the handle clone are measured costs in the text"
    with open(RUNTIME + "queue-size-sweep.tsv") as f:
        sweep = {(r["series"], int(r["producers"]), int(r["tasks_per_producer"])): r for r in csv.DictReader(f, delimiter="\t")}
    sweep_span = lambda series, producers, size: tuple(int(sweep[(series, producers, size)][k]) for k in ("median_ns", "ci_lo_ns", "ci_hi_ns"))
    sizes = sorted({key[2] for key in sweep})
    n["qs_sizes"] = ", ".join(f"{size:,}" for size in sizes)
    n["qs_runs"], n["qs_seconds"] = sweep[("borrowed", 4, 64)]["runs"], sweep[("borrowed", 4, 64)]["seconds"]
    step = lambda series, producers: 100 * abs(sweep_span(series, producers, 257)[0] / sweep_span(series, producers, 256)[0] - 1)
    for series, key in (("plain-tokio", "pt"), ("turul-tokio", "tt"), ("borrowed", "nat"), ("direct-reclaimable-local", "alone")):
        n[f"qs_step_{key}"] = f"{step(series, 4):.1f}"
        n[f"qs_fall_{key}"] = f"{sweep_span(series, 4, 64)[0]} to {sweep_span(series, 4, 1024)[0]}"
    n["qs_step_max"] = f"{max(step(series, 4) for series in ('plain-tokio', 'turul-tokio', 'borrowed', 'direct-reclaimable-local')):.1f}"
    n["qs_ahead_4"] = sum(sweep_span("borrowed", 4, size)[2] < sweep_span("plain-tokio", 4, size)[1] for size in sizes)
    n["qs_sizes_count"] = len(sizes)
    for size in (64, 128, 256, 257):
        n[f"qs_two_{size}_nat"], n[f"qs_two_{size}_pt"] = sweep_span("borrowed", 2, size)[0], sweep_span("plain-tokio", 2, size)[0]
    n["qs_two_step_pt"] = f"{step('plain-tokio', 2):.1f}"
    n["qs_two_step_nat"] = f"{step('borrowed', 2):.1f}"
    assert max(step(series, 4) for series in ("plain-tokio", "turul-tokio", "borrowed", "direct-reclaimable-local")) < 3, "a series moves more than 3% between 256 and 257 tasks with four producers; the text says there is no step"
    assert sweep_span("plain-tokio", 2, 257)[1] > sweep_span("plain-tokio", 2, 256)[2], "plain tokio no longer steps up between 256 and 257 tasks with two producers"
    assert n["qs_ahead_4"] == len(sizes), "native is not ahead of plain tokio at every burst size with four producers"
    assert sweep_span("plain-tokio", 2, 64)[0] < sweep_span("borrowed", 2, 64)[0] and sweep_span("plain-tokio", 2, 64)[2] >= sweep_span("borrowed", 2, 64)[1], "two producers of 64 tasks are no longer a case where plain tokio's median is lower and the intervals touch"
    assert all(sweep_span("borrowed", 2, size)[2] < sweep_span("plain-tokio", 2, size)[1] for size in sizes if size >= 128), "native is no longer ahead of plain tokio with two producers from 128 tasks each"
    with open(RUNTIME + "executor-variants.tsv") as f:
        variants = {(r["series"], r["workers"], r["workload"]): r for r in csv.DictReader(f, delimiter="\t")}
    with open(RUNTIME + "executor-variants-scaling.tsv") as f:
        variant_scaling = {(r["series"], int(r["producers"])): r for r in csv.DictReader(f, delimiter="\t")}
    vspan = lambda series, workers, workload: tuple(int(variants[(series, workers, workload)][k]) for k in ("median_ns", "ci_lo_ns", "ci_hi_ns"))
    for series, key in (("borrowed", "ref"), ("padded", "pad"), ("batch-steal", "bs"), ("lifo", "lifo"), ("lifo-visible", "vis"), ("direct-local", "alone"), ("direct-lifo-visible", "alonevis"), ("plain-tokio", "pt"), ("turul-tokio", "tt")):
        for workers, workload, short in (("6", "outside/trivial", "out"), ("6", "inside/trivial", "in"), ("6", "producers4/trivial", "p4"), ("12", "inside/yields", "y"), ("12", "inside/pingpong", "pp")):
            n[f"vr_{key}_{short}"] = vspan(series, workers, workload)[0]
        n[f"vr_{key}_p8"] = variant_scaling[(series, 8)]["median_ns"]
    pct = lambda new, old: f"{abs(100 * (new / old - 1)):.0f}"
    for key in ("lifo", "vis", "pad", "bs"):
        for short in ("y", "pp", "p4", "in"):
            n[f"vr_{key}_{short}_pct"] = pct(n[f"vr_{key}_{short}"], n[f"vr_ref_{short}"])
    n["vr_vis_p8_pct"] = pct(int(n["vr_vis_p8"]), int(n["vr_ref_p8"]))
    n["vr_runs"], n["vr_seconds"] = variants[("borrowed", "6", "outside/trivial")]["runs"], variants[("borrowed", "6", "outside/trivial")]["seconds"]
    vs_span = lambda series, producers: tuple(int(variant_scaling[(series, producers)][k]) for k in ("median_ns", "ci_lo_ns", "ci_hi_ns"))
    n["vr_alonevis_p4_pct"] = pct(n["vr_alonevis_p4"], n["vr_alone_p4"])
    n["vr_alonevis_p8_pct"] = pct(int(n["vr_alonevis_p8"]), int(n["vr_alone_p8"]))
    n["vs_pad_p4"], n["vs_ref_p4"] = vs_span("padded", 4)[0], vs_span("borrowed", 4)[0]
    assert overlaps(vs_span("padded", 4), vs_span("borrowed", 4)), "padding now separates from the reference in the scaling run with four producers"
    assert not overlaps(vs_span("direct-lifo-visible", 4), vs_span("direct-local", 4)) and not overlaps(vs_span("direct-lifo-visible", 8), vs_span("direct-local", 8)), "the stealable slot's cost on the executor alone is no longer separated"
    assert overlaps(vs_span("lifo-visible", 4), vs_span("borrowed", 4)) and overlaps(vs_span("lifo-visible", 8), vs_span("borrowed", 8)), "the stealable slot's cost on the connected design is now separated; the text says it is not"
    assert vspan("lifo", "12", "inside/yields")[2] < vspan("plain-tokio", "12", "inside/yields")[1], "the cell slot is no longer below plain tokio on yields"
    assert vspan("lifo", "12", "inside/yields")[2] < vspan("borrowed", "12", "inside/yields")[1] and vspan("lifo", "12", "inside/pingpong")[2] < vspan("borrowed", "12", "inside/pingpong")[1], "the cell slot no longer wins on yields and pairs"
    assert vspan("lifo-visible", "12", "inside/yields")[2] < vspan("borrowed", "12", "inside/yields")[1] and vspan("lifo-visible", "12", "inside/pingpong")[2] < vspan("borrowed", "12", "inside/pingpong")[1], "the stealable slot no longer wins on yields and pairs"
    assert vspan("padded", "12", "inside/yields")[1] > vspan("borrowed", "12", "inside/yields")[2] and vspan("batch-steal", "12", "inside/yields")[1] > vspan("borrowed", "12", "inside/yields")[2], "padding or batched stealing no longer loses on yields"
    ev = matrix_data("eventworkers-executor")
    cores = lambda server, w: [x["cpu"] for x in ev[("events", 1000, f"{server}-w{w}")]]
    cpu = lambda server, w: statistics.median(cores(server, w))
    for w in (1, 4, 8):
        n[f"evx_today_{w}"] = f"{cpu('native', w) / cpu('tokio', w):.2f}"
        n[f"evx_exec_{w}"] = f"{cpu('native-executor', w) / cpu('tokio', w):.2f}"
    n["evx_spread"] = event_spread(ev)
    n["evx_runs"] = len(cores("tokio", 4))
    separated = lambda lower, upper, w: max(cores(lower, w)) < min(cores(upper, w))
    assert all(separated("tokio", "native-executor", w) for w in (4, 8)) and not separated("tokio", "native-executor", 1), "native on the executor is no longer separated from tokio at four and eight workers only"
    assert not any(separated("native-executor", "native", w) or separated("native", "native-executor", w) for w in (1, 4, 8)), "native on the executor is now separated from native today in the event study; the text says the ranges overlap"
    with open(RUNTIME + "integration-check.tsv") as f:
        check = {(r["series"], r["workers"], r["workload"]): r for r in csv.DictReader(f, delimiter="\t")}
    check_cells = (("out", "6", "outside/trivial"), ("in", "6", "inside/trivial"), ("p4", "6", "producers4/trivial"), ("y", "12", "inside/yields"), ("pp", "12", "inside/pingpong"))
    for series, short in (("turul-native", "int"), ("turul-native-today", "today"), ("turul-tokio", "tt"), ("plain-tokio", "pt"), ("direct-reclaimable-local", "rl"), ("direct-executor", "ae")):
        for key, workers, workload in check_cells:
            row = check[(series, workers, workload)]
            n[f"{short}_{key}"] = row["median_ns"]
            n[f"{short}_{key}_lo"], n[f"{short}_{key}_hi"] = row["ci_lo_ns"], row["ci_hi_ns"]
            n[f"{short}_{key}_min"], n[f"{short}_{key}_max"] = row["min_ns"], row["max_ns"]
    n["int_runs"] = check[("turul-native", "6", "outside/trivial")]["runs"]
    for key in ("out", "in", "p4"):
        n[f"int_layer_{key}"] = int(n[f"int_{key}"]) - int(n[f"rl_{key}"])
    # The text says the first-party executor is ahead of both tokio rows on trivial tasks, level with the Turul tokio backend on
    # yields and behind plain tokio there, and behind both on message pairs. A rerun that breaks one of these stops the build.
    below = lambda x, y: int(n[f"{x}_hi"]) < int(n[f"{y}_lo"])
    for key in ("out", "in", "p4"):
        assert below(f"int_{key}", f"pt_{key}") and below(f"int_{key}", f"tt_{key}"), f"native is not ahead on {key}"
    assert not below("int_y", "tt_y") and not below("tt_y", "int_y") and below("pt_y", "int_y"), "yields are not as the text says"
    assert below("pt_pp", "int_pp") and below("tt_pp", "int_pp"), "message pairs are not as the text says"
    n["rec_vs_exec_out"] = f"{n['xexec_out'] / n['rec_out']:.1f}"
    n["lifecycle_leak_kib"] = life[("lifecycle", 4, "resident_kib_per_cycle", "direct-static")][0]
    n["lifecycle_static_dropped"] = life[("lifecycle", 4, "futures_dropped_pct", "direct-static")][0]
    n["lifecycle_cycle_us_rec"] = f"{life[('lifecycle', 4, 'ns_per_cycle', 'direct-reclaimable')][0] / 1000:.0f}"
    n["lifecycle_cycle_us_exec"] = f"{life[('lifecycle', 4, 'ns_per_cycle', 'direct-executor')][0] / 1000:.0f}"
    if os.path.exists(RUNTIME + "borrow-summary.tsv"):
        lent = study("borrow")
        got = lambda policy, load, unit: lent[(f"skew:{policy}/{load}", 4, unit, "direct-executor")]
        ms = lambda value: f"{value / 1000:.1f}"
        n["borrow_short"], n["borrow_control"], n["borrow_heavy"] = (ms(got("borrow", "0.7", unit)[0]) for unit in ("short_p99_us", "control_p99_us", "heavy_p50_us"))
        n["classes_heavy"] = ms(got("classes", "0.7", "heavy_p50_us")[0])
        n["borrow_note"] = (f"At 0.7 of capacity the fixed split leaves the heavy class overloaded (heavy p50 {ms(got('classes', '0.7', 'heavy_p50_us')[0])} ms, runs from {ms(got('classes', '0.7', 'heavy_p50_us')[1])} to {ms(got('classes', '0.7', 'heavy_p50_us')[2])}). "
                            f"Lending idle workers brings it to {ms(got('borrow', '0.7', 'heavy_p50_us')[0])} ms while short p99 stays {ms(got('borrow', '0.7', 'short_p99_us')[0])} ms and control p99 {ms(got('borrow', '0.7', 'control_p99_us')[0])} ms, "
                            f"against {ms(got('shared', '0.7', 'short_p99_us')[0])} and {ms(got('shared', '0.7', 'control_p99_us')[0])} ms for one shared executor. "
                            f"At 0.4 the shared executor's short p99 ranged from {ms(got('shared', '0.4', 'short_p99_us')[1])} to {ms(got('shared', '0.4', 'short_p99_us')[2])} ms across its {got('shared', '0.4', 'short_p99_us')[3]} runs, so its median is not stable. "
                            "The dispatcher knows each request's class in advance, the kept worker is one of four, and the policy was not tuned; this tests placement and is not a model of a thread-per-core runtime.")
    else:
        n["borrow_note"] = ""
    n["tokio_yield_pair_12"] = f"{n['yields_tokio_12']} and {n['pingpong_tokio_12']} ns"
    n.update(burst_sentences())
    n["busy_p"] = f"{permutation_p(b['tokio'], b['native']):.3f}"
    n["shared_p"] = f"{permutation_p(c['tokio'], c['native']):.2f}"
    return {k: (f"{v:,}" if isinstance(v, int) and v >= 1000 else (f"{v:g}" if isinstance(v, float) else v)) for k, v in n.items()}


def fill(template, values):
    for name, html in values.items():
        marker = f'<div id="{name}"></div>'
        if marker not in template:
            sys.exit(f"missing placeholder {name}")
        template = template.replace(marker, html)
    return template


if __name__ == "__main__":
    template = open(HERE + "/template_head.html").read() + open(HERE + "/template_body.html").read()
    values = {}
    for name, function in (("pairs-table", pairs_table), ("drain-table", drain_table), ("coloc-table", colocation), ("busy-table", busy), ("shared-table", sharedbusy), ("scaling-charts", scaling_charts), ("scaling-table", scaling_table), ("phases-table", phases_table), ("shapes-table", shapes_table), ("wake-table", wake_table), ("skew-table", skew_table), ("timers-block", timers_block), ("http-block", http_block), ("eventworkers-table", eventworkers_block), ("layer-table", layer_table), ("burst-table", burst_table), ("variants-table", variants_table), ("eventexec-table", eventexec_table), ("lock-table", lock_table), ("shard-table", shard_table), ("executor-table", executor_table), ("lifecycle-table", lifecycle_table), ("borrow-table", borrow_table)):
        values[name] = function()
    page = fill(template, values)
    numbers_ = numbers()
    cell = timers_data()
    def timer_cell(backend, tasks, expiry):
        v = cell[(backend, tasks, expiry)]
        return statistics.median([x[1] for x in v]), statistics.median([x[3] for x in v]) / 1000
    nat, tok = timer_cell("native", 8000, "random"), timer_cell("tokio", 8000, "random")
    numbers_.update({
        "timers_pill": "good", "timers_status": "Tested alone, not a bottleneck",
        "timers_evidence": f"Timer-only runs on four workers, 8,000 tasks with spread expiries: native {nat[0]:,.0f} sleeps a second with p99 lateness {nat[1]:.2f} ms; tokio {tok[0]:,.0f} with {tok[1]:.1f} ms. Neither backend saturated, and native was level or ahead at every size from 100 to 8,000 tasks.",
        "timers_rate": f"{nat[0] / 1e6:.2f} million",
        "timers_ideal_native": f"{statistics.median([x[1] for x in cell[('native', 100, 'random')]]):,.0f}",
        "timers_ideal_tokio": f"{statistics.median([x[1] for x in cell[('tokio', 100, 'random')]]):,.0f}",
        "timers_disposition": "Closed as a cause of the spawn gap. Timers with socket I/O not isolated.",
    })
    for key, val in numbers_.items():
        page = page.replace("{{" + key + "}}", str(val))
    leftover = re.findall(r"\{\{[a-z_0-9]+\}\}", page)
    if leftover:
        sys.exit(f"unfilled: {sorted(set(leftover))}")
    open(sys.argv[1], "w").write(page)
    print("built", len(page))
