from __future__ import annotations

import json
import re
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import site_data  # noqa: E402

ROOT = site_data.ROOT


def recorded_units(expected: Path) -> int:
    """The number of units in the stored oracle results. The harness compares each of them."""
    return sum(
        len(json.loads(path.read_text(encoding="utf-8"))["units"])
        for path in expected.rglob("*.json")
        if not path.name.startswith("._")
    )


class UnsafeOverrideTest(unittest.TestCase):
    def crate_with(self, source: str) -> bool:
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp) / "src"
            (src / "ffi").mkdir(parents=True)
            (src / "lib.rs").write_text("pub mod ffi;\n", encoding="utf-8")
            (src / "ffi" / "mod.rs").write_text(source, encoding="utf-8")
            return site_data.has_unsafe_override(src)

    def test_crate_level_allow(self) -> None:
        self.assertTrue(self.crate_with("#![allow(unsafe_code)]\n"))

    def test_item_allow_with_reason(self) -> None:
        self.assertTrue(self.crate_with('#[allow(unsafe_code, reason = "exports a C ABI symbol")]\nfn f() {}\n'))

    def test_crate_level_deny_with_reason(self) -> None:
        self.assertTrue(self.crate_with('#![deny(unsafe_code, reason = "only the FFI module needs it")]\n'))

    def test_item_allow_on_several_lines(self) -> None:
        self.assertTrue(self.crate_with('#[allow(\n    unsafe_code,\n    reason = "reads guest memory"\n)]\nfn f() {}\n'))

    def test_forbid_is_no_override(self) -> None:
        self.assertFalse(self.crate_with("#![forbid(unsafe_code)]\n"))


class ConformanceCountTest(unittest.TestCase):
    def test_published_units_match_the_stored_oracle_results(self) -> None:
        published = json.loads((ROOT / "site/data/latest.json").read_text(encoding="utf-8"))["summary"]["conformance"]
        recorded = recorded_units(ROOT / "conformance/expected")
        self.assertEqual(
            published["total"],
            recorded,
            f"site/data/latest.json counts {published['total']:,} units, and conformance/expected/ records {recorded:,}. "
            "Run scripts/gate.sh --update-spec.",
        )

    def test_published_passing_units_match_the_baseline(self) -> None:
        published = json.loads((ROOT / "site/data/latest.json").read_text(encoding="utf-8"))["summary"]["conformance"]
        baseline = json.loads((ROOT / "spec/baseline.json").read_text(encoding="utf-8"))["passing"]
        self.assertEqual(published["passing"], len(baseline))


EARLIER, RELEASE = "v0.3.0", "v0.3.1"


class ServerRecordReleaseTest(unittest.TestCase):
    def parse(self, recorded_for: str, release: str) -> dict:
        summary = json.loads((ROOT / "spec/server-summary.json").read_text(encoding="utf-8"))
        doc = re.sub(r"<!--.*?-->", "", (ROOT / "docs/SERVER.md").read_text(encoding="utf-8"), flags=re.S)
        sentence = f"recorded for {summary['recordedFor']},"
        with tempfile.TemporaryDirectory() as tmp:
            summary_path = Path(tmp) / "server-summary.json"
            doc_path = Path(tmp) / "SERVER.md"
            doc_path.write_text(doc.replace(sentence, f"recorded for {recorded_for},"), encoding="utf-8")
            summary_path.write_text(json.dumps({**summary, "recordedFor": recorded_for}), encoding="utf-8")
            return site_data.parse_server_record(doc_path, summary_path, release=release, oracle=summary["oracle"])

    def test_record_of_an_earlier_release_fails(self) -> None:
        with self.assertRaises(ValueError) as caught:
            self.parse(EARLIER, RELEASE)
        message = str(caught.exception)
        self.assertIn(f"recorded for {EARLIER}, not for the release {RELEASE} of Cargo.toml", message)
        self.assertIn("tools/server/server.py", message)
        self.assertIn("tools/server/summary.py", message)

    def test_record_of_the_release_passes(self) -> None:
        self.assertEqual(self.parse(RELEASE, RELEASE)["recordedFor"], RELEASE)


if __name__ == "__main__":
    unittest.main()
