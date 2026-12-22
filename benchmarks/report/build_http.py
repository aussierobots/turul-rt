#!/usr/bin/env python3
"""The HTTP comparison of the schedulers with Tokio, from the result files under benchmarks/http-candidates/.

Usage: build_http.py OUTPUT.md. The files are written by `measure.sh` there, with the harnesses of the turul-http
repository; the `syscalls-*.tsv` and `deadline-calls.tsv` files are counts from Instruments System Traces.
"""
import pathlib
import statistics
import sys

DATA = pathlib.Path(__file__).resolve().parent.parent / "http-candidates"
SERVERS = ["tokio", "reference", "borrowed", "worker-local", "borrowed-slots", "worker-local-slots",
           "worker-local-handoff", "worker-local-watched", "worker-local-selective"]
SATURATION = ["unary", "concurrent", "stream", "mixed"]


def lines(name):
    return (DATA / name).read_text().splitlines()


def keyed(name):
    """Rows of `key=value` fields."""
    return [dict(f.split("=", 1) for f in line.split("\t") if "=" in f) for line in lines(name)]


def environment(name):
    return dict(line.split("\t", 1) for line in lines(name)[1:] if "\t" in line)


def immediate():
    """One row for each run of the 1,000-client study."""
    rows = []
    for line in lines("immediate.tsv"):
        fields = line.split("\t")
        if "Immediate" not in fields:
            continue
        at = fields.index("Immediate")
        keys = dict(f.split("=", 1) for f in fields if "=" in f)
        rows.append({"server": fields[0], "per_s": float(fields[at + 3]), "p99_ms": float(fields[at + 5]) / 1000,
                     "failed": int(fields[at + 14]) + int(fields[at + 15]), "cores": float(keys["cpu_cores"]),
                     "server_workers": int(keys["server_workers"]), "load_workers": int(keys["load_workers"])})
    return rows


def median(values):
    return statistics.median(values)


def span(values, scale=1.0, digits=0):
    return f"{median(values) / scale:.{digits}f} ({min(values) / scale:.{digits}f}–{max(values) / scale:.{digits}f})"


def table(head, rows):
    return ["| " + " | ".join(head) + " |", "|" + " --- |" * len(head), *("| " + " | ".join(r) + " |" for r in rows), ""]


def of(rows, **wanted):
    return [r for r in rows if all(r.get(k) == v for k, v in wanted.items())]


def numbers(rows, key):
    return [float(r[key]) for r in rows]


def immediate_section():
    rows = immediate()
    server_workers = {r["server_workers"] for r in rows}
    load_workers = {r["load_workers"] for r in rows}
    assert len(server_workers) == len(load_workers) == 1
    tokio = median([r["per_s"] for r in of(rows, server="tokio")])
    out = ["## Immediate requests, 1,000 clients", "",
           f"Closed loop. The server has {server_workers.pop()} workers and the load generator {load_workers.pop()}, on Tokio. "
           f"Medians of {len(of(rows, server='tokio'))} runs with their range. Cores are the server's mean over the whole of a load, ramp "
           "included, and the rate is that of its measured part, so CPU µs/request compares these servers and is not an exact cost.", ""]
    body = []
    for server in SERVERS:
        runs = of(rows, server=server)
        if not runs:
            continue
        per_s = [r["per_s"] for r in runs]
        cores = median([r["cores"] for r in runs])
        body.append([server, span(per_s, 1000, 1), f"{median(per_s) / tokio:.2f}×", f"{cores:.2f}",
                     f"{cores / median(per_s) * 1e6:.1f}", f"{median([r['p99_ms'] for r in runs]):.1f}",
                     str(sum(r["failed"] for r in runs))])
    return out + table(["server", "thousand requests/s", "of Tokio", "server cores", "CPU µs/request", "p99 ms", "failed"], body)


def saturation_section():
    rows = keyed("saturation.tsv")
    out = ["## JSON-RPC at saturation", "",
           "Closed loop from the Tokio load generator, 4 server workers; `unary` has one request in flight, the others 64. "
           "Thousands of operations a second / server CPU µs for each, medians of the runs.", ""]
    body = []
    for server in SERVERS:
        cells = [server]
        for workload in SATURATION:
            runs = of(rows, server=server, workload=workload)
            cells.append(f"{median(numbers(runs, 'per_s')) / 1000:.1f} / {median(numbers(runs, 'cpu_us_per_op')):.1f}"
                         if runs else "–")
        body.append(cells)
    return out + table(["server", *SATURATION], body)


