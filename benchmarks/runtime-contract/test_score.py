#!/usr/bin/env python3
"""Tests of score.py: its outcomes, what it refuses, and the counts that documents quote from the committed rows."""
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import score  # noqa: E402


def row(server, run, **changed):
    fields = {"case": "load-100k", "server": server, "run": str(run), "offered_per_s": "100000", "active": "1000",
              "workers": "4", "server_cpus": "0,1,2,3", "per_s": "100000", "rate_ratio": "1.0", "failures": "0",
              "stranded": "0", "leaked": "0", "cpu_us_per_op": "10.0", "control_p99_us": "200"}
    return {**fields, **{key: str(value) for key, value in changed.items()}}


def rows(a, b):
    """Rows of servers `a` and `b`, each a list of per-run changes."""
    made = {}
    for server, runs in (("a", a), ("b", b)):
        for run, changed in enumerate(runs, 1):
            made["load-100k", server, str(run)] = row(server, run, **changed)
    return made


def control(*values):
    return [{"control_p99_us": value} for value in values]


class Outcomes(unittest.TestCase):
    def outcome(self, a, b):
        return score.compare(rows(control(*a), control(*b)), "load-100k", "a", "b")["control_p99_us"]

    def test_within_the_limit_passes(self):
        self.assertEqual(self.outcome((200, 202, 204), (200, 202, 204)).verdict, "pass")

    def test_wholly_beyond_the_limit_fails(self):
        self.assertEqual(self.outcome((230, 232, 234), (200, 202, 204)).verdict, "fail")

    def test_an_interval_that_takes_in_the_limit_is_inconclusive(self):
        found = self.outcome((180, 250, 190, 240), (200, 200, 200, 200))
        self.assertEqual(found.verdict, "inconclusive")
        self.assertLess(found.low, 1.05)
        self.assertGreater(found.high, 1.05)

    def test_a_win_needs_the_whole_interval(self):
        self.assertTrue(score.wins(self.outcome((100, 101, 102), (200, 202, 204))))
        self.assertFalse(score.wins(self.outcome((195, 200, 205), (200, 200, 200))))

    def test_runs_that_differ_give_an_interval_with_width(self):
        # Ratios 1.0, 1.1 and 1.21: a geometric mean of 1.1, and 4.303 standard errors of the logs each side.
        value, low, high = score.interval([(100, 100), (110, 100), (121, 100)])
        self.assertAlmostEqual(value, 1.1, places=9)
        self.assertAlmostEqual(low, 0.8684, places=3)
        self.assertAlmostEqual(high, 1.3934, places=3)

    def test_cpu_has_the_tighter_limit(self):
        self.assertEqual(score.verdict("cpu_us_per_op", 1.035, 1.04), "fail")
        self.assertEqual(score.verdict("control_p99_us", 1.035, 1.04), "pass")


class Refusals(unittest.TestCase):
    def refuses(self, made, saying):
        with self.assertRaisesRegex(score.Refused, saying):
            score.compare(made, "load-100k", "a", "b")

    def three(self, **changed):
        return rows([changed, {}, {}], [{}, {}, {}])

    def test_failed_stranded_and_leaked_requests(self):
        for count in ("failures", "stranded", "leaked"):
            self.refuses(self.three(**{count: 1}), count)

    def test_a_case_that_did_not_run(self):
        self.refuses(self.three(error="IndexError"), "did not run")

    def test_a_load_not_offered_in_full(self):
        self.refuses(self.three(rate_ratio=0.98), "in full")

    def test_unequal_completed_work(self):
        self.refuses(self.three(per_s=97000), "unequal work")
        self.refuses(rows([{"live_events": 90}] * 3, [{"live_events": 100}] * 3), "unequal work")

    def test_unequal_processors(self):
        self.refuses(self.three(server_cpus="0,1"), "server_cpus")

    def test_runs_that_do_not_pair(self):
        self.refuses(rows([{}, {}, {}], [{}, {}]), "do not pair")

    def test_too_few_runs(self):
        self.refuses(rows([{}, {}], [{}, {}]), "fewer than")

    def test_a_server_that_is_not_there(self):
        self.refuses(rows([], []), "no runs")

    def test_the_same_run_twice(self):
        with tempfile.NamedTemporaryFile("w", suffix=".tsv") as file:
            line = "\t".join(f"{k}={v}" for k, v in row("a", 1).items()) + "\n"
            file.write(line + line)
            file.flush()
            with self.assertRaisesRegex(score.Refused, "twice"):
                score.load(file.name)


