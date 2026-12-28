#!/usr/bin/env python3
"""Unit tests for tools/timing_tests.py that need no cargo run."""

from __future__ import annotations

import contextlib
import io
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import timing_tests  # noqa: E402

GUARD = 'if std::env::var_os("WEAVON_TIMING").is_some() {'
SOURCE = f"""
fn assert_within(start: std::time::Instant) {{
    {GUARD}
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }}
}}

#[test]
fn uses_the_helper() {{
    assert_within(std::time::Instant::now());
}}

#[test]
fn direct() {{
    let start = std::time::Instant::now();
    {GUARD}
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }}
}}

#[test]
fn unrelated() {{
    assert_eq!(1, 1);
}}
"""


MANIFEST = '[package]\nname = "weavon-demo"\n'
RELEASE = '[package.metadata.timing]\nprofile = "release"\n'
PASSED = "test direct ... ok\ntest uses_the_helper ... ok\n"
FAILED = """test direct ... FAILED
test uses_the_helper ... ok

failures:

---- direct stdout ----
the demo was late in the first attempt

failures:
    direct

test result: FAILED. 1 passed; 1 failed
"""


def write_demo(root: Path, manifest: str) -> None:
    (root / "crates/demo/src").mkdir(parents=True)
    (root / "crates/demo/Cargo.toml").write_text(manifest, encoding="utf-8")
    (root / "crates/demo/src/lib.rs").write_text(SOURCE, encoding="utf-8")


def run_demo(manifest: str, *outputs: str) -> tuple[int, str, list[list[str]]]:
    commands: list[list[str]] = []
    results = iter(outputs)

    def cargo(argv: list[str], **_: object) -> subprocess.CompletedProcess[str]:
        commands.append(argv)
        output = next(results)
        return subprocess.CompletedProcess(argv, 101 if "FAILED" in output else 0, output, "")

    stdout = io.StringIO()
    with tempfile.TemporaryDirectory() as tmp:
        write_demo(Path(tmp), manifest)
        with (
            mock.patch.object(timing_tests.subprocess, "run", cargo),
            contextlib.redirect_stdout(stdout),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            code = timing_tests.main(["--root", tmp])
    return code, stdout.getvalue(), commands


class GuardedTestsTest(unittest.TestCase):
    def test_a_test_that_calls_a_guarded_helper_is_a_guarded_test(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_demo(root, MANIFEST)
            packages = timing_tests.guarded_tests(root)
        self.assertEqual(list(packages), ["weavon-demo"])
        self.assertEqual(packages["weavon-demo"].tests, {"uses_the_helper", "direct"})


class RunTest(unittest.TestCase):
    def test_each_attempt_uses_the_profile_that_the_package_names(self) -> None:
        for manifest, profile in ((MANIFEST, "test"), (MANIFEST + RELEASE, "release")):
            code, _, commands = run_demo(manifest, FAILED, PASSED)
            self.assertEqual(code, 0)
            self.assertEqual(len(commands), 2)
            for argv in commands:
                cargo_options = argv[: argv.index("--")]
                self.assertEqual(cargo_options[cargo_options.index("--profile") + 1], profile)

    def test_a_failed_test_prints_the_message_of_its_last_attempt(self) -> None:
        code, output, _ = run_demo(MANIFEST, FAILED, FAILED, FAILED.replace("first", "last"))
        self.assertEqual(code, 1)
        self.assertIn("FAIL weavon-demo: direct: failed", output)
        self.assertIn("the demo was late in the last attempt", output)
        self.assertNotIn("the demo was late in the first attempt", output)

    def test_only_the_named_packages_leave_the_test_profile(self) -> None:
        packages = [timing_tests.read_package(p.parent) for p in timing_tests.ROOT.glob("crates/*/Cargo.toml")]
        self.assertEqual(
            {p.name: p.profile for p in packages if p.profile != "test"},
            {"weavon-c": "release", "weavon-latex-reader": "release"},
        )

    def test_a_failed_test_does_not_stop_the_other_test_programs(self) -> None:
        _, _, commands = run_demo(MANIFEST, FAILED, PASSED)
        self.assertIn("--no-fail-fast", commands[0][: commands[0].index("--")])


if __name__ == "__main__":
    unittest.main()
