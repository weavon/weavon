#!/usr/bin/env python3
"""Offline tests of tools/bench/speed_profile.py with handwritten samply files and a fake samply program.

`testdata/speed/samply-0.13.1-profile.json` and its `.syms.json` symbol file are handwritten in the
formats of samply 0.13.1. Their values are invented and come from no real run.
"""

from __future__ import annotations

import collections
import contextlib
import copy
import io
import json
import os
import pathlib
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
import speed_profile  # noqa: E402
import verify_results  # noqa: E402

FAKE_SAMPLY = textwrap.dedent(
    """
    import gzip, json, os, pathlib, sys

    args = sys.argv[1:]
    if args == ["--version"]:
        print(os.environ.get("FAKE_SAMPLY_VERSION", "samply 0.13.1"))
        sys.exit(0)
    testdata = pathlib.Path(os.environ["FAKE_TESTDATA"])
    with open(os.environ["FAKE_LOG"], "a", encoding="utf-8") as log:
        log.write(json.dumps(args) + "\\n")
    out = pathlib.Path(args[args.index("--output") + 1])
    out.write_bytes(gzip.compress((testdata / "samply-0.13.1-profile.json").read_bytes()))
    out.with_suffix(".syms.json").write_bytes((testdata / "samply-0.13.1-profile.syms.json").read_bytes())
    """
)

EXPECTED_COUNTS = collections.Counter(
    {"weavon_markdown::parse_block": 4, "weavon::main": 2, "__write": 1, "0x3000": 1}
)


def _fixture(name: str) -> dict:
    return json.loads((TESTDATA / name).read_text(encoding="utf-8"))


def _workload(wl_id: str, speedup: float) -> dict:
    if wl_id == "cold-start":
        return {
            "id": wl_id,
            "suite": "cold-start",
            "input": None,
            "comparison": {"speedup_median": speedup},
            "tools": {"weavon": {"command": ["weavon", "--compat=pandoc-3.15", "--version"]}},
        }
    path = f"benchmarks/inputs/{wl_id}.txt"
    return {
        "id": wl_id,
        "suite": "conversion",
        "input": {"path": path},
        "comparison": {"speedup_median": speedup},
        "tools": {"weavon": {"command": ["weavon", "--compat=pandoc-3.15", "-t", "html", path]}},
    }


def _timing_result() -> dict:
    speedups = [13.3, 60.0, 50.0, 2.0, 40.0, 30.0, 70.0, 20.0, 10.0, 45.0, 35.0, 55.0]
    return {
        "platform_id": "linux-x86_64",
        "weavon": {"commit": "a" * 40, "short_commit": "a" * 7, "binary_sha256": "b" * 64},
        "workloads": [_workload(wl_id, s) for wl_id, s in zip(speed_probe.WORKLOAD_IDS, speedups)],
    }


class ProfileFormatTests(unittest.TestCase):
    def test_leaf_samples_name_each_address_from_the_symbol_file_and_keep_unknown_addresses(self) -> None:
        symbols = speed_profile.SymbolTable(_fixture("samply-0.13.1-profile.syms.json"))
        counts = speed_profile.leaf_samples(_fixture("samply-0.13.1-profile.json"), symbols)
        self.assertEqual(counts, EXPECTED_COUNTS)
        self.assertEqual(
            speed_profile.top_functions(counts, limit=2),
            [
                {"function": "weavon_markdown::parse_block", "samples": 4, "share": 0.5},
                {"function": "weavon::main", "samples": 2, "share": 0.25},
            ],
        )

    def test_files_of_another_format_raise(self) -> None:
        profile = _fixture("samply-0.13.1-profile.json")
        syms = _fixture("samply-0.13.1-profile.syms.json")
        symbols = speed_profile.SymbolTable(syms)
        cases = {
            "weight": (profile, lambda d: d["threads"][0]["samples"].update(weightType="tracing-ms"), "tracing-ms"),
            "table": (profile, lambda d: d["threads"][0].pop("frameTable"), "format of samply 0.13.1"),
            "threads": (profile, lambda d: d.pop("threads"), "no threads list"),
            "syms": (syms, lambda d: d["data"][0].pop("known_addresses"), "symbol file does not have the format"),
        }
        for name, (base, edit, message) in cases.items():
            doc = copy.deepcopy(base)
            edit(doc)
            with self.subTest(case=name):
                with self.assertRaisesRegex(speed_probe.ProbeError, message):
                    if base is syms:
                        speed_profile.SymbolTable(doc)
                    else:
                        speed_profile.leaf_samples(doc, symbols)


class CommandTests(unittest.TestCase):
    def test_samply_records_n_iterations_of_the_command_after_a_separator(self) -> None:
        argv = speed_profile.samply_argv(pathlib.Path("samply"), pathlib.Path("p.json.gz"), 4000, 10, ["weavon", "-t", "html"])
        self.assertEqual(argv[:4], ["samply", "record", "--save-only", "--unstable-presymbolicate"])
        self.assertEqual(argv[argv.index("--rate") + 1], "4000")
        self.assertEqual(argv[argv.index("--iteration-count") + 1], "10")
        self.assertEqual(argv[argv.index("--") + 1 :], ["weavon", "-t", "html"])

    def test_the_symbol_file_replaces_the_last_extension(self) -> None:
        self.assertEqual(speed_profile.sidecar_path(pathlib.Path("d/cold-start.json.gz")), pathlib.Path("d/cold-start.json.syms.json"))
        self.assertEqual(speed_profile.sidecar_path(pathlib.Path("d/p.json")), pathlib.Path("d/p.syms.json"))

    def test_targets_are_the_start_and_the_3_lowest_speedups(self) -> None:
        self.assertEqual(
            speed_profile.profile_targets(_timing_result()["workloads"]),
            ["cold-start", "json-json", "md-html", "json-latex-nohl"],
        )


