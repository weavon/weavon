import io
import json
import runpy
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools/measure"))
import check_v040_ledger as gate

APPLE = "aarch64-apple-darwin"
GNU = "x86_64-unknown-linux-gnu"
WINDOWS = "x86_64-pc-windows-msvc"
CAPS = {
    APPLE: 9_999_999,
    "x86_64-apple-darwin": 15_499_999,
    "aarch64-unknown-linux-gnu": 12_223_248,
    "aarch64-unknown-linux-musl": 12_070_496,
    GNU: 14_399_999,
    "x86_64-unknown-linux-musl": 15_399_999,
    WINDOWS: 15_999_999,
}


def comparison(target, feature, base, child):
    return {
        "target": target,
        "base": {"ref": "main", "commit": "a" * 40, "features": feature, "bytes": base},
        "candidate": {"ref": "head", "commit": "b" * 40, "features": feature, "bytes": child},
    }


class LedgerTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.budgets = self.root / "spec.json"
        self.spec = {
            "growth_limit": 16_000,
            "goal_from": "0.4.0",
            "reference_from": "0.5.0",
            "measured_record": "release.json",
            "probes": {},
            "targets": {
                target: {
                    "budget": {"default": cap + 500_000, "next": cap + 500_000},
                    "goal": cap + 1,
                    "reference": 1,
                }
                for target, cap in CAPS.items()
            },
        }
        for target in ("aarch64-unknown-linux-gnu", "aarch64-unknown-linux-musl"):
            self.spec["targets"][target]["budget"] = {"default": CAPS[target], "next": CAPS[target]}
            self.spec["targets"][target]["goal"] += 100
        for feature in ("default", "next"):
            (self.root / feature).mkdir()
            for target, cap in CAPS.items():
                self.measure(cap, cap, target, feature)

    def measure(self, base, child, target=APPLE, feature="next"):
        path = self.root / feature / f"{target}.json"
        path.write_text(json.dumps(comparison(target, feature, base, child)))
        return path

    def run_gate(self, expected=0, *, markdown=False):
        self.budgets.write_text(json.dumps(self.spec))
        args = ["--measurements", str(self.root), "--budgets", str(self.budgets)]
        if not markdown:
            args.append("--json")
        with redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()) as err:
            status = gate.main(args)
        self.assertEqual(status, expected, err.getvalue() or out.getvalue())
        if expected == 2:
            self.assertEqual(out.getvalue(), "")
            self.assertTrue(err.getvalue())
            return err.getvalue()
        self.assertEqual(err.getvalue(), "")
        return out.getvalue()

    def rows(self, expected=0):
        report = json.loads(self.run_gate(expected))
        self.assertEqual(report["ok"], expected == 0)
        self.assertEqual(report["base"], "a" * 40)
        self.assertEqual(report["candidate"], "b" * 40)
        self.assertEqual(len(report["rows"]), 14)
        return {(r["target"], r["features"]): r for r in report["rows"]}

    def test_goal_minus_one_and_tighter_arm_budgets_pass_for_both_features(self):
        rows = self.rows()
        for target, cap in CAPS.items():
            for feature in ("default", "next"):
                row = rows[target, feature]
                self.assertEqual(row["cap"], cap)
                self.assertEqual(row["cut_bytes"], 0)
                self.assertEqual(row["failures"], [])

    def test_first_byte_over_every_cap_fails_even_before_the_version_change(self):
        for target, cap in CAPS.items():
            self.measure(cap, cap + 1, target)
        rows = self.rows(1)
        for target in CAPS:
            self.assertEqual(rows[target, "next"]["cut_bytes"], 1)
            self.assertTrue(rows[target, "next"]["failures"])
            self.assertFalse(rows[target, "default"]["failures"])

    def test_stretch_is_strict_and_advisory_for_linux_and_windows_only(self):
        for target in CAPS:
            self.measure(8_999_999, 8_999_999, target, "default")
            self.measure(8_999_999, 9_000_000, target)
        report = json.loads(self.run_gate())
        self.assertEqual(report["stretch_goal_exclusive"], 9_000_000)
        rows = {(r["target"], r["features"]): r for r in report["rows"]}
        for target in CAPS:
            apple = "apple" in target
            self.assertEqual(rows[target, "default"]["stretch_cut_bytes"], None if apple else 0)
            self.assertEqual(rows[target, "next"]["stretch_cut_bytes"], None if apple else 1)

    def test_growth_at_limit_and_one_byte_over(self):
        self.measure(9_000_000, 9_016_000)
        self.assertEqual(self.rows()[APPLE, "next"]["growth_limit"], 16_000)
        self.measure(9_000_000, 9_016_001)
        row = self.rows(1)[APPLE, "next"]
        self.assertEqual(row["failures"], ["growth"])
        self.assertEqual(row["cut_bytes"], 1)

    def test_tight_budget_limits_growth_independently_by_feature(self):
        self.spec["targets"][GNU]["budget"]["next"] = 14_001_234
        self.measure(14_000_000, 14_001_234, GNU)
        self.assertEqual(self.rows()[GNU, "next"]["growth_limit"], 1_234)
        self.measure(14_000_000, 14_001_235, GNU)
        rows = self.rows(1)
        self.assertEqual(rows[GNU, "next"]["cut_bytes"], 1)
        self.assertIn("budget", rows[GNU, "next"]["failures"])
        self.assertEqual(rows[GNU, "default"]["cap"], 14_399_999)

    def test_saving_over_limit_requires_a_budget_update_at_the_exact_byte(self):
        self.measure(9_016_000, 9_000_000)
        self.assertEqual(self.rows()[APPLE, "next"]["budget_cut_bytes"], 0)
        self.measure(9_016_001, 9_000_000)
        self.spec["targets"][APPLE]["budget"]["next"] = 9_016_001
        row = self.rows(1)[APPLE, "next"]
        self.assertEqual(row["failures"], ["lower budget"])
        self.assertEqual(row["budget_cut_bytes"], 1)
        self.assertEqual(row["cut_bytes"], 0)
        self.spec["targets"][APPLE]["budget"]["next"] = 9_016_000
        self.assertEqual(self.rows()[APPLE, "next"]["budget_cut_bytes"], 0)

    def test_goals_cannot_be_relaxed_and_a_stricter_goal_wins(self):
        self.spec["targets"][WINDOWS]["goal"] = 17_000_000
        self.spec["targets"][APPLE]["goal"] = 9_500_000
        rows = self.rows(1)
        self.assertEqual(rows[WINDOWS, "next"]["cap"], 15_999_999)
        self.assertEqual(rows[APPLE, "next"]["cut_bytes"], 500_000)

    def test_output_is_repeatable_and_shows_exact_cuts(self):
        self.measure(14_745_576, 14_745_576, GNU)
        self.assertEqual(self.run_gate(1), self.run_gate(1))
        text = self.run_gate(1, markdown=True)
        self.assertEqual(text, self.run_gate(1, markdown=True))
        self.assertIn("345577", text)
        self.assertIn("5745577", text)
        self.assertIn(f"below {9_000_000} bytes.", text)
        self.assertIn("FAIL", text)
        self.assertEqual(text.count(GNU), 2)
        self.assertIn("PASS", text)

    def test_missing_or_unexpected_target_and_incomplete_spec(self):
        path = self.root / "next" / f"{WINDOWS}.json"
        path.rename(path.with_name("other.json"))
        self.assertIn(WINDOWS, self.run_gate(2))
        del self.spec["targets"][WINDOWS]
        self.assertIn(WINDOWS, self.run_gate(2))

    def test_feature_fallback_mixed_revisions_and_invalid_identities_fail(self):
        path = self.measure(1, 1)
        for side in ("base", "candidate"):
            for key, value in (("features", "default"), ("features", None), ("commit", "c" * 40), ("commit", "")):
                with self.subTest(side=side, key=key, value=value):
                    data = comparison(APPLE, "next", 1, 1)
                    data[side][key] = value
                    path.write_text(json.dumps(data))
                    self.assertIn(APPLE, self.run_gate(2))

    def test_wrong_target_missing_fields_duplicate_keys_and_bad_json(self):
        path = self.measure(1, 1)
        text = path.read_text()
        for bad in ("", "[]", "null", "{}", text.replace(APPLE, GNU), text.replace('"base"', '"absent"'),
                    text.replace('"bytes": 1', '"bytes": 2, "bytes": 1')):
            with self.subTest(text=bad):
                path.write_text(bad)
                self.run_gate(2)

    def test_invalid_byte_counts_on_either_side(self):
        for value in (0, -1, 1.5, True, "100", None):
            for pair in ((value, 1), (1, value)):
                with self.subTest(pair=pair):
                    self.measure(*pair)
                    self.run_gate(2)

    def test_malformed_budgets_and_postponed_policy_fail(self):
        for key, value in (("growth_limit", True), ("growth_limit", 16_001), ("targets", None),
                           ("goal_from", "0.5.0"), ("probes", [])):
            with self.subTest(key=key):
                previous = self.spec[key]
                self.spec[key] = value
                self.run_gate(2)
                self.spec[key] = previous

    def test_command_reads_the_repository_spec_by_default(self):
        spec = json.loads((ROOT / "spec/size-budgets.json").read_text(encoding="utf-8"))
        for target, limits in spec["targets"].items():
            for feature, budget in limits["budget"].items():
                size = min(budget, limits["goal"] - 1, CAPS[target])
                self.measure(size, size, target, feature)
        args = [gate.__file__, "--measurements", str(self.root), "--json"]
        with patch.object(sys, "argv", args), redirect_stdout(io.StringIO()) as out:
            with self.assertRaises(SystemExit) as exit:
                runpy.run_path(gate.__file__, run_name="__main__")
        self.assertEqual(exit.exception.code, 0)
        report = json.loads(out.getvalue())
        self.assertTrue(report["ok"])
        for row in report["rows"]:
            self.assertEqual(row["budget"], spec["targets"][row["target"]]["budget"][row["features"]])


if __name__ == "__main__":
    unittest.main()
