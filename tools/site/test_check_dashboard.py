from __future__ import annotations

import copy
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import check_dashboard  # noqa: E402

LATEST = json.loads((check_dashboard.ROOT / "site/data/latest.json").read_text(encoding="utf-8"))
SCHEMA = json.loads((check_dashboard.ROOT / "site/data/dashboard.schema.json").read_text(encoding="utf-8"))


def planted(edit) -> dict:
    report = copy.deepcopy(LATEST)
    edit(report)
    return report


class CheckDashboardTest(unittest.TestCase):
    def test_the_stored_report_has_no_error(self) -> None:
        self.assertEqual(check_dashboard.report_errors(LATEST, SCHEMA), [])

    def test_each_planted_schema_fault_names_its_path(self) -> None:
        faults = {
            "$: missing siteCommit": lambda r: r.pop("siteCommit"),
            "$.schema: expected 1": lambda r: r.update(schema=2),
            "$.siteCommit: 'not-a-commit' does not match": lambda r: r.update(siteCommit="not-a-commit"),
            "$.summary.options.total: expected integer": lambda r: r["summary"]["options"].update(total="109"),
            "$.summary.extensions.failing: below 0": lambda r: r["summary"]["extensions"].update(failing=-1),
            "$.inputFormats[0].status: 'great' is not in the enum": lambda r: r["inputFormats"][0].update(status="great"),
            "$.outputFormats[0]: unexpected key colour": lambda r: r["outputFormats"][0].update(colour="green"),
            "$.inputFormats[0].name: too short": lambda r: r["inputFormats"][0].update(name=""),
        }
        for expected, edit in faults.items():
            with self.subTest(fault=expected):
                errors = check_dashboard.report_errors(planted(edit), SCHEMA)
                self.assertTrue(any(error.startswith(expected) for error in errors), errors)

    def test_a_schema_keyword_with_no_check_is_an_error(self) -> None:
        schema = copy.deepcopy(SCHEMA)
        schema["properties"]["pandocVersion"]["maxLength"] = 4
        errors = check_dashboard.report_errors(LATEST, schema)
        self.assertEqual(errors, ["$.pandocVersion: the schema keyword maxLength has no check in tools/site/check_dashboard.py"])

    def test_a_summary_count_that_differs_from_the_rows_is_an_error(self) -> None:
        def demote(report: dict) -> None:
            row = next(row for row in report["inputFormats"] if row["status"] == "passing")
            row["status"] = "failing"

        errors = check_dashboard.report_errors(planted(demote), SCHEMA)
        passing = LATEST["summary"]["inputFormats"]["passing"]
        self.assertIn(f"$.summary.inputFormats.passing: {passing}, but the inputFormats rows give {passing - 1}", errors)
        self.assertIn("$.summary.inputFormats.failing: 0, but the inputFormats rows give 1", errors)

    def test_a_bool_for_the_schema_number_is_an_error(self) -> None:
        errors = check_dashboard.report_errors(planted(lambda r: r.update(schema=True)), SCHEMA)
        self.assertEqual(errors, ["$.schema: expected 1"])

    def test_a_duplicate_row_name_is_an_error(self) -> None:
        def duplicate(report: dict) -> None:
            report["extensions"][1]["name"] = report["extensions"][0]["name"]

        errors = check_dashboard.report_errors(planted(duplicate), SCHEMA)
        self.assertEqual(errors, [f"$.extensions: the name {LATEST['extensions'][0]['name']!r} is on 2 rows"])

    def test_more_passing_than_total_is_an_error(self) -> None:
        def inflate(report: dict) -> None:
            check = report["inputFormats"][0]["checks"][0]
            check["passing"] = check["total"] + 1

        errors = check_dashboard.report_errors(planted(inflate), SCHEMA)
        total = LATEST["inputFormats"][0]["checks"][0]["total"]
        self.assertEqual(errors, [f"$.inputFormats[0].checks[0]: passing {total + 1} is larger than total {total}"])
        errors = check_dashboard.report_errors(planted(lambda r: r["summary"]["conformance"].update(passing=r["summary"]["conformance"]["total"] + 1)), SCHEMA)
        self.assertEqual(len(errors), 1)
        self.assertTrue(errors[0].startswith("$.summary.conformance: passing"), errors)

    def test_a_passing_row_with_a_failing_check_is_an_error(self) -> None:
        def fail_a_check(report: dict) -> None:
            check = report["inputFormats"][0]["checks"][0]
            check["passing"] = check["total"] - 1

        errors = check_dashboard.report_errors(planted(fail_a_check), SCHEMA)
        kind = LATEST["inputFormats"][0]["checks"][0]["kind"]
        self.assertEqual(len(errors), 1)
        self.assertTrue(errors[0].startswith(f"$.inputFormats[0]: the status is passing, but the {kind} check passes"), errors)

    def test_status_counts_that_do_not_add_up_to_the_total_are_an_error(self) -> None:
        def not_started(report: dict) -> None:
            report["options"][0]["status"] = "not_started"
            report["summary"]["options"]["passing"] -= 1

        errors = check_dashboard.report_errors(planted(not_started), SCHEMA)
        summary = LATEST["summary"]["options"]
        self.assertEqual(errors, [f"$.summary.options: the status counts add up to {summary['total'] - 1}, but the total is {summary['total']}"])

    def test_the_command_exits_1_on_a_fault_and_0_on_the_stored_report(self) -> None:
        script = [sys.executable, "-B", str(HERE / "check_dashboard.py")]
        self.assertEqual(subprocess.run(script, capture_output=True).returncode, 0)
        with tempfile.TemporaryDirectory(prefix="weavon-dashboard-") as tmp:
            data = Path(tmp) / "latest.json"
            data.write_text(json.dumps(planted(lambda r: r["summary"]["options"].update(total=1))), encoding="utf-8")
            proc = subprocess.run([*script, "--data", str(data)], capture_output=True, text=True)
        self.assertEqual(proc.returncode, 1)
        self.assertIn("$.summary.options.total: 1", proc.stderr)


if __name__ == "__main__":
    unittest.main()
