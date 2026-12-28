"""Unit tests for the strict workflow YAML reader (`scripts/workflow_yaml.py`)."""

from __future__ import annotations

import sys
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
    def setUp(self) -> None:
        self.workflow = workflow_yaml.loads((ROOT / ".github/workflows/publish.yml").read_text(encoding="utf-8"))

    def test_manual_runs_use_the_triggering_ref(self) -> None:
        inputs = self.workflow["on"]["workflow_dispatch"]["inputs"]
        self.assertEqual(set(inputs), {"pypi", "npm", "crates", "vscode", "dry-run"})
        self.assertEqual(inputs["dry-run"]["default"], "true")
        self.assertEqual(self.workflow["concurrency"]["group"], "publish-${{ github.ref }}")

    def test_each_checkout_uses_the_triggering_commit(self) -> None:
        for job, data in self.workflow["jobs"].items():
            for step in data["steps"]:
                if step.get("uses", "").startswith("actions/checkout@"):
                    with self.subTest(job=job):
                        self.assertNotIn("ref", step["with"])
                        self.assertEqual(step["with"]["persist-credentials"], "false")

    def test_verify_version_rejects_branches_before_checkout(self) -> None:
        steps = self.workflow["jobs"]["verify-version"]["steps"]
        self.assertEqual(steps[0].get("if"), "github.ref_type != 'tag'")
        self.assertEqual(steps[0]["run"].strip().splitlines()[-1], "exit 1")
        gate = next(step for step in steps if "--profile publish" in step.get("run", ""))
        self.assertEqual(gate["env"]["RELEASE_TAG"], "${{ github.ref_name }}")

    def test_only_a_real_publish_enters_the_pypi_environment(self) -> None:
        jobs = self.workflow["jobs"]
        self.assertEqual([name for name, job in jobs.items() if job.get("environment") == "pypi"], ["publish-pypi"])
        condition = jobs["publish-pypi"]["if"]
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
