#!/usr/bin/env python3
"""Writes docs/plans/rpc-integration.md from the RPC and compile-time TSVs, so every number in it comes from a measurement.

Usage: build_rpc.py OUTPUT.md. Reads benchmarks/runtime-contract/rpc-{micro,micro-ct,mixed,allocations,usage}.tsv,
rpc-env.tsv and compile-times.tsv.
"""
import statistics
import sys

from candidate_tables import CONTRACT, SERIES, Cell, grid, number, ratio_table, rows, table

# Workload, the unit of its cost, and the items one process serves over its warm and measured rounds.
WORKLOADS = [
    ("unary", "ns_per_request"),
    ("unary_context", "ns_per_request"),
    ("unary_per_request", "ns_per_request"),
    ("concurrent", "ns_per_request"),
    ("notify", "ns_per_notification"),
    ("batch", "ns_per_request"),
    ("stream", "ns_per_frame"),
    ("cancel", "ns_per_task"),
]
TIMED = ["concurrent", "batch", "stream"]
CONSUMERS = ["core", "codec", "facade", "server", "streams", "streams-tokio", "streams-native", "streams-native-candidates"]


def cells(name):
    out = {}
    for r in rows(CONTRACT / name):
        workload = r["workload"].removeprefix("rpc/")
        out[(r["series"], workload, r["unit"])] = Cell(number(r["median"]), number(r["ci_lo"]), number(r["ci_hi"]))
    return out


def cost(source):
    return {(s, w): source[(s, w, unit)] for w, unit in WORKLOADS for s in SERIES if (s, w, unit) in source}


def column(source, unit, workloads):
    return {(s, w): source[(s, w, unit)] for w in workloads for s in SERIES if (s, w, unit) in source}


def environment():
    lines = (CONTRACT / "rpc-env.tsv").read_text().splitlines()
    return dict(line.split("\t", 1) for line in lines if "\t" in line)


def dispatch_sections():
    out = []
    names = [w for w, _ in WORKLOADS]
    multi = cost(cells("rpc-micro.tsv"))
    out.append("## Cost of a request, multi-thread\n")
    out.append(
        "Nanoseconds for each request (each notification for `notify`, each frame for `stream`, each cancelled task for "
        "`cancel`), lower is better: the median of the process medians and its 95% interval, six workers. **Bold** is the "
        "lowest in the column and † marks one whose interval overlaps it.\n"
    )
    out.append(grid(multi, names, SERIES))
    out.append("\nThe same against plain Tokio (✓ the interval is apart and lower, ✗ apart and higher, = overlapping):\n")
    out.append(ratio_table(multi, names, SERIES))

    source = cells("rpc-micro.tsv")
    for unit, title in (("p50_us", "Median"), ("p95_us", "95th percentile"), ("p99_us", "99th percentile")):
        out.append(f"\n### {title} latency, microseconds\n")
        if unit == "p50_us":
            out.append(
                "From the spawn of the task that serves a request (or a batch), or writes a stream, to its end, with the "
                "whole round in flight at once: a measure of how a burst drains, not of one request on an idle server.\n"
            )
        out.append(grid(column(source, unit, TIMED), TIMED, SERIES))

    single = cost(cells("rpc-micro-ct.tsv"))
    out.append("\n## Cost of a request, current-thread\n")
    out.append("The same workloads and units on the current-thread flavour of each series.\n")
    out.append(grid(single, names, SERIES))
    out.append("")
    out.append(ratio_table(single, names, SERIES))

    mixed = cells("rpc-mixed.tsv")
    units = ["completed_per_s", "short_p50_us", "short_p99_us", "short_p999_us", "control_p99_us", "heavy_p50_us"]
    for load in ("mixed/0.4", "mixed/0.7"):
        out.append(f"\n## Mixed durations, offered load {load.split('/')[1]}\n")
        out.append(
            "Open-loop arrivals at this share of four workers' capacity: 94% short requests, 5% heavy (1 ms) and 1% control, "
            "each computing and then served through the dispatcher.\n"
        )
        picked = {(s, u): mixed[(s, load, u)] for u in units for s in SERIES if (s, load, u) in mixed}
        higher = {(s, u): c for (s, u), c in picked.items() if u == "completed_per_s"}
        out.append(grid(higher, ["completed_per_s"], SERIES, lower_is_better=False))
        out.append("")
        out.append(grid(picked, units[1:], SERIES))
        lost = max(mixed[(s, load, "lost")].hi for s in SERIES)
        out.append(f"\nRequests lost, the highest upper bound over the series: {lost:.0f}.")
    return out


