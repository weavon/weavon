"""Unit tests for the strict workflow YAML reader (`scripts/workflow_yaml.py`)."""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parent))
import workflow_yaml  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent


class WorkflowYamlTests(unittest.TestCase):
    def test_reads_mappings_sequences_scalars_and_block_scalars(self) -> None:
        text = (
            "name: CI\n"
            "on:\n"
            "  push:\n"
            "    branches: [main, 'release/*']\n"
            "  pull_request:\n"
            "env:\n"
            "  A: \"x: y\"  # a comment\n"
            "jobs:\n"
            "  check:\n"
            "    if: >-\n"
            "      a ||\n"
            "      b\n"
            "    steps:\n"
            "      - uses: actions/checkout@v4\n"
            "        with:\n"
            "          fetch-depth: 0\n"
            "      - name: Run\n"
            "        run: |\n"
            "          echo one  # kept\n"
            "\n"
            "            indented\n"
            "      - plain item\n"
        )
        data = workflow_yaml.loads(text)
        self.assertEqual(data["on"], {"push": {"branches": ["main", "release/*"]}, "pull_request": None})
        self.assertEqual(data["env"], {"A": "x: y"})
        job = data["jobs"]["check"]
        self.assertEqual(job["if"], "a || b")
        self.assertEqual(job["steps"][0], {"uses": "actions/checkout@v4", "with": {"fetch-depth": "0"}})
        self.assertEqual(job["steps"][1]["run"], "echo one  # kept\n\n  indented\n")
        self.assertEqual(job["steps"][2], "plain item")

    def test_sequence_at_the_indentation_of_its_key(self) -> None:
        self.assertEqual(workflow_yaml.loads("a:\n- 1\n- 2\nb: c\n"), {"a": ["1", "2"], "b": "c"})

    def test_refuses_each_unsupported_form(self) -> None:
        for text in (
            "a: &x 1\n",
            "a: *x\n",
            "a: !tag 1\n",
            "a: {b: 1}\n",
            "a: [b, [c]]\n",
            "a: 'open\n",
            "a: 1\na: 2\n",
            "a: b: c\n",
            "a:\n\t- b\n",
            "a: 1\n---\nb: 2\n",
            "  a: 1\n",
        ):
            with self.subTest(text=text):
                with self.assertRaises(workflow_yaml.WorkflowYamlError):
                    workflow_yaml.loads(text)

    def test_reads_each_workflow_of_the_repository(self) -> None:
        for path in sorted((ROOT / ".github/workflows").glob("*.yml")):
            if path.name.startswith("._"):
                continue
            with self.subTest(workflow=path.name):
                data = workflow_yaml.loads(path.read_text(encoding="utf-8"))
                self.assertIn("jobs", data)


