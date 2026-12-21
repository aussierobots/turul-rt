#!/usr/bin/env python3
"""Writes the message-cost and offered-load report from the placement TSVs: `build_placement.py OUTPUT.md`.

Every figure in the text is read from those files. A sentence that states a comparison checks it first and stops the
build if the files no longer support it.
"""
import csv
import sys
from pathlib import Path

CONTRACT = Path(__file__).resolve().parent.parent / "runtime-contract"
FIRST_PARTY = ["borrowed", "worker-local", "borrowed-slots", "worker-local-slots", "worker-local-handoff"]


def rows(name):
    with open(CONTRACT / name) as f:
        return list(csv.DictReader(f, delimiter="\t"))


def table(header, body):
    lines = ["| " + " | ".join(header) + " |", "|" + "---|" * len(header)]
    lines += ["| " + " | ".join(str(cell) for cell in row) + " |" for row in body]
    return "\n".join(lines) + "\n"


def ordered(values):
    return list(dict.fromkeys(values))


def show(value):
    if value == "":
        return "–"
    number = float(value)
    if number >= 100:
        return f"{number:,.0f}"
    return f"{number:.1f}" if number >= 10 else f"{number:.3g}"


def between(values):
    low, high = min(values), max(values)
    return show(low) if show(low) == show(high) else f"{show(low)} to {show(high)}"


def check(claim, holds):
    if not holds:
        sys.exit(f"the files no longer support: {claim}")


class Messages:
    def __init__(self):
        self.rows = rows("placement-messages.tsv")
        self.cells = {(r["series"], r["placement"], r["workers"], r["link"], r["pairs"]): r for r in self.rows}

    def at(self, series, column, workers, link="slot", pairs="1", placement="spread"):
        return float(self.cells[series, placement, str(workers), link, str(pairs)][column])

    def table(self, column):
        keys = ordered((r["workers"], r["link"], r["pairs"]) for r in self.rows)
        names = ordered((r["series"], r["placement"]) for r in self.rows)
        body = []
        for series, placement in names:
            found = [self.cells.get((series, placement, *key)) for key in keys]
            name = series if placement == "spread" else f"{series}, together"
            if all(cell is None or cell[column] == "" for cell in found):
                continue
            body.append([name, *[show(cell[column]) if cell else "–" for cell in found]])
        header = ["series"] + [f"{w} w · {link} · {pairs}" for w, link, pairs in keys]
        return table(header, body)


class Load:
    def __init__(self):
        self.rows = rows("placement-load.tsv")
        self.cells = {(r["series"], r["load"]): r for r in self.rows}
        self.loads = ordered(r["load"] for r in self.rows)
        self.series = ordered(r["series"] for r in self.rows)

    def at(self, series, load, column):
        return float(self.cells[series, load][column])

    def table(self, columns):
        header = ["series"] + [f"{title} at {load}" for _, title in columns for load in self.loads]
        body = [[s, *[show(self.cells[s, load][column]) for column, _ in columns for load in self.loads]]
                for s in self.series]
        return table(header, body)