def resource_sections():
    out = []
    names = [w for w, _ in WORKLOADS]
    allocations = cells("rpc-allocations.tsv")
    units = {w: "blocks_per_" + unit.removeprefix("ns_per_") for w, unit in WORKLOADS}
    blocks = {(s, w): allocations[(s, w, units[w])] for w in names for s in SERIES if (s, w, units[w]) in allocations}
    out.append("\n## Heap allocations\n")
    out.append("Blocks allocated for each request (notification, frame, cancelled task), counted by an allocator in a build of its own.\n")
    out.append(grid(blocks, names, SERIES, digits=2))

    usage = cells("rpc-usage.tsv")
    for unit, title, scale, digits, text in (
        ("cpu_s", "CPU time of a process, seconds", 1.0, 2,
         "User and system time of the whole process. A workload is the same fixed work in every series, so a column "
         "compares series; columns do not compare with each other."),
        ("peak_rss_bytes", "Peak resident memory, MiB", 1 / 2**20, 1, "The largest resident set of the process."),
        ("instructions", "Instructions retired, millions", 1e-6, 0, "Of the whole process, as the processor counts them."),
    ):
        picked = {}
        for s in SERIES:
            for w in names:
                c = usage.get((s, w, unit))
                if c:
                    picked[(s, w)] = Cell(c.median * scale, c.lo * scale, c.hi * scale)
        out.append(f"\n## {title}\n")
        out.append(text + "\n")
        out.append(grid(picked, names, SERIES, digits=digits))
    return out


def compile_section():
    seen = {}
    crates = {}
    for r in rows(CONTRACT / "compile-times.tsv"):
        key = (r["consumer"], r["command"], r["state"])
        seen.setdefault(key, []).append(number(r["seconds"]))
        if r["state"] == "clean":
            crates[r["consumer"]] = int(r["crates"])
    out = ["\n## Compilation\n"]
    out.append(
        "A crate that depends on the named set and nothing else, built offline: from an empty target directory (clean), then "
        "again after touching its one source file (touched). Seconds, the median and the range of the runs.\n\n"
        "- `core`, `codec`: `turul-rpc-core`, `turul-rpc-jsonrpc` alone.\n"
        "- `facade`, `server`, `streams`: `turul-rpc` with no features, `async`, `streams`.\n"
        "- `streams-tokio`, `streams-native`, `streams-native-candidates`: the same with `turul-rt-tokio`, `turul-rt-native`, "
        "or `turul-rt-native` and its candidates.\n"
    )
    commands = ["check", "build", "build --release"]
    for state in ("clean", "touched"):
        header = ["consumer", "crates"] + [f"{c}" for c in commands]
        body = []
        # A run has the consumers its script built.
        for name in (name for name in CONSUMERS if name in crates):
            row = [name, str(crates[name])]
            for command in commands:
                values = seen[(name, command, state)]
                row.append(f"{statistics.median(values):.2f} ({min(values):.2f}–{max(values):.2f})")
            body.append(row)
        out.append(f"\n### {state.capitalize()}\n")
        out.append(table(header, body))
    return out


