#!/usr/bin/env python3
"""Tests of score.py: its outcomes, what it refuses, and the counts that documents quote from the committed rows."""
import hashlib
import json
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import score  # noqa: E402


# What a row of a campaign says about what it ran.
EVIDENCE = {"workload_version": "4", "rt_rev": "abc1234", "http_rev": "def5678",
            "rt_settings": "backend=native;workers=4", "validated": "yes", "given": "-", "binary": "1234abcd",
            "load_cpus": "6,7", "aborted": "0"}
# The operations each kind of load makes, each with its p50 and p99 in a row, and those answered with a stream.
MADE = {"mcp-long": "call list progress control release tool",
        "a2a-live": "send stream poll control live_due release tool",
        "combined": "send stream poll call list progress control live_due release tool busy",
        "mcp-stream": "progress control release"}
STREAMING = ("stream", "progress")


CASE = "mcp-long-60k"


def whole(case):
    """What a row of this kind of load measures."""
    fields = {"done_streams": 100, "done_frames": 1600, "tool_samples": 350}
    for operation in MADE[case.rsplit("-", 1)[0]].split():
        fields.update({f"{operation}_p50_us": 100, f"{operation}_p99_us": 300})
        if operation in STREAMING:
            fields[f"{operation}_events"] = 16
    return fields


def declared(fields):
    """The row, with its arm declared as it says it ran."""
    return {**fields, score.DECLARED: {name: fields.get(name) for name in ("given", "rt_settings")}}


def row(server, run, **changed):
    case = changed.get("case", CASE)
    fields = {**EVIDENCE, **whole(case), "case": CASE, "server": server, "run": str(run), "offered_per_s": "100000", "active": "1000",
              "workers": "4", "server_cpus": "0,1,2,3", "per_s": "100000", "rate_ratio": "1.0", "failures": "0",
              "stranded": "0", "leaked": "0", "cpu_us_per_op": "10.0", "control_p99_us": "200", "control_samples": "4250"}
    return declared({key: str(value) for key, value in {**fields, **changed}.items()})


def rows(a, b, case=CASE, servers=("a", "b")):
    """Rows of two servers, each a list of per-run changes."""
    made = {}
    for server, runs in zip(servers, (a, b)):
        for run, changed in enumerate(runs, 1):
            made[case, server, str(run)] = row(server, run, case=case, **changed)
    return made


def written(made, folder, name="rows.tsv"):
    path = pathlib.Path(folder) / name
    path.write_text("".join("\t".join(f"{k}={v}" for k, v in r.items() if isinstance(k, str)) + "\n"
                            for r in made.values()))
    arms = {server: r[score.DECLARED] for (_, server, _), r in made.items() if score.DECLARED in r}
    (pathlib.Path(folder) / "arms.json").write_text(json.dumps(arms))
    return path


def control(*values):
    return [{"control_p99_us": value} for value in values]


class Outcomes(unittest.TestCase):
    def outcome(self, a, b):
        return score.compare(rows(control(*a), control(*b)), CASE, "a", "b")["control_p99_us"]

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
            score.compare(made, CASE, "a", "b")

    def three(self, **changed):
        return rows([changed, {}, {}], [{}, {}, {}])

    def test_failed_stranded_and_leaked_requests(self):
        for count in ("failures", "stranded", "leaked"):
            self.refuses(self.three(**{count: 1}), count)

    def test_a_case_that_did_not_run(self):
        self.refuses(self.three(error="IndexError"), "did not run")

    def test_a_load_not_offered_in_full(self):
        self.refuses(self.three(rate_ratio=0.98), "in full")

    def test_a_server_that_answered_more_than_it_was_offered(self):
        # Requests held back before the measured window and answered inside it.
        more = [{"per_s": 102100}] * 3
        self.refuses(rows(more, more), "more than it was offered")
        score.check(row("a", 1, per_s=101900))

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
            line = "\t".join(f"{k}={v}" for k, v in row("a", 1).items() if isinstance(k, str)) + "\n"
            file.write(line + line)
            file.flush()
            with self.assertRaisesRegex(score.Refused, "twice"):
                score.load(file.name)


