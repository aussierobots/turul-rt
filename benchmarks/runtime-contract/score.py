#!/usr/bin/env python3
"""`score.py TSV... -- A B [A B ...]`: each measure's ratio of server A to server B over paired runs of the application
loads, lower being better, with its 95% interval, as pass, fail or inconclusive against the limits.

Nothing is scored unless both servers did the same work without error: a failed, stranded or leaked request, a load not
offered in full, runs that do not pair, or unequal completed work refuses the comparison. Nor is it unless every row
says what it ran (`EVIDENCE`), except the rows of a file listed in `historical.sha256`: those are provisional, and
their streamed requests are left out, because the loads of the time answered them with an error.
"""
import collections
import hashlib
import math
import pathlib
import statistics
import sys

# The most a ratio may be, and the most its whole interval may be for a measure chosen beforehand to count as a win.
CPU_LIMIT, LATENCY_LIMIT, WIN = 1.03, 1.05, 0.95
CPU = "cpu_us_per_op"
# Application operations, each judged at its p50 and p99. A held stream's events are timed from when they were due.
OPERATIONS = ("send", "poll", "call", "list", "notify", "control", "stream", "progress", "live_due", "release")
FEWEST_RUNS = 3
# Two-sided 95% points of the t distribution, by degrees of freedom; past the table its last value, a little wide.
T95 = (12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179, 2.160, 2.145, 2.131,
       2.120, 2.110, 2.101, 2.093, 2.086, 2.080, 2.074, 2.069, 2.064, 2.060, 2.056, 2.052, 2.048, 2.045, 2.042)
# What the two runs of a pair must share exactly, and what they may differ in by at most a hundredth.
SAME = ("offered_per_s", "active", "workers", "server_cpus", "worker_cpus", "workload_version")
NEAR = ("per_s", "live_events")
# The rules applied to a campaign. Rules 1, of the historical rows, took every measure and asked for no evidence.
RULES = 2
# What a row says of what it ran, and what of it all runs of one server on one case must share.
EVIDENCE = ("workload_version", "rt_rev", "http_rev", "rt_settings", "validated")
BUILD = ("rt_rev", "http_rev", "rt_settings")
# The first version of the loads whose streamed requests stream, and those requests by the kind of load, which is how
# the name of its case starts.
STREAMING_VERSION = 2
STREAMED = {"a2a": ("stream",), "mcp": ("progress",), "combined": ("stream", "progress")}
# Files of rows recorded before a row had to say what it ran, by SHA-256. No file is added to the list.
HISTORICAL_LIST = pathlib.Path(__file__).resolve().with_name("historical.sha256")
# Marks a row of a listed file. No field of a row can spell it.
HISTORICAL = object()
# The measures of requests that the historical loads answered with an error.
INVALID_IN_HISTORICAL = ("stream_", "progress_")

Result = collections.namedtuple("Result", "value low high verdict")


class Refused(ValueError):
    """The rows do not support a comparison."""


def load(*paths):
    """Rows of `key=value` fields, by case, server and run; those of a listed file marked as historical."""
    listed = {line.split()[0] for line in HISTORICAL_LIST.read_text(encoding="utf-8").splitlines()}
    rows = {}
    for path in paths:
        content = pathlib.Path(path).read_bytes()
        historical = hashlib.sha256(content).hexdigest() in listed
        for line in content.decode("utf-8").splitlines():
            row = dict(field.split("=", 1) for field in line.split("\t") if "=" in field)
            key = row["case"], row["server"], row["run"]
            if key in rows:
                raise Refused(f"{key} appears twice")
            if historical:
                row[HISTORICAL] = True
            rows[key] = row
    return rows


def provisional(rows):
    """Whether any of `rows` is historical: nothing read from such rows is established."""
    return any(HISTORICAL in row for row in rows.values())


def standing(rows, found):
    """The measures of `found` that the loads of `rows` did produce."""
    if not provisional(rows):
        return found
    return {measure: result for measure, result in found.items() if not measure.startswith(INVALID_IN_HISTORICAL)}


def measures(row):
    return [f"{o}_{p}_us" for o in OPERATIONS for p in ("p50", "p99") if f"{o}_{p}_us" in row] + [CPU]


def named(row):
    return f"{row['case']} {row['server']} run {row['run']}"


def evidence(row):
    """Refuses a row that does not say what it ran, or ran what no campaign may rest on."""
    who = named(row)
    missing = [name for name in EVIDENCE if not row.get(name)]
    if missing:
        raise Refused(f"{who} does not say {', '.join(missing)}")
    version = row["workload_version"]
    if not version.isdigit() or int(version) < STREAMING_VERSION:
        raise Refused(f"{who} has workload_version={version}, of loads that did not stream")
    if row["validated"] != "yes":
        raise Refused(f"{who} was not validated: {row.get('invalid', 'no reason given')}")
    for name in ("rt_rev", "http_rev"):
        if row[name] == "unknown" or row[name].endswith("+dirty"):
            raise Refused(f"{who} has {name}={row[name]}, which identifies no source")
    for operation in STREAMED.get(row["case"].split("-")[0], ()):
        absent = [f"{operation}_{p}_us" for p in ("p50", "p99") if f"{operation}_{p}_us" not in row]
        if absent:
            raise Refused(f"{who} has no {', '.join(absent)}")
        events = row.get(f"{operation}_events", "0")
        if not events.isdigit() or int(events) < 2:
            raise Refused(f"{who} has {operation}_events={events}: nothing shows that it streamed")