def findings():
    multi = cells("rpc-micro.tsv")
    single = cells("rpc-micro-ct.tsv")
    mixed = cells("rpc-mixed.tsv")
    blocks = cells("rpc-allocations.tsv")
    natives = SERIES[2:]
    first_party = SERIES[3:]
    unit = dict(WORKLOADS)

    def ratio(source, series, workload, versus="plain-tokio"):
        return source[(series, workload, unit[workload])].median / source[(versus, workload, unit[workload])].median

    def span(values):
        lo, hi = min(values), max(values)
        return f"{lo:.2f}\u00d7" if f"{lo:.2f}" == f"{hi:.2f}" else f"{lo:.2f}\u00d7 to {hi:.2f}\u00d7"

    sequential = [ratio(multi, s, w) for s in SERIES for w in ("unary", "unary_context", "unary_per_request")]
    assert max(abs(r - 1) for r in sequential) < 0.05, sequential
    for w in ("concurrent", "stream", "cancel"):
        for s in natives:
            assert multi[(s, w, unit[w])].lo > multi[("plain-tokio", w, unit[w])].hi, (s, w)
    for w in ("concurrent", "notify", "stream", "cancel"):
        for s in first_party:
            assert multi[(s, w, unit[w])].hi < multi[("reference", w, unit[w])].lo, (s, w)
        for s in natives:
            assert single[(s, w, unit[w])].hi < single[("plain-tokio", w, unit[w])].lo, (s, w)
    high = "mixed/0.7"
    best = mixed[("worker-local", high, "short_p99_us")]
    assert best.hi < mixed[("plain-tokio", high, "short_p99_us")].lo
    reference_tail = mixed[("reference", high, "short_p99_us")]
    assert reference_tail.overlaps(best)
    spread_blocks = max(
        max(blocks[(s, w, "blocks_per_" + unit[w].removeprefix("ns_per_"))].median for s in natives)
        - min(blocks[(s, w, "blocks_per_" + unit[w].removeprefix("ns_per_"))].median for s in natives)
        for w, _ in WORKLOADS
    )
    assert spread_blocks < 0.2, spread_blocks
    context, per_request = (multi[("plain-tokio", w, "ns_per_request")] for w in ("unary_context", "unary_per_request"))
    more = (
        blocks[("plain-tokio", "unary_per_request", "blocks_per_request")].median
        - blocks[("plain-tokio", "unary_context", "blocks_per_request")].median
    )
    return "\n".join([
        "## What the measurements say\n",
        f"- **One request after another, the runtime makes little difference.** All series are within {max(abs(r - 1) for r in sequential) * 100:.1f}% of "
        "plain Tokio on the three `unary` workloads. Some of those differences are separable all the same; the ratio tables mark them.",
        "- **With a task for each request on the multi-thread flavour, plain Tokio is ahead on `concurrent`, `stream` and `cancel`.** The "
        f"first-party candidates take {span([ratio(multi, s, 'concurrent') for s in first_party])} its time on `concurrent`, "
        f"{span([ratio(multi, s, 'stream') for s in first_party])} on `stream` and {span([ratio(multi, s, 'cancel') for s in first_party])} on `cancel`. "
        f"The reference is further behind: {ratio(multi, 'reference', 'concurrent'):.2f}\u00d7, {ratio(multi, 'reference', 'notify'):.2f}\u00d7 on `notify`, "
        f"{ratio(multi, 'reference', 'stream'):.2f}\u00d7 and {ratio(multi, 'reference', 'cancel'):.2f}\u00d7.",
        "- **On the current-thread flavour every native candidate, the reference included, is ahead of plain Tokio on `concurrent`, `notify`, "
        f"`stream` and `cancel`** ({span([ratio(single, s, w) for s in natives for w in ('concurrent', 'notify', 'stream', 'cancel')])}).",
        f"- **Under the skewed load at 0.7, `worker-local` has a short-request 99th percentile of {best.median / 1000:.2f} ms against plain Tokio's "
        f"{mixed[('plain-tokio', high, 'short_p99_us')].median / 1000:.2f} ms**, with intervals apart. This is one unit at one load out of many comparisons, from five processes, and the size of the effect "
        "differs between sessions. The reference's interval "
        f"({reference_tail.lo / 1000:.2f} to {reference_tail.hi / 1000:.2f} ms) is too wide to separate it from any candidate.",
        "- **Allocations do not tell the native candidates apart**: they differ by under 0.2 blocks an item on every workload.",
        f"- **Building a dispatcher for each request and converting twice costs {(per_request.median / context.median - 1) * 100:.0f}% more time and "
        f"{more:.0f} more blocks a request** (plain Tokio, `unary_per_request` against `unary_context`).",
        "",
    ])