def offered_section():
    rows = keyed("offered.tsv")
    loads = list(dict.fromkeys((r["workload"], r["offered_per_s"]) for r in rows if "workload" in r))
    head = ["load (operations a second)", *SERVERS]
    latency, cpu = [], []
    for workload, rate in loads:
        label = f"`{workload}` {int(rate):,}"
        row, cost = [label], [label]
        for server in SERVERS:
            runs = of(rows, server=server, workload=workload, offered_per_s=rate)
            if not runs:
                row.append("–")
                cost.append("–")
                continue
            kept = median(numbers(runs, "per_s")) >= 0.99 * float(rate)
            row.append(f"{median(numbers(runs, 'p50_us')):.0f} / {median(numbers(runs, 'p99_us')):.0f}" + ("" if kept else " (behind)"))
            cost.append(f"{median(numbers(runs, 'cpu_us_per_op')):.1f}")
        latency.append(row)
        cpu.append(cost)
    return (["## Equal offered loads", "",
             "Arrivals on a fixed schedule, the same for every server; latency counts from the scheduled arrival, and includes the load "
             "generator, which in this study is the native build. p50 / p99 in µs. "
             "A server marked behind did not keep up with the rate.", ""]
            + table(head, latency) + ["Server CPU µs for each operation at the same loads.", ""] + table(head, cpu))


def adapter_section():
    rows = keyed("adapter.tsv")
    before = environment("adapter-before.env")["turul_rt_revision"][:7]
    now = environment("adapter-now.env")["turul_rt_revision"][:7]
    body = []
    for server in ["reference", "worker-local", "worker-local-watched"]:
        for workload in SATURATION:
            old = of(rows, side="before", server=server, workload=workload)
            new = of(rows, side="now", server=server, workload=workload)
            old_rate, new_rate = median(numbers(old, "per_s")), median(numbers(new, "per_s"))
            old_cpu, new_cpu = median(numbers(old, "cpu_us_per_op")), median(numbers(new, "cpu_us_per_op"))
            body.append([server, workload, span(numbers(old, "per_s"), 1000, 1), span(numbers(new, "per_s"), 1000, 1),
                         f"{(new_rate / old_rate - 1) * 100:+.0f}%", f"{old_cpu:.1f}", f"{new_cpu:.1f}",
                         f"{(new_cpu / old_cpu - 1) * 100:+.0f}%"])
    return (["## The socket adapter", "",
             f"turul-rt `{before}` against `{now}`, saturation, the two built from separate clones and run in turn for three rounds. "
             "Thousands of operations a second (median and range) and server CPU µs for each.", ""]
            + table(["server", "workload", "before", "now", "change", "CPU before", "CPU now", "change"], body))


def driver_table(name):
    rows = [dict(f.split("=", 1) for f in line.split("\t") if "=" in f) for line in lines(name)]
    body = []
    for workload in ["concurrent", "stream", "mixed"]:
        for side, label in [("before", "without"), ("now", "with")]:
            runs = of(rows, driver=side, workload=workload)
            body.append([f"`{workload}`", label, f"{median(numbers(runs, 'p50_us')):.0f}",
                         span(numbers(runs, "p99_us")), str(len(runs))])
    return table(["load", "the change in the load generator", "p50 µs", "p99 µs (median and range)", "runs"], body)


def load_generator_section():
    return (["## Why the adapter's rule covers accepted connections only", "",
             "One Tokio server under the native load generator built without and with the change, in turn. With the rule applied "
             "to every socket, including the ones a process opens:", ""]
            + driver_table("load-generator.tsv")
            + ["With the rule limited to accepted connections, which is the revision measured in this report:", ""]
            + driver_table("load-generator-accepted.tsv"))


def calls(name, keys):
    rows = [line.split("\t") for line in lines(name)[1:]]
    return {tuple(r[: keys + 1]): float(r[-1]) for r in rows}


def calls_section():
    columns = [("reads that would block", "recvfrom would block"), ("poller modify", "kevent nchanges=2"),
               ("reactor notify", "kevent nchanges=1"), ("poller wait", "kevent nchanges=0"),
               ("condition signal", "psynch_cvsignal")]
    before, after = calls("syscalls-before.tsv", 2), calls("syscalls-after.tsv", 2)
    out = ["## System calls", "",
           "For each socket write, from a one-second System Trace of the JSON-RPC server under closed load (`syscalls.sh` in "
           "turul-http), before and with the socket adapter's change. A dash is a call the trace did not see.", ""]
    body = []
    for server in ["tokio", "worker-local", "worker-local-watched"]:
        for workload in ["unary", "concurrent", "stream"]:
            cells = [server, workload]
            for _, call in columns:
                old, new = before.get((server, workload, call)), after.get((server, workload, call))
                traced_before = any(k[:2] == (server, workload) for k in before)
                if old is None and new is None:
                    cells.append("–")
                elif not traced_before:
                    cells.append(f"{new:.2f} (not traced before)")
                else:
                    a, b = f"{old:.2f}" if old is not None else "–", f"{new:.2f}" if new is not None else "–"
                    cells.append(a if a == b else f"{a} → {b}")
            body.append(cells)
    out += table(["server", "workload", *(c[0] for c in columns)], body)
    deadlines = calls("deadline-calls.tsv", 2)
    body = []
    for server in ["tokio", "worker-local", "worker-local-watched"]:
        for setting in ["deadlines", "nodeadlines"]:
            body.append([server, "on" if setting == "deadlines" else "off",
                         *(f"{deadlines[(server, setting, call)]:.3f}" if (server, setting, call) in deadlines else "–"
                           for _, call in columns)])
    out += ["With 64 immediate requests in flight, with and without the server's two timers for each request (the request "
            "deadline and `hyper`'s header-read timeout):", ""]
    return out + table(["server", "deadlines", *(c[0] for c in columns)], body)


