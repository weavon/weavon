#!/usr/bin/env python3
"""Offline tests of tools/bench/speed_probe.py with fake weavon, Pandoc and hyperfine programs.

`testdata/speed/hyperfine-2.0.0-export.json` is a handwritten file in the export format of
hyperfine 2.0.0. Its values are invented and come from no real run.
"""

from __future__ import annotations

import contextlib
import copy
import io
import json
import os
import pathlib
import shlex
import subprocess
import sys
import tempfile
import textwrap
import unittest
from unittest import mock

BENCH_DIR = pathlib.Path(__file__).resolve().parent
ROOT = BENCH_DIR.parents[1]
TESTDATA = BENCH_DIR / "testdata" / "speed"
if str(BENCH_DIR) not in sys.path:
    sys.path.insert(0, str(BENCH_DIR))

import speed_probe  # noqa: E402
import verify_results  # noqa: E402

FAKE_TOOL = textwrap.dedent(
    """
    import hashlib, json, os, pathlib, sys

    role, args = sys.argv[1], sys.argv[2:]
    mode = os.environ.get("FAKE_MODE", "")
    if args == ["--version"]:
        hyperfine = "hyperfine 1.19.0" if mode == "old-hyperfine" else "hyperfine 2.0.0"
        text = {"weavon": "weavon test build", "pandoc": "pandoc test build", "hyperfine": hyperfine}.get(role, role)
        if role == "weavon" and mode == "unstable":
            counter = pathlib.Path(os.environ["FAKE_COUNTER"])
            calls = int(counter.read_text()) + 1 if counter.exists() else 1
            counter.write_text(str(calls))
            text += f" build {calls}"
        print(text)
        sys.exit(0)
    if role == "empty":
        sys.exit(0)
    if role == "hyperfine":
        runs = int(args[args.index("--runs") + 1])
        names = [args[i + 1] for i, a in enumerate(args) if a == "--command-name"]
        with open(os.environ["FAKE_LOG"], "a", encoding="utf-8") as log:
            log.write(json.dumps({"names": names, "commands": args[-len(names):]}) + "\\n")
        results = []
        for name, command in zip(names, args[-len(names):]):
            count = runs - 1 if mode == "drop" and name == "weavon" else runs
            base = 0.0031 if name == "weavon" else 0.0011
            runs_list = [{"time_wall_clock": {"value": base + i * 1e-5, "unit": "second"}, "exit_code": 0} for i in range(count)]
            results.append({"command": command, "name": name, "measurements": runs_list})
        export = {"schema_version": 2, "primary_metric": "time_wall_clock", "results": results}
        pathlib.Path(args[args.index("--export-json") + 1]).write_text(json.dumps(export))
        sys.exit(0)
    body = [a for a in args if a != "--compat=pandoc-3.14"]
    text = hashlib.sha256(pathlib.Path(body[-1]).read_bytes()).hexdigest() + " " + " ".join(body[:-1])
    if role == "weavon" and mode == "mismatch":
        text += " changed"
    sys.stdout.write(text)
    """
)


