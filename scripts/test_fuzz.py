from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import workflow_yaml  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts/fuzz.sh"
TABLE = ROOT / "scripts/fuzz-max-len.tsv"
WORKFLOW = ROOT / ".github/workflows/fuzz.yml"

FAKE_CARGO = '#!/bin/sh\necho "cargo $*" >> "$FUZZ_TEST_LOG"\n'
FAKE_RUSTC = '#!/bin/sh\necho "rustc $*" >> "$FUZZ_TEST_LOG"\necho "host: test-triple"\n'
FAKE_TARGET = '#!/bin/sh\necho "target $*" >> "$FUZZ_TEST_LOG"\nexit "${FUZZ_TEST_EXIT:-0}"\n'


def read_table() -> dict[str, int]:
    rows = [line.split("\t") for line in TABLE.read_text(encoding="utf-8").splitlines() if line]
    return {target: int(length) for target, length in rows}


def largest_seed(crate: str, target: str) -> int:
    seeds = (ROOT / "crates" / crate / "fuzz/seeds" / target).iterdir()
    return max(seed.stat().st_size for seed in seeds if not seed.name.startswith("._"))


def expected_max_len(seed_size: int) -> int:
    length = 4096
    while length < 4 * seed_size:
        length *= 2
    return length


def workflow_matrix() -> list[dict[str, str]]:
    document = workflow_yaml.loads(WORKFLOW.read_text(encoding="utf-8"))
    return document["jobs"]["fuzz"]["strategy"]["matrix"]["include"]


class FuzzScriptTests(unittest.TestCase):
    def run_script(self, target: str, toolchain: str | None = None, exit_code: int = 0) -> tuple[subprocess.CompletedProcess, list[str]]:
        with tempfile.TemporaryDirectory(prefix="weavon-fuzz-test-") as tmp:
            base = Path(tmp)
            bin_dir = base / "bin"
            crate = base / "crate"
            binary = crate / "fuzz/target/test-triple/release" / target
            seeds = crate / "fuzz/seeds" / target
            for folder in (bin_dir, binary.parent, seeds):
                folder.mkdir(parents=True)
            (seeds / "a.bin").write_bytes(b"a")
            for path, text in ((bin_dir / "cargo", FAKE_CARGO), (bin_dir / "rustc", FAKE_RUSTC), (binary, FAKE_TARGET)):
                path.write_text(text, encoding="utf-8")
                path.chmod(0o755)
            log = base / "log"
            env = {key: value for key, value in os.environ.items() if key != "FUZZ_TOOLCHAIN"}
            env.update(PATH=f"{bin_dir}{os.pathsep}{env['PATH']}", FUZZ_TEST_LOG=str(log), FUZZ_TEST_EXIT=str(exit_code))
            if toolchain is not None:
                env["FUZZ_TOOLCHAIN"] = toolchain
            run = subprocess.run(["sh", str(SCRIPT), str(crate), target, "5"], env=env, capture_output=True, text=True)
            calls = log.read_text(encoding="utf-8").splitlines() if log.exists() else []
        return run, calls

    def test_the_named_toolchain_builds_and_reports_the_host(self) -> None:
        run, calls = self.run_script("pdf_read", toolchain="nightly-2026-11-08")
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("cargo +nightly-2026-11-08 fuzz build pdf_read", calls)
        self.assertIn("rustc +nightly-2026-11-08 -vV", calls)

    def test_the_default_toolchain_is_nightly(self) -> None:
        run, calls = self.run_script("pdf_read")
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("cargo +nightly fuzz build pdf_read", calls)

    def test_a_crash_of_the_target_is_the_exit_code_of_the_script(self) -> None:
        run, _ = self.run_script("pdf_read", exit_code=77)
        self.assertEqual(run.returncode, 77)

    def test_the_length_limit_comes_from_the_table(self) -> None:
        _, calls = self.run_script("docx_read")
        target_call = next(call for call in calls if call.startswith("target "))
        self.assertIn(f"-max_len={read_table()['docx_read']} ", target_call + " ")

    def test_a_target_without_a_row_gets_no_length_limit(self) -> None:
        _, calls = self.run_script("json_read")
        target_call = next(call for call in calls if call.startswith("target "))
        self.assertNotIn("-max_len", target_call)


class FuzzWorkflowTests(unittest.TestCase):
    def test_the_workflow_runs_the_script_with_the_pinned_toolchain(self) -> None:
        document = workflow_yaml.loads(WORKFLOW.read_text(encoding="utf-8"))
        self.assertRegex(document["env"]["FUZZ_TOOLCHAIN"], r"^nightly-\d{4}-\d{2}-\d{2}$")
        steps = document["jobs"]["fuzz"]["steps"]
        fuzz = next(step for step in steps if step.get("name", "").startswith("Fuzz "))
        self.assertIn("scripts/fuzz.sh", fuzz["run"])
        self.assertNotIn("fuzz run", fuzz["run"])

    def test_each_target_of_the_matrix_has_one_row_in_the_table_and_the_table_has_no_other_row(self) -> None:
        targets = [entry["target"] for entry in workflow_matrix()]
        self.assertEqual(sorted(targets), sorted(read_table()))
        self.assertEqual(len(targets), len(set(targets)))

    def test_each_limit_is_four_times_the_largest_seed_rounded_up_to_a_power_of_two(self) -> None:
        table = read_table()
        for entry in workflow_matrix():
            target = entry["target"]
            size = largest_seed(entry["crate"], target)
            self.assertGreaterEqual(table[target], size, f"{target} has a seed that the limit cuts")
            self.assertEqual(
                table[target],
                expected_max_len(size),
                f"scripts/fuzz-max-len.tsv gives {table[target]} for {target}, and its largest seed has {size} bytes",
            )


if __name__ == "__main__":
    unittest.main()
