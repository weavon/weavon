"""Tests of tools/measure/gate.py. Run: python3 -m unittest discover -s tools/measure/tests"""

from __future__ import annotations

import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import gate  # noqa: E402
import measure  # noqa: E402


def row(passed: int, commit: str, dirty: str = "no", total: int = 10, item: str = "-",
        utc: str = "2026-11-17T00:00:00Z") -> measure.Row:
    return measure.Row(utc, commit, dirty, item, "corpus.units", passed, total, "t", "/e")


class Decisions(unittest.TestCase):
    def test_a_baseline_unit_that_fails_or_is_gone_is_lost(self):
        units = [{"id": "a", "status": "pass"}, {"id": "b", "status": "fail"}, {"id": "d", "status": "pass"}]
        self.assertEqual(gate.lost_units(["a", "b", "c"], units), ["b", "c"])

    def test_only_clean_full_rows_of_contained_commits_with_the_same_total_count(self):
        history = [row(7, "x"), row(9, "y"), row(8, "x", dirty="yes"), row(9, "x", item="M1-01"),
                   row(30, "x", total=40)]
        contains = {"x": True, "y": False}.__getitem__
        clean = gate.clean_history(history, contains, [])
        self.assertEqual(gate.fallen_metrics([row(7, "")], clean), [])
        self.assertEqual(gate.fallen_metrics([row(6, "")], clean), ["corpus.units 6/10 is below 7/10 of x"])

    def test_a_correction_makes_the_older_rows_of_its_metric_obsolete(self):
        history = [row(9, "x", utc="2026-11-17T01:00:00Z"), row(5, "x", utc="2026-11-17T03:00:00Z")]
        correction = [{"utc": "2026-11-17T02:00:00Z", "metric": "corpus.units"}]
        clean = gate.clean_history(history, lambda commit: True, correction)
        self.assertEqual(gate.fallen_metrics([row(5, "")], clean), [])
        self.assertEqual(gate.fallen_metrics([row(4, "")], clean), ["corpus.units 4/10 is below 5/10 of x"])