# The measures and the event counts of the streamed requests that each kind of load makes.
class Evidence(unittest.TestCase):
    """What a row of a campaign must say before anything is read from it."""

    def refuses(self, made, saying, case=CASE):
        with self.assertRaisesRegex(score.Refused, saying):
            score.compare(made, case, "a", "b")

    def test_every_piece_of_evidence_is_needed(self):
        for name in EVIDENCE:
            made = rows([{}] * 3, [{}] * 3)
            del made[CASE, "a", "2"][name]
            self.refuses(made, name)

    def test_a_historical_version_of_the_loads(self):
        for version in ("1", "2", "3", "two"):
            self.refuses(rows([{"workload_version": version}] * 3, [{"workload_version": version}] * 3),
                         "workload_version")

    def test_a_run_that_was_not_validated(self):
        self.refuses(rows([{"validated": "no", "invalid": "short_body"}, {}, {}], [{}] * 3), "short_body")

    def test_a_revision_that_identifies_no_source(self):
        for name in ("rt_rev", "http_rev"):
            for revision in ("unknown", "abc1234+dirty"):
                self.refuses(rows([{name: revision}] * 3, [{}] * 3), name)

    def test_runs_of_one_server_that_were_not_built_or_set_alike(self):
        for name in ("rt_rev", "http_rev", "rt_settings", "binary", "load_cpus", "given"):
            self.refuses(rows([{}, {name: "other"}, {}], [{}] * 3), f"{name} differs|differ in {name}")

    def test_a_server_that_counted(self):
        self.refuses(rows([{"rt_settings": "backend=native;counters=yes"}] * 3, [{}] * 3), "counted")

    def test_two_servers_may_be_set_apart(self):
        made = rows([{"rt_settings": "backend=native"}] * 3, [{"rt_settings": "backend=tokio"}] * 3)
        self.assertIn("control_p99_us", score.compare(made, CASE, "a", "b"))

    def test_two_servers_of_two_builds_are_not_compared(self):
        for name in ("rt_rev", "http_rev", "binary", "load_cpus"):
            self.refuses(rows([{}] * 3, [{name: "other"}] * 3), f"{name} differs")

    def test_an_arm_is_what_the_campaign_declared_it_to_be(self):
        for name in ("given", "rt_settings"):
            made = rows([{}] * 3, [{}] * 3)
            made[CASE, "a", "1"][score.DECLARED][name] = "backend=tokio"
            self.refuses(made, f"{name} is not what was declared")
        made = rows([{}] * 3, [{}] * 3)
        del made[CASE, "a", "1"][score.DECLARED]
        self.refuses(made, "not declared")

    def test_a_load_and_its_operations_are_known_by_name(self):
        made = rows([{}] * 3, [{}] * 3)
        for row_ in made.values():
            row_["case"] = "load-100k"
        with self.assertRaisesRegex(score.Refused, "no known load"):
            score.compare({("load-100k", s, r): v for (_, s, r), v in made.items()}, "load-100k", "a", "b")

    def test_every_operation_of_a_load_is_needed_on_both_sides(self):
        for case in ("mcp-long-60k", "a2a-live-100k", "combined-100k", "a2a-live-50k-woken", "mcp-stream-28k"):
            kind = case.rsplit("-", 2)[0] + "-100k" if case.endswith("woken") else case
            for operation in MADE[kind.rsplit("-", 1)[0]].split():
                made = rows([{}] * 3, [{}] * 3, case) if not case.endswith("woken") else rows([{}] * 3, [{}] * 3, kind)
                if case.endswith("woken"):
                    made = {(case, s, r): {**v, "case": case} for (_, s, r), v in made.items()}
                for found in made.values():
                    del found[f"{operation}_p99_us"]
                with self.assertRaisesRegex(score.Refused, f"no {operation}_p99_us"):
                    score.compare(made, case, "a", "b")

    def test_a_stream_is_whole(self):
        for case, operations in (("a2a-live-100k", ("stream",)), ("mcp-long-60k", ("progress",)),
                                 ("combined-100k", ("stream", "progress")), ("mcp-stream-28k", ("progress",))):
            for operation in operations:
                for events in (1, 3, 15, 17):
                    short = {f"{operation}_events": events}
                    self.refuses(rows([short] * 3, [short] * 3, case), f"{operation}_events", case)
            self.refuses(rows([{"done_frames": 1599}] * 3, [{}] * 3, case), "done_frames", case)

    def test_a_request_given_up_on(self):
        self.refuses(rows([{"aborted": 1}, {}, {}], [{}] * 3), "aborted")

    def test_computing_calls_decide_and_as_many_must_complete(self):
        made = rows([{"tool_p99_us": 900}] * 3, [{}] * 3)
        self.assertEqual(score.compare(made, CASE, "a", "b")["tool_p99_us"].verdict, "fail")
        self.refuses(rows([{"tool_samples": 300}] * 3, [{}] * 3), "unequal work, tool_samples")


NAMED = HERE / "traces/named-profiles/confirm-mask.tsv"

# Rows that explain a result and support no comparison: a counted build, a server with no processor limit, a screen
# with no declared arms, and campaigns measured for under 8 s.
UNSCORED = (
    "traces/corrected-defaults/rows.tsv",
    "traces/tuned-screen/confirm.tsv",
    "traces/tuned-screen/rows.tsv",
    "traces/tuned-steal/rows.tsv",
    "traces/work-distribution/rows.tsv",
    "traces/instrumentation-cost/disturbed-rows.tsv",
    "traces/instrumentation-cost/rows.tsv",
    "traces/multicore-screen/unrestricted.tsv",
    "traces/status-latency/rows.tsv",
)