class BlockerTests(unittest.TestCase):
    def test_each_platform_that_cannot_record_names_the_fix(self) -> None:
        blocked = {
            "linux paranoid 2": (("Linux", "2\n", 1000, None), ["perf_event_paranoid is 2", "sudo tee", "linux_perf_access"]),
            "linux unreadable": (("Linux", None, 1000, None), ["perf_event_paranoid is unreadable"]),
            "windows user": (("Windows", None, None, False), ["administrator", "elevated shell"]),
        }
        for name, ((system, paranoid, euid, admin), parts) in blocked.items():
            with self.subTest(case=name):
                message = speed_profile.profiling_blocker(system, paranoid=paranoid, euid=euid, is_admin=admin)
                for part in [*parts, "The timing result does not need this"]:
                    self.assertIn(part, message or "")

    def test_platforms_that_can_record_have_no_blocker(self) -> None:
        for system, paranoid, euid, admin in (
            ("Linux", "1\n", 1000, None),
            ("Linux", "-1", 1000, None),
            ("Linux", "4", 0, None),
            ("Windows", None, None, True),
            ("Darwin", None, 501, None),
        ):
            with self.subTest(system=system, paranoid=paranoid, euid=euid):
                self.assertIsNone(speed_profile.profiling_blocker(system, paranoid=paranoid, euid=euid, is_admin=admin))


class RecordTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="speed-profile-test-")
        self.tmp = pathlib.Path(self._tmp.name)
        fake = self.tmp / "fake_samply.py"
        fake.write_text(FAKE_SAMPLY, encoding="utf-8")
        self.samply = self.tmp / ("samply.cmd" if os.name == "nt" else "samply")
        if os.name == "nt":
            self.samply.write_text(f'@"{sys.executable}" -I "{fake}" %*\r\n', encoding="utf-8")
        else:
            self.samply.write_text(f'#!/bin/sh\nexec "{sys.executable}" -I "{fake}" "$@"\n', encoding="utf-8")
        self.samply.chmod(0o755)
        self.weavon = self.tmp / "weavon"
        self.weavon.write_bytes(b"weavon with symbols")
        self.weavon.chmod(0o755)
        self.log = self.tmp / "samply.log"
        self.env = {**os.environ, "FAKE_TESTDATA": str(TESTDATA), "FAKE_LOG": str(self.log)}

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_each_target_gets_one_samply_call_and_the_file_is_not_a_timing_result(self) -> None:
        profile = speed_profile.record_profiles(
            _timing_result(),
            samply=self.samply,
            weavon=self.weavon,
            root=pathlib.Path("/src"),
            out_dir=self.tmp,
            rate=4000,
            start_iterations=250,
            workload_iterations=10,
            env=self.env,
        )
        self.assertEqual((profile["kind"], profile["timed"]), ("weavon-speed-profile", False))
        self.assertEqual(profile["weavon"]["timed_binary_sha256"], "b" * 64)
        self.assertNotEqual(profile["weavon"]["profiled_binary_sha256"], "b" * 64)
        self.assertEqual([t["workload"] for t in profile["targets"]], ["cold-start", "json-json", "md-html", "json-latex-nohl"])
        self.assertEqual([t["iterations"] for t in profile["targets"]], [250, 10, 10, 10])
        self.assertTrue(all(t["samples"] == 8 for t in profile["targets"]))
        self.assertEqual(profile["targets"][0]["functions"][0]["function"], "weavon_markdown::parse_block")

        calls = [json.loads(line) for line in self.log.read_text(encoding="utf-8").splitlines()]
        md_html = calls[2][calls[2].index("--") + 1 :]
        self.assertEqual(
            md_html,
            [str(self.weavon), "--compat=pandoc-3.15", "-t", "html", str(pathlib.Path("/src/benchmarks/inputs/md-html.txt"))],
        )

        errors = verify_results.validate_result(profile, root=ROOT)
        self.assertIn("kind must be 'weavon-benchmark-result', got 'weavon-speed-profile'", errors)

    def run_main(self, result: pathlib.Path) -> tuple[int, str, pathlib.Path]:
        out = self.tmp / "profile.json"
        argv = ["--result", str(result), "--weavon", str(self.weavon), "--samply", str(self.samply)]
        argv += ["--dir", str(self.tmp / "profiles"), "--out", str(out)]
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            code = speed_profile.main(argv)
        return code, stderr.getvalue(), out

    def test_a_machine_that_cannot_record_fails_with_the_fix_and_writes_nothing(self) -> None:
        with mock.patch.object(speed_profile, "current_blocker", return_value="samply cannot record here: fix it"):
            code, err, out = self.run_main(self.tmp / "unused.json")
        self.assertEqual(code, 1)
        self.assertIn("samply cannot record here: fix it", err)
        self.assertFalse(out.exists())

    def test_another_samply_version_fails_before_recording(self) -> None:
        with mock.patch.dict(os.environ, {"FAKE_SAMPLY_VERSION": "samply 0.12.0"}):
            code, err, out = self.run_main(self.tmp / "unused.json")
        self.assertEqual(code, 1)
        self.assertIn("reports 'samply 0.12.0', but this tool reads only the files of samply 0.13.1", err)
        self.assertFalse(out.exists())


if __name__ == "__main__":
    unittest.main()