def message_findings(m):
    tokio = m.at("plain-tokio", "ns_per_message", 1)
    check("at one worker no work-sharing first-party candidate costs more than plain tokio",
          all(m.at(s, "ns_per_message", 1) <= tokio for s in FIRST_PARTY))
    one_cpu = [m.at(s, "cpu_ns_per_message", 1) for s in FIRST_PARTY]
    tokio_cpu = m.at("plain-tokio", "cpu_ns_per_message", 1)
    check("at one worker plain tokio uses less processor time than any of them", tokio_cpu < min(one_cpu))
    spread = [m.at(s, "ns_per_message", 4) for s in FIRST_PARTY]
    four = m.at("plain-tokio", "ns_per_message", 4)
    check("at four workers and one pair each of them costs more than twice plain tokio", min(spread) > 2 * four)
    busy = [m.at(s, "ns_per_message", 4, pairs=64) for s in FIRST_PARTY]
    reference = m.at("reference", "ns_per_message", 4, pairs=64)
    check("with many pairs the reference costs more than twice any of them", reference > 2 * max(busy))
    far = m.at("owned", "ns_per_message", 4)
    near = m.at("owned", "ns_per_message", 4, placement="together")
    check("with one pair, a message to another worker's task costs more than ten times one that stays", far > 10 * near)
    check("that message wakes a worker about once", abs(m.at("owned", "wake_ups_per_message", 4) - 1) < 0.05)
    added = [m.at(s, "ns_per_message", 1, link="async-channel", pairs=n) - m.at(s, "ns_per_message", 1, pairs=n)
             for s in ["plain-tokio", "turul-tokio", "reference", *FIRST_PARTY] for n in (1, 64)]
    return [
        "## What the message measurements show\n",
        "\"Work-sharing candidates\" below are the five first-party candidates in which any worker may run a task: "
        "`owned` and `owned-lending` are reported apart.\n",
        f"- **On one worker they take no longer than Tokio, but use more processor time.** A round through the mailbox "
        f"takes {between([m.at(s, 'ns_per_message', 1) for s in FIRST_PARTY])} ns a message against {show(tokio)} ns on "
        f"plain Tokio; the processor time is {between(one_cpu)} ns against {show(tokio_cpu)} ns. The reference is alike "
        "on both. Why Tokio's process is off the processor for part of the time is not established.",
        f"- **One pair on four workers takes {between(spread)} ns against {show(four)} ns.** The work-sharing "
        f"candidates find the receiving task on another thread for "
        f"{between([m.at(s, 'moves_per_message', 4) for s in FIRST_PARTY])} of messages, Tokio for "
        f"{show(m.at('plain-tokio', 'moves_per_message', 4))}. What the gap is made of is not separated here.",
        f"- **With 64 pairs, the reference moves tasks on {show(m.at('reference', 'moves_per_message', 4, pairs=64))} of "
        f"messages and takes {show(reference)} ns; the work-sharing candidates take {between(busy)} ns and Tokio "
        f"{show(m.at('plain-tokio', 'ns_per_message', 4, pairs=64))} ns.** At twelve workers the reference uses "
        f"{show(m.at('reference', 'cpu_ns_per_message', 12, pairs=64))} ns of processor time a message against Tokio's "
        f"{show(m.at('plain-tokio', 'cpu_ns_per_message', 12, pairs=64))} ns.",
        f"- **Waking a sleeping owner is the dear step for owned tasks.** One pair placed apart on `owned` takes "
        f"{show(far)} ns a message with one wake-up each. With 64 pairs apart, where the owners are seldom asleep, it "
        f"takes {show(m.at('owned', 'ns_per_message', 4, pairs=64))} ns. Placed together it takes {show(near)} ns for one "
        f"pair and {show(m.at('owned', 'ns_per_message', 4, pairs=64, placement='together'))} ns for 64.",
        f"- **The channel has its own cost.** On one worker, with one pair or 64, `async-channel` adds {between(added)} "
        "ns a message over the mailbox on plain Tokio, the Turul tokio backend, the reference and the work-sharing "
        "candidates.\n",
    ]


def load_findings(load):
    native = [s for s in load.series if s not in ("plain-tokio", "tokio-per-core", "turul-tokio")
              and not s.endswith("+park")]
    sharing = [s for s in native if not s.startswith("owned")]
    low, middle, high = load.loads
    for s in ("reference", "worker-local"):
        check("the park driver raises the median by more than a quarter at the two lower loads",
              all(load.at(f"{s}+park", l, "short_p50_us") > 1.25 * load.at(s, l, "short_p50_us") for l in (low, middle)))
    check("at the highest load the park driver's effect on the reference is within a twentieth",
          abs(load.at("reference+park", high, "short_p50_us") / load.at("reference", high, "short_p50_us") - 1) < 0.05)
    check("pinning connections raises the median at the middle load by more than three times",
          min(load.at(s, middle, "short_p50_us") for s in ("owned", "tokio-per-core"))
          > 3 * max(load.at(s, middle, "short_p50_us") for s in [*sharing, "plain-tokio", "turul-tokio"]))
    check("lending brings the median at the middle load below a quarter of owned",
          load.at("owned-lending", middle, "short_p50_us") < load.at("owned", middle, "short_p50_us") / 4)
    # Processor time beyond the computing the requests ask for, in processors.
    work = 0.94 * 20 + 0.05 * 1000 + 0.01 * 1

    def beyond(s, l):
        return (load.at(s, l, "server_cpu_us_per_request") - work) * load.at(s, l, "offered_per_s") / 1e6

    native_beyond = [beyond(s, l) for s in sharing for l in load.loads]
    tokio_beyond = [beyond("plain-tokio", l) for l in load.loads]
    check("the work-sharing native candidates use more beyond the computing than plain tokio",
          min(native_beyond) > max(tokio_beyond))
    spreads = [float(r["short_p99_high"]) / float(r["short_p99_low"]) for r in load.rows]
    late = max(float(r["client_late_p99_us"]) for r in load.rows)
    drivers = "; ".join(
        f"`{s}` {show(load.at(s, low, 'short_p50_us'))} against {show(load.at(s + '+park', low, 'short_p50_us'))} µs "
        f"at load {low} and {show(load.at(s, middle, 'short_p50_us'))} against "
        f"{show(load.at(s + '+park', middle, 'short_p50_us'))} µs at {middle}" for s in ("reference", "worker-local"))
    return [
        "## What the load measurements show\n",
        f"- **Workers that drive the reactor answer sooner at the lower loads.** Median latency of a short request with "
        f"the workers driving it, against workers that only sleep and leave it to other threads: {drivers}. At load "
        f"{high} the reference shows {show(load.at('reference', high, 'short_p50_us'))} against "
        f"{show(load.at('reference+park', high, 'short_p50_us'))} µs.",
        f"- **Giving each connection to one worker costs the median under this mix.** At load {middle} the median is "
        f"{show(load.at('owned', middle, 'short_p50_us'))} µs on `owned` and "
        f"{show(load.at('tokio-per-core', middle, 'short_p50_us'))} µs on a current-thread Tokio runtime for each worker. "
        f"Where any worker may run a task it is {between([load.at(s, middle, 'short_p50_us') for s in sharing])} µs on "
        f"the native candidates, {show(load.at('plain-tokio', middle, 'short_p50_us'))} µs on plain Tokio and "
        f"{show(load.at('turul-tokio', middle, 'short_p50_us'))} µs on the Turul tokio backend. Lending brings "
        f"`owned-lending` to {show(load.at('owned-lending', middle, 'short_p50_us'))} µs.",
        f"- **The work-sharing native candidates use more processor time beyond the computing.** Over the three loads "
        f"they use {between(native_beyond)} of a processor more than the requests ask for, plain Tokio "
        f"{between(tokio_beyond)}. It does not grow in step with the request rate, so it is not all a cost of each "
        "request; what it is made of is not separated here.",
        f"- **The tails are not resolved.** Across the rounds of one cell the 99th percentile of a short request differs "
        f"by up to {max(spreads):.0f} times, and the load client's own 99th percentile lateness, the median over rounds, "
        f"reaches {show(late)} µs. No ranking of p99 or p999 is drawn from these files.\n",
    ]


