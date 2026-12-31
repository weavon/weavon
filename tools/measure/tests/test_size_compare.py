import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path[:0] = [str(ROOT / "tools/measure"), str(ROOT / "tools"), str(ROOT / "scripts")]
import size_compare
import workflow_yaml

TOOL = ROOT / "tools/measure/size_compare.py"
TARGET = "x86_64-unknown-linux-gnu"

RELEASE = """name: Release
jobs:
  build:
    runs-on: ${{ matrix.runner }}
    env:
      TARGET: ${{ matrix.target }}
      ZOPFLI: "1"
    steps:
      - name: Install the Rust toolchain and target
        shell: bash
        run: |
          rustup target add "$TARGET"
      - name: Build the stripped binary
        shell: bash
        run: |
          echo "zopfli=$ZOPFLI"
          cargo build --locked --profile dist --target "$TARGET" -p weavon-cli --bin weavon
"""

CARGO_LINE = 'cargo build --locked --profile dist --target "$TARGET" -p weavon-cli --bin weavon'
RECIPE_LINE = 'python -B tools/measure/dist_build.py build --target "$TARGET"'

FAKE_CARGO = """#!/bin/sh
echo "$*" >> "$CARGO_LOG"
mkdir -p "target/$TARGET/dist"
head -c "$(cat size.txt)" /dev/zero > "target/$TARGET/dist/weavon"
"""


def workflow(name: str) -> dict:
    return workflow_yaml.loads((ROOT / ".github/workflows" / name).read_text(encoding="utf-8"))


class ReleaseBuild(unittest.TestCase):
    def test_the_build_has_the_steps_and_the_environment_of_the_release_job(self):
        env, script = size_compare.release_build(RELEASE, TARGET, "default")
        self.assertEqual(env, {"TARGET": TARGET, "ZOPFLI": "1"})
        self.assertEqual(
            script.splitlines(),
            ['rustup target add "$TARGET"', 'echo "zopfli=$ZOPFLI"', 'cargo build --locked --profile dist --target "$TARGET" -p weavon-cli --bin weavon'],
        )

    def test_a_feature_set_goes_on_the_dist_build_only(self):
        for line in (CARGO_LINE, RECIPE_LINE):
            with self.subTest(line=line):
                _, script = size_compare.release_build(RELEASE.replace(CARGO_LINE, line), TARGET, "next")
                self.assertIn(f"{line} --features next\n", script)
                self.assertEqual(script.count("--features"), 1)

    def test_a_workflow_with_two_dist_builds_has_no_place_for_a_feature_set(self):
        twice = RELEASE.replace("          cargo build", "          cargo build --profile dist\n          cargo build")
        with self.assertRaisesRegex(size_compare.CompareError, "2 dist builds"):
            size_compare.release_build(twice, TARGET, "next")

    def test_a_missing_step_is_an_error(self):
        with self.assertRaisesRegex(size_compare.CompareError, "no run step 'Build the stripped binary'"):
            size_compare.release_build(RELEASE.replace("Build the stripped binary", "Build"), TARGET, "default")

    def test_the_release_workflow_of_this_repository_has_one_dist_build(self):
        env, script = size_compare.release_build((ROOT / size_compare.RELEASE_WORKFLOW).read_text(encoding="utf-8"), TARGET, "next")
        self.assertEqual(env["TARGET"], TARGET)
        self.assertIn(f"{RECIPE_LINE} --features next\n", script)


class SizeWorkflow(unittest.TestCase):
    def test_it_runs_only_on_request_and_only_reads_the_repository(self):
        data = workflow("size.yml")
        self.assertEqual(set(data["on"]), {"workflow_dispatch"})
        self.assertEqual(data["permissions"], {"contents": "read"})
        checkout = data["jobs"]["measure"]["steps"][0]
        self.assertEqual(checkout["with"]["persist-credentials"], "false")

    def test_it_builds_each_target_on_the_runner_of_the_release(self):
        def matrix(name: str, job: str) -> list[dict]:
            return workflow(name)["jobs"][job]["strategy"]["matrix"]["include"]

        self.assertEqual(matrix("size.yml", "measure"), matrix("release.yml", "build"))
        budgets = json.loads((ROOT / "spec/size-budgets.json").read_text(encoding="utf-8"))
        self.assertEqual({entry["target"] for entry in matrix("size.yml", "measure")}, set(budgets["targets"]))