class PublishManualRunTests(unittest.TestCase):
    """A manual run of publish.yml from main checks a tag with the gate files of main."""

    STEP = "Use the gate files of the workflow commit"
    TAG_JOBS = ("verify-version", "build-python-wheels", "build-python-wheels-linux", "check-python-dist")

    def setUp(self) -> None:
        self.workflow = workflow_yaml.loads((ROOT / ".github/workflows/publish.yml").read_text(encoding="utf-8"))

    def test_each_python_job_takes_the_gate_files_right_after_the_checkout(self) -> None:
        jobs = self.workflow["jobs"]
        for job in self.TAG_JOBS:
            with self.subTest(job=job):
                checkout, step = jobs[job]["steps"][:2]
                self.assertTrue(checkout["uses"].startswith("actions/checkout@"))
                self.assertEqual(step.get("name"), self.STEP)
                self.assertEqual(step["if"], "github.event_name == 'workflow_dispatch'")
                self.assertEqual(step, jobs["verify-version"]["steps"][1])

    def test_the_step_changes_only_the_gate_files(self) -> None:
        step = next((s for s in self.workflow["jobs"]["verify-version"]["steps"] if s.get("name") == self.STEP), None)
        self.assertIsNotNone(step, f"publish.yml has no step {self.STEP!r}")
        gate_files = self.workflow["env"]["GATE_FILES"].split()
        self.assertEqual([name for name in gate_files if not (ROOT / name).is_file()], [])
        new_file = "spec/api-baseline.toml"
        required = {
            ".github/workflows/ci.yml", ".github/workflows/recipes.yml",
            "scripts/gate.py", "scripts/test_gate.py",
            "tools/measure/dist_build.py", "tools/measure/tests/test_dist_build.py",
            "tools/verify_versions.py", "tools/test_verify_versions.py",
            "tools/same_behaviour/api_breaks.py", "tools/same_behaviour/test_api_breaks.py",
            "tools/same_behaviour/part_api.py", "tools/same_behaviour/test_api.py",
            new_file, "spec/api-approvals.toml", "docs/CONTRIBUTING.md",
        }
        self.assertFalse(required - set(gate_files))
        self.assertNotIn(".github/workflows/publish.yml", gate_files)
        self.assertNotIn(".github/workflows/release.yml", gate_files)
        base = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        base |= {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}

        def git(folder: Path, *args: str) -> str:
            command = ["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *args]
            return subprocess.run(command, cwd=folder, env=base, check=True, capture_output=True, text=True).stdout.strip()

        # On Windows a plain "bash" can start WSL, so take the bash of Git for Windows.
        bash = "bash" if os.name == "posix" else str(Path(git(ROOT, "--exec-path")).parents[2] / "bin" / "bash.exe")
        with tempfile.TemporaryDirectory(prefix="weavon-publish-") as tmp:
            origin = Path(tmp) / "origin"
            origin.mkdir()
            git(origin, "init", "--quiet", "--initial-branch=main")
            for text in ("tag", "main"):
                for name in (*gate_files, "crates/lib.rs", "Cargo.lock"):
                    if text == "tag" and name == new_file:
                        continue
                    (origin / name).parent.mkdir(parents=True, exist_ok=True)
                    (origin / name).write_text(text, encoding="utf-8")
                git(origin, "add", ".")
                git(origin, "commit", "--quiet", "-m", text)
                if text == "tag":
                    git(origin, "tag", "vX.Y.Z")
            tag, main = git(origin, "rev-parse", "vX.Y.Z"), git(origin, "rev-parse", "main")
            # Git reads GIT_TEST_ASSUME_DIFFERENT_OWNER as a checkout of another user, as in the manylinux container.
            for name, clone, commit, extra, changed in (
                ("shallow", ["--depth=1"], main, {}, gate_files),
                ("other-owner", [], main, {"GIT_TEST_ASSUME_DIFFERENT_OWNER": "1"}, gate_files),
                ("run-on-the-tag", ["--depth=1"], tag, {}, []),
            ):
                with self.subTest(checkout=name):
                    checkout = Path(tmp) / name
                    git(Path(tmp), "clone", "--quiet", *clone, "--branch=vX.Y.Z", origin.as_uri(), str(checkout))
                    env = base | step["env"] | extra | {"GITHUB_SHA": commit, "GATE_FILES": " ".join(gate_files)}
                    for _ in range(2):
                        run = subprocess.run([bash, "-e", "-c", step["run"]], cwd=checkout, env=env, capture_output=True, text=True)
                        self.assertEqual(run.returncode, 0, run.stderr)
                    self.assertEqual(git(checkout, "rev-parse", "HEAD"), tag)
                    self.assertEqual((checkout / new_file).exists(), commit == main)
                    self.assertEqual(sorted(git(checkout, "diff", "--name-only", "HEAD").split()), sorted(changed))
                    for path in changed:
                        self.assertEqual((checkout / path).read_text(encoding="utf-8"), "main")

    def test_only_a_real_publish_enters_the_pypi_environment(self) -> None:
        condition = self.workflow["jobs"]["publish-pypi"]["if"]
        for old, new in (("dry-run", "dry_run"), ("&&", " and "), ("||", " or "), ("!", " not ")):
            condition = condition.replace(old, new)

        def runs(event: str, **inputs: bool) -> bool:
            names = {
                "github": SimpleNamespace(event_name=event, ref_type="tag", ref_name="vX.Y.Z"),
                "inputs": SimpleNamespace(**{"pypi": False, "dry_run": False} | inputs),
                "vars": SimpleNamespace(PUBLISH_PYPI="true"),
                "contains": lambda text, part: part in text,
            }
            return bool(eval(condition, {"__builtins__": {}}, names))

        self.assertFalse(runs("workflow_dispatch", pypi=True, dry_run=True))
        self.assertTrue(runs("workflow_dispatch", pypi=True))
        self.assertFalse(runs("workflow_dispatch"))
        self.assertTrue(runs("push"))


if __name__ == "__main__":
    unittest.main()