class Steps(unittest.TestCase):
    def setUp(self):
        self.runs = Path(tempfile.mkdtemp(prefix="weavon-gate-test-"))
        self.addCleanup(shutil.rmtree, self.runs, True)
        for patch in (mock.patch.dict(os.environ, {"WEAVON_RUNS": str(self.runs)}),
                      mock.patch.object(measure, "MIN_FREE_BYTES", 0)):
            patch.start()
            self.addCleanup(patch.stop)
        self.ran: list[str] = []

    def step(self, name: str, reason: str | None) -> gate.Step:
        def run(_gate, log):
            self.ran.append(name)
            log.write_text(f"log of {name}\n")
            return reason
        return gate.Step(name, run)

    def run_gate(self, steps: list[gate.Step], *argv: str) -> tuple[int, str, str, dict]:
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(gate, "STEPS", steps), contextlib.redirect_stdout(out), \
                contextlib.redirect_stderr(err):
            code = gate.main(list(argv))
        [record] = list(self.runs.glob("gate/*/gate.json"))
        return code, out.getvalue(), err.getvalue(), json.loads(record.read_text())

    def test_the_gate_stops_at_the_first_failed_step_and_prints_one_line(self):
        code, out, err, record = self.run_gate(
            [self.step("one", None), self.step("two", "it broke"), self.step("three", None)])
        self.assertEqual(code, 1)
        self.assertEqual(self.ran, ["one", "two"])
        self.assertEqual(len(out.splitlines()), 1)
        self.assertRegex(out, r"^gate: FAIL at two after \d+s: it broke \(one \d+s, two \d+s\); log ")
        self.assertIn("log of two", err)
        self.assertEqual([(s["name"], s["status"]) for s in record["steps"]],
                         [("one", "pass"), ("two", "fail"), ("three", "not-run")])
        self.assertIsInstance(record["changed_files"], list)

    def test_the_report_of_a_failed_gate_names_each_step_for_the_suite_of_gate_steps(self):
        report = self.runs / "suite-evidence" / "gate-report.json"
        report.parent.mkdir()
        code, _, _, record = self.run_gate([self.step("one", "it broke"), self.step("two", None)],
                                           "--report", str(report))
        self.assertEqual(code, 1, "the gate keeps its exit code; the runner of the suite reads the report")
        self.assertEqual(json.loads(report.read_text()), record)
        self.assertEqual([(s["name"], s["status"]) for s in record["steps"]], [("one", "fail"), ("two", "not-run")])

    def test_a_gate_with_each_step_passing_exits_0(self):
        code, out, _, record = self.run_gate([self.step("one", None), self.step("two", None)])
        self.assertEqual(code, 0)
        self.assertRegex(out, r"^gate: PASS in \d+s \(one \d+s, two \d+s\); evidence ")
        self.assertEqual(record["result"], "pass")

    def test_a_filtered_gate_stops_at_the_matching_step_and_marks_the_report_quick(self):
        steps = [self.step(name, None) for name in ("one", "two", "three")]
        code, _, _, record = self.run_gate(steps, "--filter", "two")
        self.assertEqual(code, 0)
        self.assertEqual(self.ran, ["one", "two"])
        self.assertTrue(record["quick"])
        self.assertEqual(record["filter"], "two")
        self.assertEqual(record["steps"][-1]["status"], "not-run")

    def path_with(self, *programs: str) -> str:
        folder = self.runs / "path"
        folder.mkdir()
        for program in programs:
            (folder / program).symlink_to(shutil.which(program))
        return str(folder)

    def test_a_command_whose_program_is_missing_fails_and_its_log_says_why(self):
        log = self.runs / "missing.log"
        with mock.patch.dict(os.environ, {"PATH": self.path_with()}):
            reason = gate.command(["cargo", "--version"], log)
        self.assertIn("'cargo'", reason)
        self.assertIn("'cargo'", log.read_text())

    def test_a_step_whose_program_is_missing_fails_the_gate_with_a_report(self):
        steps = [self.step("one", None), gate.Step("tests", gate.cargo("--version")), self.step("three", None)]
        with mock.patch.dict(os.environ, {"PATH": self.path_with("git")}):
            code, out, err, record = self.run_gate(steps)
        self.assertEqual(code, 1)
        self.assertRegex(out, r"^gate: FAIL at tests after \d+s: .*'cargo'")
        self.assertIn("'cargo'", err)
        self.assertEqual(record["result"], "fail")
        self.assertEqual([(s["name"], s["status"]) for s in record["steps"]],
                         [("one", "pass"), ("tests", "fail"), ("three", "not-run")])

    def test_a_gate_without_git_fails_before_the_first_step(self):
        out = io.StringIO()
        with mock.patch.object(gate, "STEPS", [self.step("one", None)]), \
                mock.patch.dict(os.environ, {"PATH": self.path_with()}), contextlib.redirect_stdout(out):
            code = gate.main([])
        self.assertEqual((code, self.ran), (1, []))
        self.assertRegex(out.getvalue(), r"^gate: FAIL before the first step: .*'git'")

    def test_the_harness_step_without_cargo_fails_the_gate_with_a_report(self):
        with mock.patch.dict(os.environ, {"PATH": self.path_with("git")}):
            code, out, err, record = self.run_gate([gate.Step("harness", gate.harness)])
        self.assertEqual(code, 1)
        self.assertRegex(out, r"^gate: FAIL at harness after \d+s: .*'cargo'")
        self.assertIn("'cargo'", err)
        self.assertEqual([(s["name"], s["status"]) for s in record["steps"]], [("harness", "fail")])

    def test_the_measurement_step_without_git_fails_the_gate_with_a_report(self):
        scoreboard = self.runs / "main.tsv"
        measure.append_rows(scoreboard, [measure.Row("2026-11-17T00:00:00Z", "c" * 40, "no", "-", "fake.units",
                                                     7, 10, "t", "/e")])
        without_git = self.path_with()

        def measurement(gate_, log):
            with mock.patch.dict(os.environ, {"PATH": without_git}):
                return gate.measurement(gate_, log)

        with mock.patch.object(gate, "BUILD_SCOREBOARD", scoreboard):
            code, out, _, record = self.run_gate([gate.Step("measurement", measurement)], "--quick")
        self.assertEqual(code, 1)
        self.assertRegex(out, r"^gate: FAIL at measurement after \d+s: .*'git'")
        self.assertEqual([(s["name"], s["status"]) for s in record["steps"]], [("measurement", "fail")])

    def test_the_real_gate_has_each_step_of_the_contract(self):
        names = [s.name for s in gate.STEPS]
        expected_shared = [c.name for c in gate.unified_gate.checks_for_profile("measure")]
        expected_measure = [
            "oracle-sha256", "tests", "oracle-heap-harness", "oracle-heap-pandoc",
            "oracle-heap-corpus", "oracle-heap-commonmark", "baseline-harness",
            "baseline-pandoc", "baseline-corpus", "oracle-sha256-corpus",
            "json-duplicate-key-corpus", "harness", "harness-verdicts", "measurement",
        ]
        self.assertEqual(names, expected_shared + expected_measure)

    def test_the_oracle_check_rejects_a_different_executable(self):
        path = self.runs / "oracle"
        path.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        log = self.runs / "oracle.log"
        with mock.patch.dict(os.environ, {"WEAVON_ORACLE_PANDOC": str(path)}):
            self.assertIn("SHA-256 differs", gate.oracle_sha256(None, log))
        self.assertIn(measure.file_sha256(path), log.read_text())

    def test_the_source_check_rejects_a_direct_call_in_a_crate(self):
        code = Path("crates/converter/src/lib.rs")
        path = self.runs / code
        path.parent.mkdir(parents=True)
        log = self.runs / "source.log"
        with mock.patch.object(gate, "ROOT", self.runs):
            for argument in ['"pandoc"', 'r##"pandoc"##', 'r###"/usr/bin/pandoc"###',
                             '/* first /* nested */ last */ "pandoc"', '// call\n"pandoc"']:
                with self.subTest(argument=argument):
                    path.write_text(f'fn converter() {{}}\nCommand::new({argument});\n', encoding="utf-8")
                    self.assertIn(f"{code}:2", gate.no_oracle_call(None, log))

    def test_the_source_check_keeps_slashes_inside_strings(self):
        code = 'const URL: &str = "https://example.org"; /* comment */\nCommand::new("/usr/bin/pandoc");'
        self.assertIsNotNone(gate.ORACLE_REFERENCE.search(gate.without_rust_comments(code)))

    def test_the_source_check_reports_an_unreadable_file_as_a_failed_step(self):
        repo = self.runs / "unreadable"
        repo.mkdir()
        subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
        code = Path("crates/converter/src/lib.rs")
        (repo / code).parent.mkdir(parents=True)
        (repo / code).write_bytes(b"\xff\xfe\xfd")
        with mock.patch.object(gate, "ROOT", repo):
            self.assertIn(f"cannot read {code}", gate.no_oracle_call(None, self.runs / "source.log"))

    def test_the_source_check_also_scans_untracked_crate_sources(self):
        repo = self.runs / "repo"
        repo.mkdir()
        subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
        code = Path("crates/untracked/src/lib.rs")
        path = repo / code
        path.parent.mkdir(parents=True)
        path.write_text('fn bad() { Command::new("pandoc"); }\n', encoding="utf-8")
        log = self.runs / "untracked.log"
        with mock.patch.object(gate, "ROOT", repo):
            self.assertIn(f"{code}:1", gate.no_oracle_call(None, log))

    def test_the_source_check_exempts_only_top_level_weavon_testkit(self):
        repo = self.runs / "testkit-scope"
        kit = repo / "crates/weavon-testkit/src/lib.rs"
        kit.parent.mkdir(parents=True)
        kit.write_text('fn test() { let _ = "WEAVON_ORACLE_PANDOC"; }\n', encoding="utf-8")
        log = self.runs / "testkit-scope.log"
        with mock.patch.object(gate, "ROOT", repo):
            self.assertIsNone(gate.no_oracle_call(None, log))

            nested = repo / "crates/weavon-html/src/weavon-testkit/foo.rs"
            nested.parent.mkdir(parents=True)
            nested.write_text('fn test() { let _ = "WEAVON_ORACLE_PANDOC"; }\n', encoding="utf-8")
            self.assertIn("crates/weavon-html/src/weavon-testkit/foo.rs:1", gate.no_oracle_call(None, log))


if __name__ == "__main__":
    unittest.main()
