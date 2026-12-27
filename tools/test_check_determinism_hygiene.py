"""Exercise the determinism checker in a small Git checkout."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

CHECK = Path(__file__).with_name("check_determinism_hygiene.py").resolve()
SOURCE = "crates/demo/src/lib.rs"


class DeterminismHygiene(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.source = self.root / SOURCE
        self.source.parent.mkdir(parents=True)
        self.source.write_text("fn f() { std::fs::read_dir(dir); }", encoding="utf-8")
        self.baseline = self.root / "tools/determinism-baseline.json"
        self.baseline.parent.mkdir()
        self.review(1, "The caller sorts the filenames.")
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
        subprocess.run(["git", "add", SOURCE], cwd=self.root, check=True)

    def review(self, count, reason):
        record = {"dir-read": {SOURCE: [count, reason]}}
        self.baseline.write_text(json.dumps(record), encoding="utf-8")

    def check(self, *args, expected=0):
        result = subprocess.run(
            [sys.executable, "-B", str(CHECK), "--root", str(self.root), *args],
            text=True, capture_output=True, check=False,
        )
        self.assertEqual(result.returncode, expected, result.stderr)
        return result.stdout + result.stderr

    def test_clean(self):
        self.check()

    def test_new_site(self):
        self.source.write_text("fn f() { read_dir(a); read_dir(b); }", encoding="utf-8")
        self.assertIn("2 sites", self.check(expected=1))

    def test_removed_site(self):
        self.source.write_text("fn f() {}", encoding="utf-8")
        self.assertIn("0 sites", self.check(expected=1))

    def test_missing_entry(self):
        self.baseline.write_text("{}", encoding="utf-8")
        self.assertIn(SOURCE, self.check(expected=1))

    def test_empty_reason(self):
        for reason in ["", "   ", None]:
            self.review(1, reason)
            self.assertIn("no reason", self.check(expected=1))

    def test_rules_skip_tests_comments_and_strings(self):
        self.source.write_text('''
fn f(items: HashSet<String>) {
    for name in &items {}
    env::var("SOURCE_DATE_EPOCH");
    host.current_time();
    host.random_bytes(8);
    x.sin();
    let _ = "read_dir(foo)"; // process::id()
}
#[test]
fn another_test() { read_dir(dir); }
#[cfg(test)]
mod tests { fn f() { read_dir(dir); } }
''', encoding="utf-8")
        output = self.check("--list")
        for rule in ["hash-iter", "epoch-env", "clock", "random", "libm"]:
            self.assertIn(f": {rule}\n", output)
        self.assertNotIn(": dir-read\n", output)

    def test_write_retains_review_and_leaves_new_sites_unreviewed(self):
        self.source.write_text("fn f() { read_dir(a); x.sin(); }", encoding="utf-8")
        self.check("--write")
        output = self.check(expected=1)
        self.assertIn("libm", output)
        self.assertNotIn("dir-read", output)