class Window(unittest.TestCase):
    def test_a_run_measured_for_under_eight_seconds_is_refused(self):
        for samples in ("1750", "", "many"):
            with self.assertRaisesRegex(score.Refused, "under 8 s"):
                score.evidence(row("a", 1, control_samples=samples))
        score.evidence(row("a", 1, control_samples="4000"))


class Historical(unittest.TestCase):
    """Rows recorded before a row had to say what it ran: kept, marked, and closed to additions."""

    def listed(self):
        return dict(line.split()[::-1] for line in (HERE / "historical.sha256").read_text().splitlines())

    def test_the_list_is_closed_and_its_files_unchanged(self):
        digest = hashlib.sha256((HERE / "historical.sha256").read_bytes()).hexdigest()
        self.assertEqual(digest, "dde494ae768521616c08998eda3b5584e626fc41df46d5a4b9dafc5f3ff9bd49")
        for path, expected in self.listed().items():
            self.assertEqual(hashlib.sha256((HERE / path).read_bytes()).hexdigest(), expected, path)

    def test_every_committed_campaign_is_listed_or_carries_its_evidence(self):
        for path in sorted(HERE.rglob("*.tsv")):
            text = path.read_text(encoding="utf-8")
            if "\tload=agent\t" not in text.partition("\n")[0]:
                continue
            if str(path.relative_to(HERE)) not in (*self.listed(), *UNSCORED):
                for found in score.load(path).values():
                    score.evidence(found)

    def test_every_unscored_row_is_refused(self):
        for path in UNSCORED:
            found = score.load(HERE / path)
            self.assertTrue(found, path)
            for row in found.values():
                with self.assertRaises(score.Refused):
                    score.evidence(row)

    def test_a_listed_file_is_read_and_known_as_provisional(self):
        found = score.load(NAMED)
        self.assertTrue(score.provisional(found))
        self.assertIn("control_p99_us", score.compare(found, "a2a-live-50k", "balanced", "tokio-default"))

    def test_a_file_that_is_not_the_listed_one_needs_evidence(self):
        with tempfile.TemporaryDirectory() as folder:
            changed = pathlib.Path(folder) / "confirm-mask.tsv"
            changed.write_text(NAMED.read_text().replace("run=1\t", "run=1\tnote=x\t", 1))
            found = score.load(changed)
            self.assertFalse(score.provisional(found))
            with self.assertRaisesRegex(score.Refused, "workload_version"):
                score.compare(found, "a2a-live-50k", "balanced", "tokio-default")

    def test_rows_cannot_claim_to_be_historical(self):
        with tempfile.TemporaryDirectory() as folder:
            made = rows([{"historical": "yes", "validated": "no"}] * 3, [{}] * 3)
            with self.assertRaisesRegex(score.Refused, "validated"):
                score.compare(score.load(written(made, folder)), CASE, "a", "b")

    def test_only_historical_rows_lose_their_streamed_measures(self):
        found = {m: None for m in ("stream_p99_us", "progress_p50_us", "live_due_p99_us", "control_p99_us")}
        self.assertEqual(set(score.standing(score.load(NAMED), found)), {"live_due_p99_us", "control_p99_us"})
        self.assertEqual(set(score.standing(rows([{}], [{}]), found)), set(found))


class ThreeComparisonsOfACampaign(unittest.TestCase):
    """The report of the three comparisons: whole for a current campaign, marked and cut for a historical one."""

    def report(self, path):
        script = HERE / "traces/named-profiles/three.py"
        return subprocess.run([sys.executable, "-I", str(script), str(path)], capture_output=True, text=True,
                              check=True).stdout

    def test_a_current_campaign_shows_its_streamed_requests(self):
        made = rows([{}] * 3, [{}] * 3, "a2a-live-100k", ("balanced", "tokio-default"))
        with tempfile.TemporaryDirectory() as folder:
            said = self.report(written(made, folder))
        self.assertIn("scoring rules 3, workload version 4", said)
        self.assertNotIn("PROVISIONAL", said)
        self.assertRegex(said, r"stream p99\s+1\.00p")

    def test_a_historical_campaign_is_provisional_and_shows_none(self):
        said = self.report(NAMED)
        self.assertIn("PROVISIONAL", said)
        self.assertNotIn("stream p99", said)
        self.assertNotIn("progress p99", said)


# Pass, fail and inconclusive as the documents beside the rows give them. The rows are historical, and the counts are by
# the rules of their time, which took every measure.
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
    "traces/named-profiles/three.txt": ("three.py", "confirm-mask.tsv"),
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
    """Which loads meet every limit in each comparison, as the named-profile report states. Its rows are historical:
    the counts are what was reported, and provisional."""

    def test_loads_meeting_all_limits(self):
        rows = score.load(HERE / "traces/named-profiles/confirm-mask.tsv")

        def meeting(a, b):
            met = set()
            for case in score.cases(rows):
                try:
                    found = score.compare(rows, case, a, b)
                except score.Refused:
                    continue
                found = score.standing(rows, found)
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