def findings():
    """What the tables show, every figure computed from them."""
    rows = immediate()
    tokio = median([r["per_s"] for r in of(rows, server="tokio")])
    native = [s for s in SERVERS if s != "tokio"]
    ratios = [median([r["per_s"] for r in of(rows, server=s)]) / tokio for s in native]

    def per_request(server):
        runs = of(rows, server=server)
        return median([r["cores"] for r in runs]) / median([r["per_s"] for r in runs])

    costs = [per_request(s) / per_request("tokio") for s in native]
    saturation = keyed("saturation.tsv")

    def figure(server, workload, key):
        return median(numbers(of(saturation, server=server, workload=workload), key))

    def against_tokio(workload, servers):
        values = [figure(s, workload, "per_s") / figure("tokio", workload, "per_s") for s in servers]
        return between(values)

    own = [s for s in native if s != "reference"]
    lean = ", ".join(f"`{s}` {figure(s, 'unary', 'cpu_us_per_op'):.1f}" for s in ["worker-local-watched", "worker-local-selective"])
    return ["## What it shows", "",
            f"- **Immediate requests:** every native candidate serves {between(ratios)} of Tokio's "
            f"requests a second, for {between(costs)} of its CPU a request. No candidate changes it.",
            f"- **Streams at saturation:** the first-party candidates complete {against_tokio('stream', own)} as many as Tokio; "
            f"the reference {against_tokio('stream', ['reference'])}.",
            f"- **Short requests at saturation:** 64 in flight, native is {against_tokio('concurrent', native)} of Tokio. With "
            f"one in flight the two candidates that avoid a second wake-up use the least CPU: {lean} µs a request against "
            f"Tokio's {figure('tokio', 'unary', 'cpu_us_per_op'):.1f}.",
            "- **What native still pays on each request under load:** one `kevent` change, which `async-io` makes to re-arm "
            "a socket each time it waits; Tokio registers a socket once. Removing it needs a socket reactor other than "
            "`async-io`'s, which is not proposed here.", ""]


def between(values):
    low, high = f"{min(values):.2f}×", f"{max(values):.2f}×"
    return low if low == high else f"{low} to {high}"


def revision(name):
    return environment(name)["turul_rt_revision"][:7]


def main():
    env = environment("saturation.env")
    # The first study and these two were one invocation of `measure.sh`; the offered loads were run again later.
    assert revision("saturation.env") == revision("adapter-now.env")
    assert revision("offered.env") == revision("load-generator-accepted.env") != revision("saturation.env")
    out = ["# HTTP: the schedulers against Tokio", "",
           "Generated by `benchmarks/report/build_http.py` from `benchmarks/http-candidates/`; do not edit it by hand. Measured "
           f"with the harnesses of turul-http at `{env['revision'][:7]}` on {env['cpu']} ({env['logical_cpus']} logical "
           f"processors), {env['os']}, {env['rustc_stable']}. One machine over loopback with the load on the same processors "
           "as the server: these figures compare servers here and say nothing about capacity elsewhere. No Linux figures.", "",
           "| Study | turul-rt |", "| --- | --- |",
           f"| immediate requests, saturation, the adapter's `now` | `{revision('saturation.env')}` |",
           f"| the adapter's `before` | `{revision('adapter-before.env')}` |",
           f"| equal offered loads, the load generator with the final rule | `{revision('offered.env')}` |", "",
           f"`{revision('offered.env')}` differs from `{revision('saturation.env')}` only in how a connection that a process "
           "opens reads; a server's accepted connections read the same way in both, and the studies at the earlier revision "
           "use a Tokio load generator. The system-call counts were taken from the commit before the change with and without "
           "it.", "",
           "The machine was not otherwise idle: the Mail application was seen using more than two cores during the offered-load "
           "study.", "",
           "`owned` and `owned-lending` are left out: the server places no connections, so one worker would take them all.", ""]
    out += (findings() + immediate_section() + saturation_section() + offered_section() + adapter_section() + load_generator_section()
            + calls_section())
    pathlib.Path(sys.argv[1]).write_text("\n".join(out).rstrip() + "\n")


if __name__ == "__main__":
    main()