class Checkout:
    def __init__(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="weavon-size-compare-")
        self.root = Path(self._tmp.name) / "repo"
        self.bin = Path(self._tmp.name) / "bin"
        self.log = Path(self._tmp.name) / "cargo.log"
        self.bin.mkdir()
        for name, text in (("cargo", FAKE_CARGO), ("rustup", "#!/bin/sh\nexit 0\n")):
            (self.bin / name).write_text(text, encoding="utf-8")
            (self.bin / name).chmod(0o755)
        (self.root / ".github/workflows").mkdir(parents=True)
        (self.root / "crates/weavon-cli").mkdir(parents=True)
        (self.root / ".gitignore").write_text("target/\nout/\n", encoding="utf-8")
        (self.root / ".github/workflows/release.yml").write_text(RELEASE, encoding="utf-8")
        self.git("init", "--quiet", "--initial-branch", "work")

    def commit(self, size: int, features: str) -> str:
        (self.root / "size.txt").write_text(str(size), encoding="utf-8")
        (self.root / "crates/weavon-cli/Cargo.toml").write_text(f"[features]\n{features}", encoding="utf-8")
        self.git("add", "-A")
        self.git("-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "--quiet", "-m", f"size {size}")
        return self.git("rev-parse", "HEAD")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.root, check=True, capture_output=True, text=True).stdout.strip()

    def run(self, *args: str) -> subprocess.CompletedProcess:
        env = {k: v for k, v in os.environ.items() if k not in ("CARGO_TARGET_DIR", "GITHUB_WORKSPACE")}
        env.update(PATH=f"{self.bin}{os.pathsep}{env['PATH']}", CARGO_LOG=str(self.log))
        argv = [sys.executable, "-B", str(TOOL), "--root", str(self.root), "--target", TARGET, "--out", str(self.root / "out"), *args]
        return subprocess.run(argv, capture_output=True, text=True, env=env)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self._tmp.cleanup()


class Compare(unittest.TestCase):
    def test_both_commits_build_with_the_requested_feature_set_and_the_checkout_goes_back(self):
        with Checkout() as c:
            base_bytes, candidate_bytes = 1_000, 1_500
            base = c.commit(base_bytes, "next = []\n")
            candidate = c.commit(candidate_bytes, "next = []\n")
            result = c.run("--base", base, "--candidate", "work", "--features", "next")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(
                f"{TARGET}: base {base_bytes:,} B, candidate {candidate_bytes:,} B, "
                f"{candidate_bytes - base_bytes:+,} B",
                result.stdout,
            )
            record = json.loads((c.root / "out" / f"{TARGET}.json").read_text(encoding="utf-8"))
            self.assertEqual(record["base"], {"ref": base, "commit": base, "features": "next", "bytes": base_bytes})
            self.assertEqual(record["candidate"], {"ref": "work", "commit": candidate, "features": "next", "bytes": candidate_bytes})
            builds = c.log.read_text(encoding="utf-8").splitlines()
            self.assertEqual([b.endswith("--features next") for b in builds], [True, True])
            self.assertEqual(c.git("rev-parse", "--abbrev-ref", "HEAD"), "work")

    def test_a_commit_without_the_requested_feature_fails_loudly_and_the_checkout_goes_back(self):
        with Checkout() as c:
            base = c.commit(1_000, "")
            c.commit(1_500, "next = []\n")
            result = c.run("--base", base, "--candidate", "work", "--features", "next")
            self.assertEqual(result.returncode, 2, result.stdout)
            self.assertIn("does not declare feature 'next'", result.stderr)
            self.assertFalse((c.root / "out").exists())
            self.assertEqual(c.git("rev-parse", "--abbrev-ref", "HEAD"), "work")

    def test_a_failed_build_is_an_error_and_the_checkout_goes_back(self):
        with Checkout() as c:
            base = c.commit(1000, "")
            (c.root / ".github/workflows/release.yml").write_text(RELEASE.replace("cargo build", "false && cargo build"), encoding="utf-8")
            c.commit(1500, "")
            result = c.run("--base", base, "--candidate", "work")
            self.assertEqual(result.returncode, 2)
            self.assertIn("the release build of work", result.stderr)
            self.assertFalse((c.root / "out").exists())
            self.assertEqual(c.git("rev-parse", "--abbrev-ref", "HEAD"), "work")

    def test_a_checkout_with_changes_is_an_error(self):
        with Checkout() as c:
            base = c.commit(1000, "")
            (c.root / "size.txt").write_text("7", encoding="utf-8")
            result = c.run("--base", base, "--candidate", "work")
            self.assertEqual(result.returncode, 2)
            self.assertIn("has changes that a checkout would lose", result.stderr)
            self.assertEqual((c.root / "size.txt").read_text(encoding="utf-8"), "7")


if __name__ == "__main__":
    unittest.main()
