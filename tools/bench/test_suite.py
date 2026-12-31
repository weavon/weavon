#!/usr/bin/env python3
"""Unit tests and planted-fault validation tests for tools/bench/suite.py and verify_results.py."""

from __future__ import annotations

import copy
import hashlib
import io
import json
import os
import pathlib
import re
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile

BENCH_DIR = pathlib.Path(__file__).resolve().parent
ROOT = BENCH_DIR.parents[1]
if str(BENCH_DIR) not in sys.path:
    sys.path.insert(0, str(BENCH_DIR))

import suite as bench_suite  # noqa: E402
import make_inputs  # noqa: E402
import pdf_engines  # noqa: E402
import verify_results  # noqa: E402

FIXTURE_VERSION = "9.9.9"
FIXTURE_TAG = f"v{FIXTURE_VERSION}"
FIXTURE_WEAVON = f"weavon {FIXTURE_VERSION}"


def _make_valid_result(root: pathlib.Path = ROOT) -> dict:
    """Construct a complete, mathematically consistent schema-v2 result against real repo inputs."""
    dummy_sha = "a" * 64
    dummy_commit = subprocess.run(
        ["git", "-C", str(root), "merge-base", "HEAD", verify_results.MAIN_REF],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    workloads: list[dict] = []

    # 1. Cold start
    w_cold = bench_suite.build_tool_metrics(
        tool="weavon",
        version=FIXTURE_WEAVON,
        command=["weavon", "--version"],
        input_record=None,
        warmup=2,
        samples_ms=[4.8, 5.0, 5.2],
        cpu_samples_ms=[2.1, 2.2, 2.3],
        peak_memory_samples_bytes=[2_900_000, 2_950_000, 3_000_000],
        output_bytes=128,
        output_sha256="c" * 64,
    )
    p_cold = bench_suite.build_tool_metrics(
        tool="pandoc",
        version="pandoc 3.15",
        command=["pandoc", "--version"],
        input_record=None,
        warmup=2,
        samples_ms=[33.0, 34.0, 35.0],
        cpu_samples_ms=[18.0, 19.0, 20.0],
        peak_memory_samples_bytes=[38_000_000, 38_500_000, 39_000_000],
        output_bytes=256,
        output_sha256="d" * 64,
    )
    workloads.append(
        {
            "id": "cold-start",
            "suite": "cold-start",
            "label": "Cold start (--version)",
            "interleaved": True,
            "input": None,
            "tools": {"weavon": w_cold, "pandoc": p_cold},
            "comparison": bench_suite.compute_pair_comparison(
                w_cold, p_cold, candidate_key="weavon", baseline_key="pandoc", check_output_equal=False
            ),
        }
    )

    # 2. All 11 conversion workloads
    for spec in bench_suite.CONVERSION_WORKLOADS:
        inp = bench_suite.input_metadata(spec["input"], root)
        w_t = bench_suite.build_tool_metrics(
            tool="weavon",
            version=FIXTURE_WEAVON,
            command=["weavon", "--compat=pandoc-3.15", *spec["args"], spec["input"]],
            input_record=dict(inp),
            warmup=2,
            samples_ms=[15.0, 16.0, 17.0],
            cpu_samples_ms=[14.0, 15.0, 16.0],
            peak_memory_samples_bytes=[20_000_000, 21_000_000, 22_000_000],
            output_bytes=1000,
            output_sha256="e" * 64,
        )
        p_t = bench_suite.build_tool_metrics(
            tool="pandoc",
            version="pandoc 3.15",
            command=["pandoc", *spec["args"], spec["input"]],
            input_record=dict(inp),
            warmup=2,
            samples_ms=[300.0, 320.0, 340.0],
            cpu_samples_ms=[290.0, 310.0, 330.0],
            peak_memory_samples_bytes=[200_000_000, 210_000_000, 220_000_000],
            output_bytes=1000,
            output_sha256="e" * 64,
        )
        workloads.append(
            {
                "id": spec["id"],
                "suite": "conversion",
                "label": spec["label"],
                "interleaved": True,
                "input": dict(inp),
                "tools": {"weavon": w_t, "pandoc": p_t},
                "comparison": bench_suite.compute_pair_comparison(
                    w_t, p_t, candidate_key="weavon", baseline_key="pandoc", check_output_equal=True
                ),
            }
        )

    # 3. All 3 PDF workloads x 5 engines
    engine_kinds = {
        "weavon-embedded": "markdown",
        "typst": "typst",
        "tectonic": "latex",
        "pandoc-typst": "markdown",
        "pandoc-tectonic": "markdown",
    }
    for spec in bench_suite.PDF_WORKLOADS:
        wl_tools = {}
        primary_inp = None
        if spec["inputs"] is not None:
            primary_inp = bench_suite.input_metadata(spec["inputs"]["markdown"], root)
        for ekey, kind in engine_kinds.items():
            inp = bench_suite.input_metadata(spec["inputs"][kind], root) if spec["inputs"] else None
            wl_tools[ekey] = bench_suite.build_tool_metrics(
                tool=ekey,
                version=f"{ekey} 1.0.0",
                command=[ekey, "--version" if inp is None else inp["path"]],
                input_record=inp,
                warmup=2,
                samples_ms=[20.0, 25.0, 30.0],
                cpu_samples_ms=[18.0, 22.0, 26.0],
                peak_memory_samples_bytes=[15_000_000, 16_000_000, 17_000_000],
            )
        vs = {
            ekey: bench_suite.compute_pair_comparison(
                wl_tools["weavon-embedded"], wl_tools[ekey],
                candidate_key="weavon-embedded", baseline_key=ekey, check_output_equal=False,
            )
            for ekey in engine_kinds
            if ekey != "weavon-embedded"
        }
        workloads.append(
            {
                "id": spec["id"],
                "suite": "pdf",
                "label": spec["label"],
                "interleaved": True,
                "input": primary_inp,
                "tools": wl_tools,
                "comparison": {"candidate_tool": "weavon-embedded", "vs": vs},
            }
        )

    # 4. WASM speed workloads
    wasm_inp = bench_suite.input_metadata(bench_suite.WASM_INPUT_REL, root)
    for wid, label, inp in (
        ("wasm-instantiate", "WASM compile and instantiate", None),
        ("wasm-md-html", "WASM Markdown to HTML (122 KB)", dict(wasm_inp)),
        ("wasm-cm-html", "WASM CommonMark to HTML (122 KB)", dict(wasm_inp)),
    ):
        t_dist = bench_suite.build_tool_metrics(
            tool="weavon-wasm-dist",
            version="weavon-wasm 0.3.0 (node v22.14.0)",
            command=["node", "crates/weavon-wasm/js/weavon.mjs", wid, "core-dist"],
            input_record=inp,
            warmup=3,
            samples_ms=[9.5, 10.0, 10.5],
            peak_memory_samples_bytes=[50_000_000, 51_000_000, 52_000_000],
        )
        t_size = bench_suite.build_tool_metrics(
            tool="weavon-wasm-dist-wasm",
            version="weavon-wasm 0.3.0 (node v22.14.0)",
            command=["node", "crates/weavon-wasm/js/weavon.mjs", wid, "core-dist-wasm"],
            input_record=inp,
            warmup=3,
            samples_ms=[13.5, 14.0, 14.5],
            peak_memory_samples_bytes=[49_000_000, 50_000_000, 51_000_000],
        )
        workloads.append(
            {
                "id": wid,
                "suite": "wasm",
                "label": label,
                "interleaved": True,
                "input": inp,
                "tools": {"weavon-wasm-dist": t_dist, "weavon-wasm-dist-wasm": t_size},
                "comparison": bench_suite.compute_pair_comparison(
                    t_dist, t_size,
                    candidate_key="weavon-wasm-dist", baseline_key="weavon-wasm-dist-wasm",
                    check_output_equal=False,
                ),
            }
        )

    release_targets = [
        {
            "platform": spec["platform"],
            "target": spec["target"],
            "archive_name": f"weavon-{FIXTURE_TAG}-{spec['target']}{spec['archive_ext']}",
            "archive_ext": spec["archive_ext"],
            "archive_bytes": 6_000_000,
            "archive_sha256": dummy_sha,
            "binary_name": spec["binary_name"],
            "binary_bytes": 9_000_000,
            "binary_sha256": dummy_sha,
        }
        for spec in bench_suite.RELEASE_TARGETS
    ]

    return {
        "schema_version": 2,
        "kind": "weavon-benchmark-result",
        "measured_utc": "2026-12-08T12:00:00Z",
        "platform_id": "macos-arm64",
        "weavon": {
            "version": FIXTURE_WEAVON,
            "commit": dummy_commit,
            "short_commit": dummy_commit[:7],
            "dirty": False,
            "profile": "dist",
            "binary_bytes": 8_995_752,
            "binary_sha256": dummy_sha,
            "shared_libs": ["/usr/lib/libSystem.B.dylib"],
        },
        "machine": {
            "os": "Darwin 24.3.0",
            "os_family": "macos",
            "arch": "arm64",
            "platform": "macOS-15.3-arm64",
            "cpu_model": "Apple M1",
            "core_count": 8,
            "memory_bytes": 17_179_869_184,
            "python": "3.12.9",
            "load_avg_start": [1.0, 1.0, 1.0],
            "load_avg_end": [1.1, 1.0, 1.0],
        },
        "tools": {
            "weavon": {"name": "weavon", "version": FIXTURE_WEAVON, "binary_bytes": 8_995_752, "sha256": dummy_sha},
            "pandoc": {"name": "pandoc", "version": "pandoc 3.15", "binary_bytes": 196_964_448, "sha256": dummy_sha},
        },
        "settings": {
            "suites": list(bench_suite.ALL_SUITES),
            "conversion_runs": 3,
            "conversion_warmup": 2,
            "pdf_runs": 3,
            "pdf_warmup": 2,
            "wasm_runs": 3,
            "wasm_warmup": 3,
            "interleaved": True,
            "timeout_seconds": 120.0,
            "expect_equal": True,
            "command": "python3 tools/bench/suite.py --suites all",
        },
        "workloads": workloads,
        "release_assets": {
            "tag": FIXTURE_TAG,
            "repo": "weavon/weavon",
            "source": "github-release",
            "checksums_sha256": dummy_sha,
            "targets": release_targets,
        },
        "wasm_bundles": [
            {"id": "core-dist", "label": "Core dist", "profile": "dist", "features": ["core-bundle"], "raw_bytes": 4_700_000, "gzip_bytes": 1_900_000, "sha256": dummy_sha},
            {"id": "pdf-dist-wasm", "label": "PDF dist-wasm", "profile": "dist-wasm", "features": ["core-bundle", "pdf"], "raw_bytes": 5_900_000, "gzip_bytes": 2_500_000, "sha256": dummy_sha},
            {"id": "core-dist-wasm", "label": "Core dist-wasm", "profile": "dist-wasm", "features": ["core-bundle"], "raw_bytes": 4_400_000, "gzip_bytes": 1_800_000, "sha256": dummy_sha},
        ],
    }


class VerifyResultsPlantedFaultTests(unittest.TestCase):
    def test_valid_result_passes(self) -> None:
        errors = verify_results.validate_result(_make_valid_result())
        self.assertEqual(errors, [])

    def test_planted_fault_missing_required_fields(self) -> None:
        for label, mutator in [
            ("missing weavon.binary_sha256", lambda d: d["weavon"].pop("binary_sha256")),
            ("missing weavon.commit", lambda d: d["weavon"].pop("commit")),
            ("missing machine.cpu_model", lambda d: d["machine"].pop("cpu_model")),
            ("missing machine.core_count", lambda d: d["machine"].pop("core_count")),
            ("missing machine.memory_bytes", lambda d: d["machine"].pop("memory_bytes")),
            ("missing tool command", lambda d: d["workloads"][1]["tools"]["weavon"].pop("command")),
            ("missing tool version", lambda d: d["workloads"][1]["tools"]["weavon"].pop("version")),
            ("missing tool spread_ms", lambda d: d["workloads"][1]["tools"]["weavon"].pop("spread_ms")),
            ("missing tool peak_memory_bytes", lambda d: d["workloads"][1]["tools"]["weavon"].pop("peak_memory_bytes")),
        ]:
            with self.subTest(label=label):
                data = _make_valid_result()
                mutator(data)
                errors = verify_results.validate_result(data)
                self.assertTrue(errors, f"expected validator failure for: {label}")

    def test_planted_fault_median_disagrees_with_samples(self) -> None:
        data = _make_valid_result()
        data["workloads"][1]["tools"]["weavon"]["median_ms"] = 999.0
        errors = verify_results.validate_result(data)
        self.assertTrue(any("median_ms" in e for e in errors), errors)

    def test_planted_fault_spread_disagrees_with_samples(self) -> None:
        data = _make_valid_result()
        data["workloads"][1]["tools"]["weavon"]["spread_ms"]["p95"] = 0.01
        errors = verify_results.validate_result(data)
        self.assertTrue(any("spread.p95" in e for e in errors), errors)

    def test_planted_fault_peak_memory_disagrees_with_samples(self) -> None:
        data = _make_valid_result()
        data["workloads"][1]["tools"]["weavon"]["peak_memory_bytes"] = 123456
        errors = verify_results.validate_result(data)
        self.assertTrue(any("peak_memory_bytes" in e for e in errors), errors)

    def test_planted_fault_input_sha256_mismatch(self) -> None:
        data = _make_valid_result()
        data["workloads"][1]["input"]["sha256"] = "0" * 64
        errors = verify_results.validate_result(data)
        self.assertTrue(any("input.sha256" in e for e in errors), errors)

    def test_planted_fault_input_missing_in_repo(self) -> None:
        data = _make_valid_result()
        data["workloads"][1]["tools"]["weavon"]["input"]["path"] = "benchmarks/inputs/does-not-exist.md"
        errors = verify_results.validate_result(data)
        self.assertTrue(any("does not exist" in e for e in errors), errors)

    def test_planted_fault_missing_typst_pdf_engine(self) -> None:
        data = _make_valid_result()
        pdf_wl = next(w for w in data["workloads"] if w["id"] == "pdf-tech-report")
        pdf_wl["tools"].pop("typst")
        errors = verify_results.validate_result(data)
        self.assertTrue(any("missing engine 'typst'" in e for e in errors), errors)

    def test_planted_fault_leaked_local_path_in_command(self) -> None:
        data = _make_valid_result()
        data["workloads"][1]["tools"]["weavon"]["command"][0] = "/Users/NAME/weavon"
        errors = verify_results.validate_result(data)
        self.assertTrue(any("local machine path" in e for e in errors), errors)

    def test_planted_fault_runs_count_mismatch(self) -> None:
        data = _make_valid_result()
        data["workloads"][1]["tools"]["weavon"]["runs"] = 99
        errors = verify_results.validate_result(data)
        self.assertTrue(any("len(samples_ms)" in e for e in errors), errors)

    def test_planted_fault_non_ancestor_commit(self) -> None:
        data = _make_valid_result()
        bogus = "deadbeef" * 5
        data["weavon"]["commit"] = bogus
        data["weavon"]["short_commit"] = bogus[:7]
        errors = verify_results.validate_result(data)
        self.assertTrue(any("not an ancestor of refs/remotes/origin/main" in e and "on main or on a release tag" in e for e in errors), errors)


class SquashMergeTests(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.git("init", "-q", "-b", "main")
        self.main_start = self.commit("a.txt", "main\n")
        self.git("switch", "-q", "-c", "topic")
        self.branch_commit = self.commit("b.txt", "topic\n")
        self.git("switch", "-q", "--detach", self.main_start)
        self.git("merge", "-q", "--no-ff", "-m", "pull request merge", "topic")
        self.pull_request = self.git("rev-parse", "HEAD")
        self.git("switch", "-q", "main")
        self.git("merge", "-q", "--squash", "topic")
        self.git("commit", "-q", "-m", "squash merge")
        self.squash = self.git("rev-parse", "HEAD")

    def git(self, *args: str) -> str:
        env = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
        argv = ["git", "-C", str(self.root), "-c", "user.name=t", "-c", "user.email=t@example.org", *args]
        return subprocess.run(argv, capture_output=True, text=True, check=True, env=env).stdout.strip()

    def commit(self, name: str, text: str) -> str:
        (self.root / name).write_text(text, encoding="utf-8")
        self.git("add", name)
        self.git("commit", "-q", "-m", name)
        return self.git("rev-parse", "HEAD")

    def commit_errors(self, head: str, main: str, measured: str) -> list[str]:
        self.git("checkout", "-q", "--detach", head)
        self.git("update-ref", "refs/remotes/origin/main", main)
        data = _make_valid_result()
        data["weavon"]["commit"] = measured
        data["weavon"]["short_commit"] = measured[:7]
        return [e for e in verify_results.validate_result(data, root=self.root) if e.startswith("weavon.commit")]

    def test_a_branch_commit_fails_on_the_pull_request_and_on_main(self) -> None:
        self.assertNotEqual(self.commit_errors(self.pull_request, self.main_start, self.branch_commit), [])
        self.assertNotEqual(self.commit_errors(self.squash, self.squash, self.branch_commit), [])

    def test_a_main_commit_passes_on_the_pull_request_and_on_main(self) -> None:
        self.assertEqual(self.commit_errors(self.pull_request, self.main_start, self.main_start), [])
        self.assertEqual(self.commit_errors(self.squash, self.squash, self.main_start), [])


class ReleaseAssetCollectionTests(unittest.TestCase):
    def test_collect_release_assets_verifies_sha256_and_binary_sizes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            tag = FIXTURE_TAG
            sums_lines = []
            expected_bins = {}
            for idx, spec in enumerate(bench_suite.RELEASE_TARGETS):
                arc_name = f"weavon-{tag}-{spec['target']}{spec['archive_ext']}"
                arc_path = tmp / arc_name
                payload = (f"binary-{idx}-" + "x" * (1000 + idx * 100)).encode("utf-8")
                expected_bins[spec["target"]] = (len(payload), hashlib.sha256(payload).hexdigest())
                member_name = f"weavon-{tag}-{spec['target']}/{spec['binary_name']}"
                if spec["archive_ext"] == ".tar.gz":
                    with tarfile.open(arc_path, "w:gz") as tf:
                        info = tarfile.TarInfo(member_name)
                        info.size = len(payload)
                        tf.addfile(info, io.BytesIO(payload))
                else:
                    with zipfile.ZipFile(arc_path, "w") as zf:
                        zf.writestr(member_name, payload)
                arc_sha = hashlib.sha256(arc_path.read_bytes()).hexdigest()
                sums_lines.append(f"{arc_sha}  {arc_name}")

            (tmp / "SHA256SUMS.txt").write_text("\n".join(sums_lines) + "\n", encoding="utf-8")
            result = bench_suite.collect_release_assets(tag=tag, repo="weavon/weavon", local_dir=tmp)
            self.assertEqual(len(result["targets"]), 7)
            for t in result["targets"]:
                exp_len, exp_sha = expected_bins[t["target"]]
                self.assertEqual(t["binary_bytes"], exp_len)
                self.assertEqual(t["binary_sha256"], exp_sha)

            # Tamper with one archive and confirm SHA-256 check fails loudly.
            first_arc = tmp / f"weavon-{tag}-{bench_suite.RELEASE_TARGETS[0]['target']}.tar.gz"
            first_arc.write_bytes(first_arc.read_bytes() + b"tampered")
            with self.assertRaisesRegex(RuntimeError, "SHA-256 mismatch"):
                bench_suite.collect_release_assets(tag=tag, repo="weavon/weavon", local_dir=tmp)


class CommittedResultsTests(unittest.TestCase):
    def test_committed_v2_results_are_valid_and_cover_all_platforms(self) -> None:
        files = verify_results.discover_v2_result_files(ROOT / "benchmarks" / "results")
        self.assertGreaterEqual(len(files), 3, "expected committed macOS, Linux, and Windows v2 result files")
        platforms = set()
        for path in files:
            data = json.loads(path.read_text(encoding="utf-8"))
            platforms.add(data.get("platform_id"))
            errors = verify_results.validate_result(data, root=ROOT)
            self.assertEqual(errors, [], f"{path.name} failed validation:\n" + "\n".join(errors))
        self.assertIn("macos-arm64", platforms)
        self.assertIn("linux-x86_64", platforms)
        self.assertIn("windows-x86_64", platforms)


class InputReproducibilityTests(unittest.TestCase):
    def _sha256_bytes(self, raw: bytes) -> str:
        return hashlib.sha256(raw).hexdigest()

    def test_text_and_pdf_inputs_match_generator_sha256(self) -> None:
        inputs_dir = ROOT / "benchmarks" / "inputs"
        expected_texts = {
            inputs_dir / "suite-1m.md": make_inputs.markdown(make_inputs.SUITE_SCALES["md"]),
            inputs_dir / "pdf" / "short-note.md": pdf_engines.short_note_markdown(),
            inputs_dir / "pdf" / "short-note.tex": pdf_engines.short_note_latex(),
            inputs_dir / "pdf" / "short-note.typ": pdf_engines.short_note_typst(),
            inputs_dir / "pdf" / "tech-report.md": pdf_engines.tech_report_markdown(),
            inputs_dir / "pdf" / "tech-report.tex": pdf_engines.tech_report_latex(),
            inputs_dir / "pdf" / "tech-report.typ": pdf_engines.tech_report_typst(),
        }
        for path, generated in expected_texts.items():
            with self.subTest(path=str(path.relative_to(ROOT))):
                self.assertEqual(
                    self._sha256_bytes(path.read_bytes()),
                    self._sha256_bytes(generated.encode("utf-8")),
                )

    def test_converted_inputs_match_weavon_and_oracle_when_available(self) -> None:
        inputs_dir = ROOT / "benchmarks" / "inputs"
        weavon = pdf_engines.find_executable(
            os.environ.get("WEAVON_BIN"),
            [
                bench_suite.repo_paths.cargo_binary("weavon", "debug", root=ROOT),
                bench_suite.repo_paths.cargo_binary("weavon", "release", root=ROOT),
                bench_suite.repo_paths.cargo_binary("weavon", "dist", root=ROOT),
            ],
            "weavon",
        )
        if weavon is not None:
            for name, fmt in (("suite-1m.html", "html"), ("suite-1m.tex", "latex")):
                scale = make_inputs.SUITE_SCALES["html" if fmt == "html" else "tex"]
                out = subprocess.run(
                    [str(weavon), "--compat=pandoc-3.15", "-f", "markdown", "-t", fmt],
                    input=make_inputs.markdown(scale).encode("utf-8"),
                    capture_output=True,
                    check=True,
                ).stdout
                if fmt == "latex":
                    out = out.replace(b"\\begin{description}\n\\tightlist\n", b"\\begin{description}\n")
                else:
                    # The oracle that wrote the committed file had the other attribute order.
                    out = re.sub(rb'<math (xmlns="[^"]*") (display="[^"]*")>', rb"<math \2 \1>", out)
                self.assertEqual(
                    self._sha256_bytes((inputs_dir / name).read_bytes()),
                    self._sha256_bytes(out),
                    f"{name} drifted from make_inputs.py output",
                )
            docx_out = subprocess.run(
                [str(weavon), "--compat=pandoc-3.15", "-f", "markdown", "-t", "docx"],
                input=make_inputs.markdown(make_inputs.SUITE_SCALES["docx"]).encode("utf-8"),
                capture_output=True,
                check=True,
            ).stdout
            with zipfile.ZipFile(inputs_dir / "suite-106k.docx") as z_repo, zipfile.ZipFile(io.BytesIO(docx_out)) as z_gen:
                self.assertEqual(
                    self._sha256_bytes(z_repo.read("word/document.xml")),
                    self._sha256_bytes(z_gen.read("word/document.xml")),
                    "suite-106k.docx word/document.xml drifted from make_inputs.py output",
                )

        oracle = os.environ.get("WEAVON_ORACLE_PANDOC")
        if oracle and pathlib.Path(oracle).is_file():
            json_out = subprocess.run(
                [oracle, "-f", "markdown", "-t", "json"],
                input=make_inputs.markdown(make_inputs.SUITE_SCALES["json"]).encode("utf-8"),
                capture_output=True,
                check=True,
            ).stdout
            # The oracle that wrote the committed file had an older API version.
            self.assertEqual(
                self._sha256_bytes((inputs_dir / "suite-1m.json").read_bytes()),
                self._sha256_bytes(re.sub(rb'"pandoc-api-version":\[[0-9,]+\]', b'"pandoc-api-version":[1,23,1,2]', json_out, count=1)),
                "suite-1m.json drifted from make_inputs.py output",
            )


class ModeAndDesktopPresetTests(unittest.TestCase):
    def test_clean_env_unsets_ghcrts_by_default_and_can_keep_it(self) -> None:
        old = os.environ.get("GHCRTS")
        try:
            os.environ["GHCRTS"] = "-M3g"
            self.assertNotIn("GHCRTS", bench_suite.clean_env())
            self.assertEqual(bench_suite.clean_env(keep_ghcrts=True).get("GHCRTS"), "-M3g")
        finally:
            if old is None:
                os.environ.pop("GHCRTS", None)
            else:
                os.environ["GHCRTS"] = old

    def test_staged_weavon_binary_renames_non_weavon_stem_to_weavon(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            renamed = pathlib.Path(tmp_str) / "weavon-v04-candidate"
            renamed.write_text("#!/bin/sh\necho ok\n", encoding="utf-8")
            renamed.chmod(0o755)
            with bench_suite.staged_weavon_binary(renamed) as (exec_path, meta):
                self.assertEqual(exec_path.stem, "weavon")
                self.assertTrue(meta["arena_eligible_name"])
                self.assertTrue(meta["staged_symlink"])
            with bench_suite.staged_weavon_binary(renamed, keep_binary_name=True) as (exec_path, meta):
                self.assertEqual(exec_path, renamed)
                self.assertFalse(meta["arena_eligible_name"])
                self.assertFalse(meta["staged_symlink"])

    def test_presets_resolve_desktop_and_target_100x_configs(self) -> None:
        ns_desktop = type(
            "Args",
            (),
            {
                "preset": "desktop",
                "suites": None,
                "mode": None,
                "workloads": None,
                "conversion_runs": None,
                "conversion_warmup": None,
                "pdf_runs": 11,
                "wasm_runs": 20,
            },
        )()
        cfg_desktop = bench_suite.resolve_run_config(ns_desktop)
        self.assertEqual(cfg_desktop["suites"], ("cold-start", "conversion"))
        self.assertEqual(cfg_desktop["mode"], "both")
        self.assertEqual(cfg_desktop["runner_class"], "desktop")

        ns_100x = type(
            "Args",
            (),
            {
                "preset": "target-100x",
                "suites": None,
                "mode": None,
                "workloads": None,
                "conversion_runs": None,
                "conversion_warmup": None,
                "pdf_runs": 11,
                "wasm_runs": 20,
            },
        )()
        cfg_100x = bench_suite.resolve_run_config(ns_100x)
        self.assertEqual(cfg_100x["suites"], ("conversion",))
        self.assertEqual(cfg_100x["mode"], "both")
        self.assertEqual(cfg_100x["workloads"], ("md-html",))

    def test_run_conversion_suite_both_and_native_modes_with_fake_binaries(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            fake_weavon = tmp / "weavon"
            fake_pandoc = tmp / "pandoc"
            fake_weavon.write_text(
                "#!/bin/sh\n"
                "case \"$*\" in\n"
                "  *--compat=pandoc*) printf 'COMPAT_OUT\\n' ;;\n"
                "  *) printf 'NATIVE_OUT\\n' ;;\n"
                "esac\n",
                encoding="utf-8",
            )
            fake_pandoc.write_text("#!/bin/sh\nprintf 'COMPAT_OUT\\n'\n", encoding="utf-8")
            fake_weavon.chmod(0o755)
            fake_pandoc.chmod(0o755)
            w_info = {"version": FIXTURE_WEAVON}
            p_info = {"version": "pandoc 3.15"}

            both_wls = bench_suite.run_conversion_suite(
                fake_weavon,
                fake_pandoc,
                w_info,
                p_info,
                runs=2,
                warmup=1,
                timeout=30.0,
                env=bench_suite.clean_env(),
                expect_equal=True,
                mode="both",
                workload_ids=("md-html",),
                root=ROOT,
            )
            self.assertEqual(len(both_wls), 1)
            wl = both_wls[0]
            self.assertEqual(sorted(wl["tools"]), ["pandoc", "weavon", "weavon-native"])
            self.assertTrue(wl["comparison"]["output_equal"])
            self.assertFalse(wl["native_comparison"]["output_equal"])
            self.assertEqual(wl["tools"]["weavon"]["mode"], "compat")
            self.assertEqual(wl["tools"]["weavon-native"]["mode"], "native")

            native_wls = bench_suite.run_conversion_suite(
                fake_weavon,
                fake_pandoc,
                w_info,
                p_info,
                runs=2,
                warmup=1,
                timeout=30.0,
                env=bench_suite.clean_env(),
                expect_equal=True,
                mode="native",
                workload_ids=("md-html",),
                root=ROOT,
            )
            self.assertEqual(sorted(native_wls[0]["tools"]), ["pandoc", "weavon"])
            self.assertFalse(native_wls[0]["comparison"]["output_equal"])

    def test_verify_results_accepts_both_and_native_modes_and_catches_tampered_target_100x(self) -> None:
        data = _make_valid_result()
        md_wl = next(w for w in data["workloads"] if w["id"] == "md-html")
        md_wl["tools"]["weavon"]["mode"] = "compat"
        md_wl["tools"]["weavon-native"] = copy.deepcopy(md_wl["tools"]["weavon"])
        md_wl["tools"]["weavon-native"]["tool"] = "weavon-native"
        md_wl["tools"]["weavon-native"]["mode"] = "native"
        md_wl["tools"]["weavon-native"]["command"] = ["weavon", "-f", "markdown", "-t", "html", "benchmarks/inputs/suite-1m.md"]
        md_wl["native_comparison"] = bench_suite.compute_pair_comparison(
            md_wl["tools"]["weavon-native"],
            md_wl["tools"]["pandoc"],
            candidate_key="weavon-native",
            baseline_key="pandoc",
            check_output_equal=True,
        )
        md_wl["mode_comparison"] = bench_suite.compute_pair_comparison(
            md_wl["tools"]["weavon-native"],
            md_wl["tools"]["weavon"],
            candidate_key="weavon-native",
            baseline_key="weavon",
            check_output_equal=True,
        )
        data["workloads"] = [md_wl]
        data["settings"]["suites"] = ["conversion"]
        data["settings"]["mode"] = "both"
        data["settings"]["workloads"] = ["md-html"]
        data["target_100x"] = bench_suite.summarize_target_100x(data["workloads"], data["machine"], data["settings"])
        self.assertEqual(verify_results.validate_result(data, root=ROOT), [])

        data["target_100x"]["meets_target_native"] = True
        errors = verify_results.validate_result(data, root=ROOT)
        self.assertTrue(any("target_100x.meets_target_native" in e for e in errors), errors)

    def test_conversion_suite_rejects_timed_output_divergence(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            fake_weavon = tmp / "weavon"
            fake_pandoc = tmp / "pandoc"
            fake_weavon.write_text(
                "#!/bin/sh\n"
                'case "$*" in *--compat*) mode=compat;; *) mode=native;; esac\n'
                f'if [ -e "{tmp}/$mode.seen" ]; then printf x; else touch "{tmp}/$mode.seen"; printf "<h1>ok</h1><table></table>"; fi\n',
                encoding="utf-8",
            )
            fake_pandoc.write_text("#!/bin/sh\nprintf '<h1>ok</h1><table></table>'\n", encoding="utf-8")
            fake_weavon.chmod(0o755)
            fake_pandoc.chmod(0o755)

            with self.assertRaisesRegex(RuntimeError, "Timed run .* output mismatch"):
                bench_suite.run_conversion_suite(
                    fake_weavon,
                    fake_pandoc,
                    {"version": FIXTURE_WEAVON},
                    {"version": "pandoc 3.15"},
                    runs=3,
                    warmup=0,
                    timeout=30.0,
                    env=bench_suite.clean_env(),
                    expect_equal=True,
                    mode="both",
                    workload_ids=("md-html",),
                    root=ROOT,
                )

    def test_cold_start_suite_rejects_timed_output_divergence(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            fake_weavon = tmp / "weavon"
            fake_pandoc = tmp / "pandoc"
            fake_weavon.write_text(
                "#!/bin/sh\n"
                f'if [ -e "{tmp}/seen" ]; then printf x; else touch "{tmp}/seen"; printf "{FIXTURE_WEAVON}\\n"; fi\n',
                encoding="utf-8",
            )
            fake_pandoc.write_text("#!/bin/sh\nprintf 'pandoc 3.15\\n'\n", encoding="utf-8")
            fake_weavon.chmod(0o755)
            fake_pandoc.chmod(0o755)

            with self.assertRaisesRegex(RuntimeError, "Timed run .* output mismatch"):
                bench_suite.run_cold_start_suite(
                    fake_weavon,
                    fake_pandoc,
                    {"version": FIXTURE_WEAVON},
                    {"version": "pandoc 3.15"},
                    runs=2,
                    warmup=0,
                    timeout=30.0,
                    env=bench_suite.clean_env(),
                )

    def test_suite_main_records_explicit_publishable_and_stages_pandoc_named_candidate(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            trace = tmp / "trace"
            fake_candidate = tmp / "pandoc"
            fake_oracle = tmp / "oracle"
            fake_candidate.write_text(
                "#!/bin/sh\n"
                'if [ "$1" = "--version" ]; then\n'
                f'  if [ "${{0##*/}}" = "pandoc" ]; then echo "upstream-pandoc 0.0"; else echo "{FIXTURE_WEAVON}"; fi\n'
                "  exit 0\n"
                "fi\n"
                f'echo "${{0##*/}} ${{GHCRTS-unset}} $1" >> "{trace}"\n'
                "printf '<h1>ok</h1><table></table>'\n",
                encoding="utf-8",
            )
            fake_oracle.write_text(
                "#!/bin/sh\n"
                'if [ "$1" = "--version" ]; then echo "upstream-pandoc 0.0"; exit 0; fi\n'
                "printf '<h1>ok</h1><table></table>'\n",
                encoding="utf-8",
            )
            fake_candidate.chmod(0o755)
            fake_oracle.chmod(0o755)

            with bench_suite.staged_weavon_binary(fake_candidate) as (exec_path, meta):
                self.assertEqual(exec_path.stem, "weavon")
                self.assertTrue(meta["staged_symlink"])
                self.assertTrue(meta["arena_eligible_name"])
            with bench_suite.staged_weavon_binary(fake_candidate, keep_binary_name=True) as (exec_path, meta):
                self.assertEqual(exec_path.stem, "weavon")
                self.assertTrue(meta["staged_symlink"])

            orig_loadavg = getattr(os, "getloadavg", None)
            try:
                os.getloadavg = lambda: (999.0, 999.0, 999.0)
                busy_out = tmp / "busy.json"
                rc = bench_suite.main(
                    [
                        "--preset",
                        "target-100x",
                        "--conversion-runs",
                        "2",
                        "--conversion-warmup",
                        "0",
                        "--weavon",
                        str(fake_candidate),
                        "--pandoc",
                        str(fake_oracle),
                        "--out",
                        str(busy_out),
                    ]
                )
                self.assertEqual(rc, 0)
                busy_rec = json.loads(busy_out.read_text(encoding="utf-8"))
                self.assertTrue(busy_rec["machine"]["busy_host"])
                self.assertIs(busy_rec.get("publishable"), False)
                self.assertIs(busy_rec["target_100x"].get("publishable"), False)
                self.assertEqual(busy_rec["settings"]["executable_name"], "weavon")
                self.assertTrue(busy_rec["settings"]["staged_symlink"])
                self.assertEqual(busy_rec["weavon"]["version"], FIXTURE_WEAVON)
                traced = sorted(set(trace.read_text(encoding="utf-8").splitlines()))
                self.assertTrue(all(line.startswith("weavon unset ") for line in traced), traced)

                os.getloadavg = lambda: (0.0, 0.0, 0.0)
                quiet_out = tmp / "quiet.json"
                rc = bench_suite.main(
                    [
                        "--preset",
                        "target-100x",
                        "--conversion-runs",
                        "2",
                        "--conversion-warmup",
                        "0",
                        "--weavon",
                        str(fake_candidate),
                        "--pandoc",
                        str(fake_oracle),
                        "--out",
                        str(quiet_out),
                    ]
                )
                self.assertEqual(rc, 0)
                quiet_rec = json.loads(quiet_out.read_text(encoding="utf-8"))
                self.assertFalse(quiet_rec["machine"]["busy_host"])
                self.assertIs(quiet_rec.get("publishable"), True)
                self.assertIs(quiet_rec["target_100x"].get("publishable"), True)
            finally:
                if orig_loadavg is not None:
                    os.getloadavg = orig_loadavg

    def test_verify_results_rejects_contradictory_output_equal_and_mode_mismatches(self) -> None:
        data = _make_valid_result()
        md_wl = next(w for w in data["workloads"] if w["id"] == "md-html")
        md_wl["tools"]["weavon"]["mode"] = "compat"
        md_wl["tools"]["weavon-native"] = copy.deepcopy(md_wl["tools"]["weavon"])
        md_wl["tools"]["weavon-native"]["tool"] = "weavon-native"
        md_wl["tools"]["weavon-native"]["mode"] = "native"
        md_wl["tools"]["weavon-native"]["command"] = [
            "weavon",
            "-f",
            "markdown",
            "-t",
            "html",
            "benchmarks/inputs/suite-1m.md",
        ]
        md_wl["native_comparison"] = bench_suite.compute_pair_comparison(
            md_wl["tools"]["weavon-native"],
            md_wl["tools"]["pandoc"],
            candidate_key="weavon-native",
            baseline_key="pandoc",
            check_output_equal=True,
        )
        md_wl["mode_comparison"] = bench_suite.compute_pair_comparison(
            md_wl["tools"]["weavon-native"],
            md_wl["tools"]["weavon"],
            candidate_key="weavon-native",
            baseline_key="weavon",
            check_output_equal=True,
        )
        data["workloads"] = [md_wl]
        data["settings"]["suites"] = ["conversion"]
        data["settings"]["mode"] = "both"
        data["settings"]["workloads"] = ["md-html"]
        self.assertEqual(verify_results.validate_result(data, root=ROOT), [])

        bad_hash = copy.deepcopy(data)
        bad_hash["workloads"][0]["tools"]["weavon-native"]["output_sha256"] = "0" * 64
        errs = verify_results.validate_result(bad_hash, root=ROOT)
        self.assertTrue(any("native_comparison" in e and "output_equal" in e for e in errs), errs)
        self.assertTrue(any("mode_comparison" in e and "output_equal" in e for e in errs), errs)

        compat_as_native = copy.deepcopy(data)
        compat_as_native["workloads"][0]["tools"]["weavon-native"]["command"] = list(
            compat_as_native["workloads"][0]["tools"]["weavon"]["command"]
        )
        compat_as_native["workloads"][0]["tools"]["weavon-native"]["mode"] = "compat"
        errs = verify_results.validate_result(compat_as_native, root=ROOT)
        self.assertTrue(any("weavon-native" in e and ("mode" in e or "--compat" in e) for e in errs), errs)

        flag_mismatch = copy.deepcopy(data)
        flag_mismatch["workloads"][0]["tools"]["weavon-native"]["command"] = list(
            flag_mismatch["workloads"][0]["tools"]["weavon"]["command"]
        )
        errs = verify_results.validate_result(flag_mismatch, root=ROOT)
        self.assertTrue(any("weavon-native" in e and "--compat" in e for e in errs), errs)

        missing_compat_flag = copy.deepcopy(data)
        missing_compat_flag["workloads"][0]["tools"]["weavon"]["command"] = [
            "weavon",
            "-f",
            "markdown",
            "-t",
            "html",
            "benchmarks/inputs/suite-1m.md",
        ]
        errs = verify_results.validate_result(missing_compat_flag, root=ROOT)
        self.assertTrue(any("tools[weavon]" in e and "--compat" in e for e in errs), errs)

        leaked_path = copy.deepcopy(data)
        leaked_path["tools"]["weavon"]["version"] = "weavon from /Users/NAME/bin/weavon"
        errs = verify_results.validate_result(leaked_path, root=ROOT)
        self.assertTrue(any("local machine path" in e for e in errs), errs)

        busy_pub = copy.deepcopy(data)
        busy_pub["machine"]["busy_host"] = True
        busy_pub["publishable"] = True
        errs = verify_results.validate_result(busy_pub, root=ROOT)
        self.assertTrue(any("publishable" in e for e in errs), errs)

    def test_pdf_cold_start_rejects_timed_output_divergence(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            fake_weavon = tmp / "weavon"
            fake_pandoc = tmp / "pandoc"
            counter = tmp / "count"
            fake_weavon.write_text(
                "#!/bin/sh\n"
                'if [ "$1" = "--version" ]; then\n'
                f'  n=$(cat "{counter}" 2>/dev/null || echo 0)\n'
                '  n=$((n + 1))\n'
                f'  printf "%s" "$n" > "{counter}"\n'
                f'  if [ "$n" -eq 1 ]; then printf "{FIXTURE_WEAVON}\\n"; '
                'elif [ "$n" -eq 2 ]; then printf "OK\\n"; '
                'else printf "XX\\n"; fi\n'
                "  exit 0\n"
                "fi\n"
                'out=""\n'
                'while [ $# -gt 0 ]; do if [ "$1" = "-o" ]; then out="$2"; shift 2; else shift; fi; done\n'
                'printf "%%PDF-1.4\\n1 0 obj\\n<< /Type /Page >>\\nendobj\\n%%%%EOF\\n" > "$out"\n',
                encoding="utf-8",
            )
            fake_pandoc.write_text("#!/bin/sh\nprintf 'pandoc 3.15\\n'\n", encoding="utf-8")
            fake_weavon.chmod(0o755)
            fake_pandoc.chmod(0o755)

            with self.assertRaisesRegex(RuntimeError, "Timed run .* output mismatch.*pdf-cold-start"):
                bench_suite.run_pdf_suite(
                    fake_weavon,
                    fake_pandoc,
                    None,
                    None,
                    runs=2,
                    warmup=0,
                    timeout=30.0,
                    env=bench_suite.clean_env(),
                    allow_missing=True,
                    root=ROOT,
                )

    def test_publication_requires_positive_evidence_when_flags_deleted(self) -> None:
        data = _make_valid_result()
        md_wl = next(w for w in data["workloads"] if w["id"] == "md-html")
        md_wl["tools"]["weavon"]["mode"] = "compat"
        data["workloads"] = [md_wl]
        data["settings"]["suites"] = ["conversion"]
        data["settings"]["mode"] = "compat"
        data["settings"]["workloads"] = ["md-html"]
        data["machine"]["busy_host"] = False
        data["settings"]["ghcrts_unset"] = True
        data["settings"]["arena_eligible_name"] = True
        data["publishable"] = True
        data["target_100x"] = bench_suite.summarize_target_100x(
            data["workloads"], data["machine"], data["settings"]
        )
        self.assertIs(data["target_100x"]["publishable"], True)
        self.assertEqual(verify_results.validate_result(data, root=ROOT), [])

        for label, mutator in (
            ("missing machine.busy_host", lambda d: d["machine"].pop("busy_host")),
            ("missing settings.ghcrts_unset", lambda d: d["settings"].pop("ghcrts_unset")),
            ("missing settings.arena_eligible_name", lambda d: d["settings"].pop("arena_eligible_name")),
        ):
            with self.subTest(label=label):
                mutated = copy.deepcopy(data)
                mutator(mutated)
                summary = bench_suite.summarize_target_100x(
                    mutated["workloads"], mutated["machine"], mutated["settings"]
                )
                self.assertIs(summary["publishable"], False)
                errs = verify_results.validate_result(mutated, root=ROOT)
                self.assertTrue(any("publishable" in e for e in errs), errs)

    def test_rss_omits_ratio_filters_zero_samples_and_validates_unavailable_when_unpublishable(self) -> None:
        zero_entry = bench_suite.build_tool_metrics(
            tool="weavon",
            version=FIXTURE_WEAVON,
            command=["weavon", "--compat=pandoc-3.15", "-f", "markdown", "-t", "html", "benchmarks/inputs/suite-1m.md"],
            input_record=bench_suite.input_metadata("benchmarks/inputs/suite-1m.md", ROOT),
            warmup=0,
            samples_ms=[10.0, 11.0, 12.0],
            peak_memory_samples_bytes=[0],
            output_bytes=100,
            output_sha256="e" * 64,
            extra={"peak_memory_method": "gnu-time", "mode": "compat"},
        )
        self.assertEqual(zero_entry["peak_memory_method"], "unavailable")
        self.assertIsNone(zero_entry["peak_memory_bytes"])
        self.assertEqual(zero_entry["peak_memory_samples_bytes"], [])

        base_entry = bench_suite.build_tool_metrics(
            tool="pandoc",
            version="pandoc 3.15",
            command=["pandoc", "-f", "markdown", "-t", "html", "benchmarks/inputs/suite-1m.md"],
            input_record=bench_suite.input_metadata("benchmarks/inputs/suite-1m.md", ROOT),
            warmup=0,
            samples_ms=[100.0, 110.0, 120.0],
            peak_memory_samples_bytes=[10_000_000, 10_000_000, 10_000_000],
            output_bytes=100,
            output_sha256="e" * 64,
        )
        comp = bench_suite.compute_pair_comparison(
            zero_entry,
            base_entry,
            candidate_key="weavon",
            baseline_key="pandoc",
            check_output_equal=True,
        )
        self.assertNotIn("rss_ratio", comp)

        data = _make_valid_result()
        md_wl = next(w for w in data["workloads"] if w["id"] == "md-html")
        md_wl["tools"]["weavon"] = zero_entry
        md_wl["tools"]["pandoc"] = base_entry
        md_wl["comparison"] = comp
        data["workloads"] = [md_wl]
        data["settings"]["suites"] = ["conversion"]
        data["settings"]["mode"] = "compat"
        data["settings"]["workloads"] = ["md-html"]
        data["machine"]["busy_host"] = False
        data["settings"]["ghcrts_unset"] = True
        data["settings"]["arena_eligible_name"] = True
        data["publishable"] = False
        self.assertEqual(verify_results.validate_result(data, root=ROOT), [])

        bad_pub = copy.deepcopy(data)
        bad_pub["publishable"] = True
        errs = verify_results.validate_result(bad_pub, root=ROOT)
        self.assertTrue(errs, "expected publishable=True with unavailable RSS to fail validation")

    def test_clean_env_and_suite_unset_weavon_compat(self) -> None:
        old = os.environ.get("WEAVON_COMPAT")
        try:
            os.environ["WEAVON_COMPAT"] = "pandoc"
            self.assertNotIn("WEAVON_COMPAT", bench_suite.clean_env())

            with tempfile.TemporaryDirectory() as tmp_str:
                tmp = pathlib.Path(tmp_str)
                trace = tmp / "compat.trace"
                fake_weavon = tmp / "weavon"
                fake_pandoc = tmp / "pandoc"
                fake_weavon.write_text(
                    "#!/bin/sh\n"
                    f'echo "${{WEAVON_COMPAT-unset}} $1" >> "{trace}"\n'
                    f'if [ "$1" = "--version" ]; then echo "{FIXTURE_WEAVON}"; exit 0; fi\n'
                    "printf '<h1>ok</h1><table></table>'\n",
                    encoding="utf-8",
                )
                fake_pandoc.write_text(
                    "#!/bin/sh\n"
                    'if [ "$1" = "--version" ]; then echo "upstream-pandoc 0.0"; exit 0; fi\n'
                    "printf '<h1>ok</h1><table></table>'\n",
                    encoding="utf-8",
                )
                fake_weavon.chmod(0o755)
                fake_pandoc.chmod(0o755)
                out_json = tmp / "out.json"
                rc = bench_suite.main(
                    [
                        "--preset",
                        "target-100x",
                        "--conversion-runs",
                        "2",
                        "--conversion-warmup",
                        "0",
                        "--weavon",
                        str(fake_weavon),
                        "--pandoc",
                        str(fake_pandoc),
                        "--out",
                        str(out_json),
                    ]
                )
                self.assertEqual(rc, 0)
                lines = trace.read_text(encoding="utf-8").splitlines()
                self.assertTrue(lines)
                self.assertTrue(all(line.startswith("unset ") for line in lines), lines)
        finally:
            if old is None:
                os.environ.pop("WEAVON_COMPAT", None)
            else:
                os.environ["WEAVON_COMPAT"] = old

    def test_find_local_path_leaks_checks_keys_and_unix_windows_paths(self) -> None:
        vol_path = "/" + "Volumes/External Drive/Private Project/input.pdf"
        samples = [
            ("dict key home path", {"/Users/NAME/secret": "clean"}),
            ("windows drive path", {"note": r"failed at D:\Private\job.pdf"}),
            ("mnt path", {"note": "failed at /mnt/work/private/file.pdf"}),
            ("private tmp path", {"note": "failed at /private/tmp/work/out.pdf"}),
            ("volume path with spaces", {"note": f"failed at {vol_path}"}),
        ]
        for label, payload in samples:
            with self.subTest(label=label):
                leaks = verify_results.find_local_path_leaks(payload)
                self.assertTrue(leaks, f"expected leak detection for {label}")

    def test_verify_results_enforces_effective_compat_mode_and_native_executable(self) -> None:
        data = _make_valid_result()
        md_wl = next(w for w in data["workloads"] if w["id"] == "md-html")
        md_wl["tools"]["weavon"]["mode"] = "compat"
        md_wl["tools"]["weavon-native"] = copy.deepcopy(md_wl["tools"]["weavon"])
        md_wl["tools"]["weavon-native"]["tool"] = "weavon-native"
        md_wl["tools"]["weavon-native"]["mode"] = "native"
        md_wl["tools"]["weavon-native"]["command"] = [
            "weavon",
            "-f",
            "markdown",
            "-t",
            "html",
            "benchmarks/inputs/suite-1m.md",
        ]
        md_wl["native_comparison"] = bench_suite.compute_pair_comparison(
            md_wl["tools"]["weavon-native"],
            md_wl["tools"]["pandoc"],
            candidate_key="weavon-native",
            baseline_key="pandoc",
            check_output_equal=True,
        )
        md_wl["mode_comparison"] = bench_suite.compute_pair_comparison(
            md_wl["tools"]["weavon-native"],
            md_wl["tools"]["weavon"],
            candidate_key="weavon-native",
            baseline_key="weavon",
            check_output_equal=True,
        )
        data["workloads"] = [md_wl]
        data["settings"]["suites"] = ["conversion"]
        data["settings"]["mode"] = "both"
        data["settings"]["workloads"] = ["md-html"]
        self.assertEqual(verify_results.validate_result(data, root=ROOT), [])

        after_ddash = copy.deepcopy(data)
        after_ddash["workloads"][0]["tools"]["weavon"]["command"] = [
            "weavon",
            "--compat=pandoc-3.15",
            "-f",
            "markdown",
            "-t",
            "html",
            "--",
            "--compat=native",
            "benchmarks/inputs/suite-1m.md",
        ]
        self.assertEqual(verify_results.validate_result(after_ddash, root=ROOT), [])

        bad_cases = [
            (
                "compat slot with --compat=native",
                lambda d: d["workloads"][0]["tools"]["weavon"].__setitem__(
                    "command", ["weavon", "--compat=native", "-f", "markdown", "-t", "html", "benchmarks/inputs/suite-1m.md"]
                ),
            ),
            (
                "compat slot with split --compat native",
                lambda d: d["workloads"][0]["tools"]["weavon"].__setitem__(
                    "command", ["weavon", "--compat", "native", "-f", "markdown", "-t", "html", "benchmarks/inputs/suite-1m.md"]
                ),
            ),
            (
                "compat slot overridden by trailing --compat=native",
                lambda d: d["workloads"][0]["tools"]["weavon"].__setitem__(
                    "command",
                    ["weavon", "--compat=pandoc-3.15", "--compat=native", "-f", "markdown", "-t", "html", "benchmarks/inputs/suite-1m.md"],
                ),
            ),
            (
                "compat slot with --compat after --",
                lambda d: d["workloads"][0]["tools"]["weavon"].__setitem__(
                    "command",
                    ["weavon", "-f", "markdown", "-t", "html", "--", "--compat=pandoc-3.15", "benchmarks/inputs/suite-1m.md"],
                ),
            ),
            (
                "native slot missing mode and invoking pandoc",
                lambda d: (
                    d["workloads"][0]["tools"]["weavon-native"].pop("mode"),
                    d["workloads"][0]["tools"]["weavon-native"]["command"].__setitem__(0, "pandoc"),
                ),
            ),
            (
                "native slot missing mode with weavon executable",
                lambda d: d["workloads"][0]["tools"]["weavon-native"].pop("mode"),
            ),
        ]
        for label, mutator in bad_cases:
            with self.subTest(label=label):
                mutated = copy.deepcopy(data)
                mutator(mutated)
                errs = verify_results.validate_result(mutated, root=ROOT)
                self.assertTrue(errs, f"expected validation failure for: {label}")


if __name__ == "__main__":
    unittest.main()