def check(row):
    who = named(row)
    if "error" in row:
        raise Refused(f"{who} did not run: {row['error']}")
    for count in ("failures", "stranded", "leaked"):
        if int(row[count]) != 0:
            raise Refused(f"{who} has {count}={row[count]}")
    if float(row["rate_ratio"]) < 0.99:
        raise Refused(f"{who} was offered its load only {row['rate_ratio']} in full")
    if HISTORICAL not in row:
        evidence(row)


def interval(pairs):
    """The geometric mean of the pairs' ratios with its 95% t interval."""
    if len(pairs) < FEWEST_RUNS:
        raise Refused(f"{len(pairs)} paired runs, fewer than {FEWEST_RUNS}")
    if any(a <= 0 or b <= 0 for a, b in pairs):
        raise Refused("a figure that is not positive has no ratio")
    logs = [math.log(a / b) for a, b in pairs]
    mean = statistics.fmean(logs)
    half = T95[min(len(logs) - 1, len(T95)) - 1] * statistics.stdev(logs) / math.sqrt(len(logs))
    return math.exp(mean), math.exp(mean - half), math.exp(mean + half)


def verdict(measure, low, high):
    limit = CPU_LIMIT if measure == CPU else LATENCY_LIMIT
    return "pass" if high <= limit else "fail" if low > limit else "inconclusive"


def cases(rows):
    return sorted({case for case, _, _ in rows})


def compare(rows, case, a, b):
    """Each measure of server `a` against server `b` on `case`."""
    runs = {s: {run for c, server, run in rows if c == case and server == s} for s in (a, b)}
    if runs[a] != runs[b]:
        raise Refused(f"{case}: runs of {a} and {b} do not pair")
    pairs = [(rows[case, a, run], rows[case, b, run]) for run in sorted(runs[a])]
    for x, y in pairs:
        check(x)
        check(y)
        for name in SAME:
            if x.get(name) != y.get(name):
                raise Refused(f"{case} run {x['run']}: {name} differs, {x.get(name)} and {y.get(name)}")
        for name in NEAR:
            if (name in x) != (name in y) or name in x and abs(float(x[name]) / float(y[name]) - 1) > 0.01:
                raise Refused(f"{case} run {x['run']}: unequal work, {name} {x.get(name)} and {y.get(name)}")
        if measures(x) != measures(y):
            raise Refused(f"{case} run {x['run']}: the two do not measure the same things")
    if not pairs:
        raise Refused(f"{case}: no runs of {a} and {b}")
    for server in (a, b):
        for name in BUILD:
            if len({rows[case, server, run].get(name) for run in runs[server]}) > 1:
                raise Refused(f"{case}: runs of {server} differ in {name}")
    found = {}
    for measure in measures(pairs[0][0]):
        value, low, high = interval([(float(x[measure]), float(y[measure])) for x, y in pairs])
        found[measure] = Result(value, low, high, verdict(measure, low, high))
    return found


def counts(found):
    """How many measures pass, fail and are inconclusive."""
    tally = collections.Counter(result.verdict for result in found.values())
    return tally["pass"], tally["fail"], tally["inconclusive"]


def wins(result):
    return result.high <= WIN


def short(measure):
    return measure.removesuffix("_us_per_op").removesuffix("_us")


def main(arguments):
    if "--" not in arguments:
        sys.exit(__doc__)
    split = arguments.index("--")
    paths, servers = arguments[:split], arguments[split + 1:]
    if not paths or not servers or len(servers) % 2:
        sys.exit(__doc__)
    rows = load(*paths)
    print("PROVISIONAL: historical rows, scored without stream and progress" if provisional(rows)
          else f"scoring rules {RULES}")
    for a, b in zip(servers[::2], servers[1::2]):
        total, lines = [0, 0, 0], []
        for case in cases(rows):
            found = standing(rows, compare(rows, case, a, b))
            total = [t + n for t, n in zip(total, counts(found))]
            failed = " ".join(f"{short(m)}={r.value:.2f}" for m, r in found.items() if r.verdict == "fail")
            won = " ".join(f"{short(m)}={r.value:.2f}" for m, r in found.items() if wins(r))
            lines.append("    {:22}{}/{}/{}  fails: {}\n{:26}wins: {}".format(case, *counts(found), failed or "-", "", won or "-"))
        print(f"{a} / {b}: pass/fail/inconclusive {total[0]}/{total[1]}/{total[2]}")
        print("\n".join(lines))


if __name__ == "__main__":
    main(sys.argv[1:])