def _commit_on_main() -> str:
    return subprocess.run(
        ["git", "-C", str(ROOT), "merge-base", "HEAD", verify_results.MAIN_REF],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()


class ProbeRunTests(unittest.TestCase):
    """Run `speed_probe.py run` end to end against fake programs."""

    @classmethod
    def setUpClass(cls) -> None:
        cls._tmp = tempfile.TemporaryDirectory(prefix="speed-probe-test-")
        cls.tmp = pathlib.Path(cls._tmp.name)
        fake = cls.tmp / "fake_tool.py"
        fake.write_text(FAKE_TOOL, encoding="utf-8")
        cls.bins = {}
        for role in ("weavon", "pandoc", "hyperfine", "empty"):
            path = cls.tmp / "bin" / (role + (".cmd" if os.name == "nt" else ""))
            path.parent.mkdir(exist_ok=True)
            if os.name == "nt":
                path.write_text(f'@"{sys.executable}" -I "{fake}" {role} %*\r\n', encoding="utf-8")
            else:
                path.write_text(f'#!/bin/sh\nexec "{sys.executable}" -I "{fake}" {role} "$@"\n', encoding="utf-8")
            path.chmod(0o755)
            cls.bins[role] = path
        cls.good_out = cls.tmp / "good.json"
        cls.good_code, cls.good_err = cls.run_probe(cls.good_out, cls.tmp / "good.log")

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmp.cleanup()

    @classmethod
    def fake_env(cls, mode: str, log: pathlib.Path) -> dict[str, str]:
        return {"FAKE_MODE": mode, "FAKE_LOG": str(log), "FAKE_COUNTER": str(cls.tmp / f"counter-{mode}")}

    @classmethod
    def run_probe(cls, out: pathlib.Path, log: pathlib.Path, mode: str = "") -> tuple[int, str]:
        argv = [
            "run",
            "--weavon", str(cls.bins["weavon"]),
            "--pandoc", str(cls.bins["pandoc"]),
            "--hyperfine", str(cls.bins["hyperfine"]),
            "--empty-program", str(cls.bins["empty"]),
            "--out", str(out),
            "--runs", "1",
            "--warmup", "0",
            "--start-runs", "4",
            "--start-warmup", "1",
            "--start-blocks", "2",
            "--max-load", "1e9",
        ]
        stderr = io.StringIO()
        with mock.patch.dict(os.environ, cls.fake_env(mode, log)), contextlib.redirect_stderr(stderr):
            code = speed_probe.main(argv)
        return code, stderr.getvalue()

    def good_result(self) -> dict:
        self.assertEqual(self.good_code, 0, self.good_err)
        return json.loads(self.good_out.read_text(encoding="utf-8"))

    def test_result_has_12_workloads_start_above_empty_and_passes_the_verifier(self) -> None:
        data = self.good_result()
        self.assertEqual([w["id"] for w in data["workloads"]], list(speed_probe.WORKLOAD_IDS))
        start = data["probe"]["start"]
        self.assertEqual(len(start["weavon"]["samples_ms"]), 4)
        self.assertEqual(len(start["empty"]["samples_ms"]), 4)
        self.assertAlmostEqual(start["weavon"]["median_ms"], 3.105)
        self.assertAlmostEqual(start["empty"]["median_ms"], 1.105)
        self.assertAlmostEqual(start["above_empty_ms"]["median"], 2.0)
        self.assertFalse(start["meets_target"])
        self.assertEqual(data["probe"]["speed"]["workloads"], 12)
        self.assertEqual(len(data["probe"]["output_checks"]), 24)

        data["weavon"]["commit"] = _commit_on_main()
        data["weavon"]["short_commit"] = data["weavon"]["commit"][:7]
        self.assertEqual(verify_results.validate_result(data, root=ROOT), [])

    def test_start_blocks_alternate_the_order_and_quote_each_argument(self) -> None:
        self.good_result()
        calls = [json.loads(line) for line in (self.tmp / "good.log").read_text(encoding="utf-8").splitlines()]
        self.assertEqual([c["names"] for c in calls], [["weavon", "empty"], ["empty", "weavon"]])
        self.assertEqual(shlex.split(calls[0]["commands"][0]), [str(self.bins["weavon"].resolve()), "--version"])

    def test_a_dropped_start_sample_writes_no_result(self) -> None:
        out = self.tmp / "drop.json"
        code, err = self.run_probe(out, self.tmp / "drop.log", "drop")
        self.assertEqual(code, 1)
        runs_per_block = 2
        self.assertIn(f"hyperfine dropped 1 of {runs_per_block} samples of 'weavon'", err)
        self.assertFalse(out.exists())

    def test_another_hyperfine_version_writes_no_result(self) -> None:
        out = self.tmp / "old.json"
        code, err = self.run_probe(out, self.tmp / "old.log", "old-hyperfine")
        self.assertEqual(code, 1)
        self.assertIn("reports 'hyperfine 1.19.0', but this tool reads only the files of hyperfine 2.0.0", err)
        self.assertFalse(out.exists())

    def test_an_output_that_differs_from_pandoc_writes_no_result(self) -> None:
        out = self.tmp / "mismatch.json"
        code, err = self.run_probe(out, self.tmp / "mismatch.log", "mismatch")
        self.assertEqual(code, 1)
        self.assertIn("Output mismatch on cm-json", err)
        self.assertFalse(out.exists())

    def test_an_output_that_changes_between_runs_raises(self) -> None:
        workloads = self.good_result()["workloads"][:1]
        binaries = {"weavon": self.bins["weavon"], "pandoc": self.bins["pandoc"]}
        env = {**os.environ, **self.fake_env("unstable", self.tmp / "unstable.log")}
        with self.assertRaisesRegex(speed_probe.ProbeError, "the output of weavon on cold-start changed between runs"):
            speed_probe.recheck_outputs(workloads, binaries, root=ROOT, env=env, timeout=30.0)

    def test_the_start_target_compares_the_medians_before_rounding(self) -> None:
        method = speed_probe.StartMethod(warmup=1, runs=4, blocks=2)
        above_target = {"weavon": [7.00012, 7.00012, 7.00024, 7.00024], "empty": [5.00008, 5.00008, 5.00025, 5.00025]}
        below_target = {"weavon": [7.0] * 4, "empty": [5.00004] * 4}
        for samples, meets in ((above_target, False), (below_target, True)):
            with self.subTest(samples=samples):
                data = self.good_result()
                start = speed_probe.start_summary(samples, method)
                self.assertEqual(start["meets_target"], meets)
                data["probe"]["start"] = start
                self.assertEqual(speed_probe.validate_probe(data), [])
                start["meets_target"] = not meets
                self.assertTrue(any("meets_target" in e for e in speed_probe.validate_probe(data)))

    def test_the_start_difference_rounds_the_exact_difference_of_the_medians(self) -> None:
        method = speed_probe.StartMethod(warmup=1, runs=4, blocks=2)
        for weavon, empty, difference, meets in ((7.00006, 5.00014, 1.9999, True), (7.00014, 5.00006, 2.0001, False)):
            with self.subTest(weavon=weavon, empty=empty):
                start = speed_probe.start_summary({"weavon": [weavon] * 4, "empty": [empty] * 4}, method)
                self.assertEqual((start["above_empty_ms"]["median"], start["meets_target"]), (difference, meets))

    def test_the_verifier_rejects_planted_faults_in_the_probe_section(self) -> None:
        good = self.good_result()
        self.assertEqual(speed_probe.validate_probe(good), [])

        def fault(edit) -> list[str]:
            data = copy.deepcopy(good)
            edit(data)
            return speed_probe.validate_probe(data)

        cases = {
            "median": (lambda d: d["probe"]["start"]["weavon"].update(median_ms=1.0), "weavon.median_ms"),
            "dropped": (lambda d: d["probe"]["start"]["empty"]["samples_ms"].pop(), "3 samples, method has 4 runs"),
            "above": (lambda d: d["probe"]["start"]["above_empty_ms"].update(median=1.5), "above_empty_ms"),
            "target": (lambda d: d["probe"]["start"].update(meets_target=True), "meets_target"),
            "ratio": (lambda d: d["probe"]["speed"].update(median_speedup=40.0), "median_speedup"),
            "workload": (lambda d: d["workloads"].pop(), f"the probe needs the {len(speed_probe.WORKLOAD_IDS)} workloads"),
            "check": (lambda d: d["probe"]["output_checks"].pop(), "no second run of pandoc on docx-json"),
            "changed": (
                lambda d: d["probe"]["output_checks"][0].update(output_sha256="0" * 64),
                "differs between runs",
            ),
        }
        for name, (edit, expected) in cases.items():
            with self.subTest(fault=name):
                errors = fault(edit)
                self.assertTrue(any(expected in e for e in errors), errors)


class HyperfineTests(unittest.TestCase):
    def test_argv_names_each_command_and_round_trips_paths_with_spaces_and_backslashes(self) -> None:
        weavon = [r"C:\Program Files\weavon.exe", "--version"]
        argv = speed_probe.hyperfine_argv(
            pathlib.Path("hyperfine"),
            [("weavon", weavon), ("empty", ["/tmp/a b/empty"])],
            warmup=20,
            runs=20,
            export=pathlib.Path("out.json"),
        )
        self.assertEqual(argv[:4], ["hyperfine", "--shell=none", "--metrics", "time_wall_clock"])
        self.assertEqual(argv[argv.index("--warmup") + 1], "20")
        self.assertEqual(argv[argv.index("--runs") + 1], "20")
        self.assertEqual([argv[i + 1] for i, a in enumerate(argv) if a == "--command-name"], ["weavon", "empty"])
        self.assertEqual(shlex.split(argv[-2]), weavon)
        self.assertEqual(shlex.split(argv[-1]), ["/tmp/a b/empty"])

    def test_the_2_0_0_export_gives_wall_samples_in_milliseconds(self) -> None:
        doc = json.loads((TESTDATA / "hyperfine-2.0.0-export.json").read_text(encoding="utf-8"))
        samples = speed_probe.parse_hyperfine_export(doc, ["weavon", "empty"], 3)
        self.assertEqual({k: [round(v, 6) for v in vs] for k, vs in samples.items()}, {
            "weavon": [3.1, 3.3, 3.2],
            "empty": [1.1, 1.2, 1.0],
        })

    def test_an_export_with_another_schema_or_a_dropped_or_failed_run_raises(self) -> None:
        good = json.loads((TESTDATA / "hyperfine-2.0.0-export.json").read_text(encoding="utf-8"))
        runs = 3
        cases = {
            "schema 1": (lambda d: d.update(schema_version=1), "schema_version 1"),
            "v1 export": (lambda d: d.pop("schema_version"), "schema_version None"),
            "dropped": (lambda d: d["results"][0]["measurements"].pop(), f"hyperfine dropped 1 of {runs} samples of 'weavon'"),
            "failed": (lambda d: d["results"][1]["measurements"][2].update(exit_code=1), r"'empty' did not exit with code 0 \(exit code 1\)"),
            "signal": (lambda d: d["results"][0]["measurements"][0].update(exit_code=None), r"did not exit with code 0 \(exit code None\)"),
            "unit": (lambda d: d["results"][0]["measurements"][1]["time_wall_clock"].update(unit="ms"), "no wall-clock time"),
            "missing": (lambda d: d["results"].pop(), "no result for 'empty'"),
        }
        for name, (edit, message) in cases.items():
            doc = copy.deepcopy(good)
            edit(doc)
            with self.subTest(case=name):
                with self.assertRaisesRegex(speed_probe.ProbeError, message):
                    speed_probe.parse_hyperfine_export(doc, ["weavon", "empty"], runs)

    def test_start_method_needs_runs_divisible_by_blocks(self) -> None:
        self.assertEqual(speed_probe.StartMethod().runs_per_block, 20)
        with self.assertRaises(ValueError):
            speed_probe.StartMethod(runs=200, blocks=7)


class CommandTests(unittest.TestCase):
    def test_actual_argv_restores_the_binary_and_the_input_path(self) -> None:
        argv = speed_probe.actual_argv(
            ["weavon", "--compat=pandoc-3.14", "-f", "markdown", "benchmarks/inputs/suite-1m.md"],
            pathlib.Path("/bin/weavon"),
            pathlib.Path("/src"),
            "benchmarks/inputs/suite-1m.md",
        )
        self.assertEqual(
            argv,
            ["/bin/weavon", "--compat=pandoc-3.14", "-f", "markdown", str(pathlib.Path("/src/benchmarks/inputs/suite-1m.md"))],
        )

    def test_empty_program_argv(self) -> None:
        self.assertEqual(
            speed_probe.empty_build_argv("cc", pathlib.Path("e.c"), pathlib.Path("e")),
            ["cc", "-O2", "-o", "e", "e.c"],
        )


def _workload(wl_id: str, speedup: float) -> dict:
    return {
        "id": wl_id,
        "suite": "cold-start" if wl_id == "cold-start" else "conversion",
        "comparison": {"speedup_median": speedup},
    }


class SpeedSummaryTests(unittest.TestCase):
    def test_median_of_the_12_speedups(self) -> None:
        speedups = [13.3, 60.0, 50.0, 2.0, 40.0, 30.0, 70.0, 20.0, 10.0, 45.0, 35.0, 55.0]
        workloads = [_workload(wl_id, s) for wl_id, s in zip(speed_probe.WORKLOAD_IDS, speedups)]
        summary = speed_probe.speed_summary(workloads)
        self.assertEqual(summary["workloads"], 12)
        self.assertEqual(summary["median_speedup"], 37.5)
        self.assertEqual(summary["lowest"], {"workload": "json-json", "speedup": 2.0})

    def test_fewer_than_12_workloads_raise(self) -> None:
        workloads = [_workload(wl_id, 10.0) for wl_id in speed_probe.WORKLOAD_IDS[:11]]
        with self.assertRaisesRegex(speed_probe.ProbeError, f"the probe needs the {len(speed_probe.WORKLOAD_IDS)} workloads"):
            speed_probe.speed_summary(workloads)


if __name__ == "__main__":
    unittest.main()