def main():
    target = sys.argv[1]
    env = environment()
    parts = [
        "# JSON-RPC over every runtime\n",
        "Generated by `benchmarks/report/build_rpc.py` from the TSVs under `benchmarks/runtime-contract/`; do not edit it "
        "by hand. The workloads are `benchmarks/runtime-contract/harness/src/rpc.rs`, run by `run_rpc.sh` and "
        "`compile_times.sh`. The revision measured is "
        f"`{env['revision'][:12]}`; files changed and not committed at the time: {env['dirty_files']} (result files, documents and scripts, no crate source).\n",
        INTRO,
        findings(),
        *dispatch_sections(),
        *resource_sections(),
        *compile_section(),
        NOTES,
    ]
    with open(target, "w") as f:
        f.write("\n".join(parts))


INTRO = """## What is measured

`turul-rpc` 0.2.5 parses, dispatches and serialises; the runtime under it is plain Tokio, the Turul tokio backend or one
of the five native candidates, all running the same source. No socket is involved: these figures price the dispatch layer
and what a runtime adds to it. `turul-rpc` is a dependency of the benchmarks only. It names no runtime, and no Turul RT
crate is added to it or required by it. The HTTP and event-stream layers above it are measured in `turul-http`. These figures are not an HTTP baseline and do not compare with those: the workloads and what is timed differ.

| Workload | One round |
| --- | --- |
| `unary` | 1,000 requests one after another in one task |
| `unary_context` | the same with a session context |
| `unary_per_request` | the same with a dispatcher built for each request, the parameters copied into a new map and the response turned into a value before it is written |
| `concurrent` | 1,000 requests, a task each, spawned by four tasks |
| `notify` | 1,000 notifications, a task each |
| `batch` | 100 batches of ten requests, a task each |
| `stream` | 100 streams of 16 frames, a task producing and a task serialising each |
| `cancel` | 1,000 tasks inside a handler that never answers, cancelled together |
| `mixed/<load>` | the skewed open-loop load, each request served through the dispatcher |
"""


NOTES = """
## Possible later work in the frameworks

Read from `turul-a2a` at `83e9a6d` and `turul-mcp-framework` at `dc8a74e`; neither was changed. `turul-a2a`'s JSON-RPC
handler (`crates/turul-a2a/src/jsonrpc.rs`) does this for each non-streaming request:

- parses the body into a `serde_json::Value`, clones `params` out of it, copies it again into a `HashMap`, and turns that
  back into a `Value` inside the handler;
- clones the claims, and puts the negotiated extensions into the session context as JSON that the handler parses back;
- builds a new `JsonRpcDispatcher` and boxes its handler;
- turns the response into a `Value` before `Json` serialises it.

`turul-mcp-framework` builds its dispatcher once and shares it behind an `Arc`. `unary_per_request` against
`unary_context` prices the A2A shape in this harness, with a smaller request and no authorisation, storage or HTTP: it
bounds nothing about A2A's end-to-end cost. Each of the four is a change inside `turul-a2a` and needs no runtime change.

## Limits

- One host (macOS, Apple M5 Max, 18 cores); no Linux and no Lambda.
- In-process dispatch only: no sockets, no HTTP, no event-stream framing.
- The handlers return at once or never; none waits for storage or another service.
- An interval that overlaps another's does not show a difference.
- No candidate is selected as the default by this document (ADR-009 D10).
"""


if __name__ == "__main__":
    main()