def main():
    env = dict(line.split("\t", 1) for line in (CONTRACT / "placement-env.tsv").read_text().splitlines() if "\t" in line)
    m, load = Messages(), Load()
    first = load.rows[0]
    parts = [
        "# Message cost, and latency at the same offered load\n",
        "Generated by `benchmarks/report/build_placement.py` from the `placement-*.tsv` files under "
        "`benchmarks/runtime-contract/`; do not edit it by hand. Run by `run_placement.sh` on "
        f"{env['computer_name']} ({env['cpu']}, {env['logical_cpus']} logical processors, {env['os']}, "
        f"{env['rustc_stable']}) at revision `{env['revision'][:12]}`; files changed and not committed at the time: "
        f"{env['dirty_files']} (the environment record itself).\n",
        "## What is measured\n",
        "- **Messages** (`harness/src/messages.rs`): pairs of tasks, one value each way for each round. `slot` is a "
        "mailbox of one place, a lock and a waker; `async-channel` carries `turul_rt::sync::mpsc`; `tokio` is Tokio's "
        "`mpsc`. `together` puts both tasks of a pair on one worker, for the candidates whose tasks have owners. A move "
        "is a task found on another thread after waiting. All pairs run at once and a figure \"a message\" is the elapsed "
        "time over all their messages, so with 64 pairs it measures throughput, not the delay of one message.\n"
        f"- **Load** (`serve.rs`, `load.rs`): {first['connections']} connections to a server of {first['workers']} "
        "workers, each connection a task with a helper task that does the computing. One thread sends a fixed schedule "
        "with exponential gaps without waiting for answers, and a thread for each connection reads them: 94% of requests compute 20 µs, 5% 1 ms and 1% 1 µs. "
        "Latency runs from when a request was due. The offered load is the computing asked for over the workers, so it "
        f"leaves out the cost of the runtime and the sockets. {first['runs']} rounds of {first['seconds']} s.\n"
        "- `+park`: workers that only sleep. The reactor is then driven by threads that are not workers, chiefly the one "
        "that accepts connections.\n"
        "- Loopback on one machine, with the client on the same processors as the server. Nothing here is HTTP.\n",
        *message_findings(m),
        *load_findings(load),
        "## Nanoseconds a message\n",
        "Columns are workers, link and pairs.\n",
        m.table("ns_per_message"),
        "## Moves a message\n",
        m.table("moves_per_message"),
        "## Workers woken a message\n",
        "Counted by the first-party executor only.\n",
        m.table("wake_ups_per_message"),
        "## Processor nanoseconds a message\n",
        "Includes the start of the process and the warm-up.\n",
        m.table("cpu_ns_per_message"),
        "## Short requests, microseconds\n",
        "Columns are the figure and the offered load.\n",
        load.table([("short_p50_us", "p50")]),
        load.table([("short_p99_us", "p99")]),
        "Smallest and largest p99 over the rounds:\n",
        load.table([("short_p99_low", "smallest"), ("short_p99_high", "largest")]),
        "Lateness of the load client, 99th percentile:\n",
        load.table([("client_late_p99_us", "late")]),
        "## Heavy and control requests, microseconds\n",
        load.table([("heavy_p50_us", "heavy p50"), ("control_p50_us", "control p50")]),
        "## Server processor time, microseconds a request\n",
        load.table([("server_cpu_us_per_request", "CPU")]),
    ]
    Path(sys.argv[1]).write_text("\n".join(parts))


if __name__ == "__main__":
    main()