# Pass, fail and inconclusive as the documents beside the rows give them.
QUOTED = {
    "traces/tuned-echo/http.tsv": {
        ("native-default", "tokio-default"): (30, 9, 8),
        ("native-short", "tokio-default"): (37, 3, 7),
        ("native", "tokio-default"): (40, 2, 5),
        ("native-short", "native-default"): (26, 9, 12),
        ("native", "tokio-pool4"): (40, 1, 6),
    },
}


class Committed(unittest.TestCase):
    def test_quoted_counts_follow_from_the_committed_rows(self):
        for path, pairs in QUOTED.items():
            found = score.load(HERE / path)
            for (a, b), expected in pairs.items():
                total = [score.counts(score.compare(found, case, a, b)) for case in score.cases(found)]
                self.assertEqual(tuple(map(sum, zip(*total))), expected, f"{path}: {a} / {b}")


# Committed reports, and the script and rows each must still follow from.
REPORTS = {
    "traces/qualification/confirm-mask.txt": ("report.py", "confirm-mask.tsv"),
    "traces/qualification/confirm-pinned.txt": ("report.py", "confirm-pinned.tsv"),
    "traces/qualification/capacity.txt": ("capacity.py", "capacity.tsv"),
}


class CommittedReports(unittest.TestCase):
    def test_reports_follow_from_the_committed_rows(self):
        for report, (script, rows) in REPORTS.items():
            folder = (HERE / report).parent
            said = subprocess.run([sys.executable, "-I", str(folder / script), str(folder / rows)],
                                  capture_output=True, text=True, check=True).stdout
            self.assertEqual(said, (HERE / report).read_text(), report)


class QuotedCpu(unittest.TestCase):
    def test_cpu_per_request_of_the_defaults_is_as_the_report_says(self):
        for placement in ("mask", "pinned"):
            rows = score.load(HERE / f"traces/qualification/confirm-{placement}.tsv")
            for case in score.cases(rows):
                found = score.compare(rows, case, "native-default", "tokio-default")[score.CPU]
                if case.startswith("a2a-live"):
                    self.assertGreater(found.low, 1, case)
                    self.assertTrue(1.0195 <= found.value < 1.0295, (placement, case, found.value))
                elif case.startswith("mcp-long"):
                    self.assertLess(abs(found.value - 1), 0.012, (placement, case))


class ThreeComparisons(unittest.TestCase):
    """Which loads meet every limit in each comparison, as the named-profile report states."""

    def test_loads_meeting_all_limits(self):
        rows = score.load(HERE / "traces/named-profiles/confirm-mask.tsv")

        def meeting(a, b):
            met = set()
            for case in score.cases(rows):
                try:
                    found = score.compare(rows, case, a, b)
                except score.Refused:
                    continue
                # The agent loads' stream and progress measures are of an error reply, and no verdict may rest on them.
                found = {m: r for m, r in found.items() if not m.startswith(("stream_", "progress_"))}
                _, failed, open_ = score.counts(found)
                if not failed and not open_ and score.wins(found["control_p99_us"]):
                    met.add(case)
            return met

        mcp = {"mcp-long-30k", "mcp-long-60k"}
        self.assertEqual(meeting("balanced", "tokio-default"), mcp)
        self.assertEqual(meeting("mixed-compute", "tokio-default"), mcp | {"combined-100k"})
        self.assertEqual(meeting("io-responsive", "tokio-default"), set())
        for tuned in (("mixed-compute", "tokio-e7-inplace"), ("mixed-compute", "tokio-e7-cap-pool"),
                      ("io-responsive", "tokio-e7")):
            self.assertEqual(meeting(*tuned), set(), tuned)


class SameAsTheHttpSummary(unittest.TestCase):
    """`turul-http`, when it is checked out beside this repository, takes the same interval."""

    def test_interval(self):
        summary = HERE.parents[2] / "turul-http/benchmarks/rpc/summary.py"
        if not summary.exists():
            self.skipTest("turul-http is not beside this repository")
        sys.path.insert(0, str(summary.parent))
        import summary as theirs
        pairs = [(100, 100), (110, 100), (121, 100), (98, 101)]
        ours = score.interval(pairs)
        for got, expected in zip(ours, map(float, re.findall(r"[0-9.]+", theirs.ratio(pairs)))):
            self.assertAlmostEqual(got, expected, delta=0.002)


if __name__ == "__main__":
    unittest.main()
