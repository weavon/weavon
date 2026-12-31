"""Unit tests for tools/bench/pdf_engines.py."""

from __future__ import annotations

import argparse
import os
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import pdf_engines  # noqa: E402


def _make_script(path: Path, body: str) -> Path:
    path.write_text("#!/bin/sh\n" + body, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return path


class PdfEnginesTests(unittest.TestCase):
    def test_parse_rss_mib_supports_marker_darwin_and_linux(self) -> None:
        self.assertAlmostEqual(pdf_engines.parse_rss_mib("WEAVON_MAXRSS_KB=10240\n", "Linux"), 10.0)
        self.assertAlmostEqual(
            pdf_engines.parse_rss_mib("  10485760  maximum resident set size\n", "Darwin"),
            10.0,
        )
        self.assertAlmostEqual(
            pdf_engines.parse_rss_mib("\tMaximum resident set size (kbytes): 20480\n", "Linux"),
            20.0,
        )
        self.assertIsNone(pdf_engines.parse_rss_mib("unrelated output\n", "Linux"))

    def test_rejects_invalid_explicit_binary_path(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            missing = Path(td) / "no-such-bin"
            with self.assertRaises(SystemExit) as ctx:
                pdf_engines.find_executable(str(missing), [], "weavon")
            self.assertIn("--weavon", str(ctx.exception))

    def test_rejects_weavon_alias_as_pandoc(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            fake_pandoc = _make_script(
                Path(td) / "pandoc",
                'printf "pandoc 3.13\\nweavon 0.2.0 (compatible with Pandoc 3.13)\\n"\n',
            )
            with self.assertRaises(SystemExit) as ctx:
                pdf_engines.find_upstream_pandoc(str(fake_pandoc))
            self.assertIn("Weavon", str(ctx.exception))

            with mock.patch.dict(os.environ, {"WEAVON_ORACLE_PANDOC": str(fake_pandoc), "PATH": td}, clear=False):
                found, reason = pdf_engines.find_upstream_pandoc(None)
            self.assertIsNone(found)
            self.assertIsNotNone(reason)
            self.assertIn("Weavon alias", reason or "")

    def test_accepts_upstream_pandoc_with_weavon_in_data_dir_and_skips_earlier_alias(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            shim_dir = Path(td) / "shim"
            real_dir = Path(td) / "real"
            shim_dir.mkdir()
            real_dir.mkdir()
            _make_script(
                shim_dir / "pandoc",
                'printf "pandoc 3.13\\nweavon 0.2.0 (compatible with Pandoc 3.13)\\n"\n',
            )
            real_pandoc = _make_script(
                real_dir / "pandoc",
                'printf "pandoc 3.13\\nFeatures: +server +lua\\nUser data directory: /tmp/weavon-review-data\\n"\n',
            )
            self.assertFalse(pdf_engines.is_weavon_binary(real_pandoc))
            path_val = os.pathsep.join([str(shim_dir), str(real_dir)])
            with mock.patch.dict(os.environ, {"WEAVON_ORACLE_PANDOC": "", "PATH": path_val}, clear=False):
                found, reason = pdf_engines.find_upstream_pandoc(None)
            self.assertEqual(found, real_pandoc.resolve())
            self.assertIsNone(reason)

    def test_validates_pdf_output_on_every_timed_run(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            count_file = td_path / "count"
            flaky_weavon = _make_script(
                td_path / "weavon",
                f"""if [ "$1" = "--version" ]; then
  echo "weavon 0.2.0"
  exit 0
fi
out=""
while [ $# -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    shift
    out="$1"
  fi
  shift
done
n=$(cat "{count_file}" 2>/dev/null || echo 0)
n=$((n + 1))
echo "$n" > "{count_file}"
if [ "$n" -eq 1 ]; then
  printf '%%PDF-1.7\\n1 0 obj << /Type /Page >> endobj\\n%%%%EOF\\n' > "$out"
fi
""",
            )
            args = argparse.Namespace(
                weavon=str(flaky_weavon),
                pandoc=None,
                typst=None,
                tectonic=None,
                runs=2,
                warmup=0,
                rss_runs=1,
                timeout=10,
                json_out=None,
            )
            with mock.patch.dict(os.environ, {"WEAVON_ORACLE_PANDOC": "", "PATH": "/usr/bin:/bin"}, clear=False):
                with self.assertRaises(RuntimeError) as ctx:
                    pdf_engines.run_benchmark(args)
            self.assertIn("did not produce", str(ctx.exception))

    def test_skips_rss_probes_cleanly_when_usr_bin_time_missing(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            fake_weavon = _make_script(
                td_path / "weavon",
                """if [ "$1" = "--version" ]; then
  echo "weavon 0.2.0"
  exit 0
fi
out=""
while [ $# -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    shift
    out="$1"
  fi
  shift
done
printf '%%PDF-1.7\\n1 0 obj << /Type /Page >> endobj\\n%%%%EOF\\n' > "$out"
""",
            )
            args = argparse.Namespace(
                weavon=str(fake_weavon),
                pandoc=None,
                typst=None,
                tectonic=None,
                runs=1,
                warmup=0,
                rss_runs=1,
                timeout=10,
                json_out=None,
            )
            orig_is_file = Path.is_file

            def fake_is_file(self_path: Path) -> bool:
                if str(self_path) == "/usr/bin/time":
                    return False
                return orig_is_file(self_path)

            with (
                mock.patch.dict(os.environ, {"WEAVON_ORACLE_PANDOC": "", "PATH": "/usr/bin:/bin"}, clear=False),
                mock.patch.object(Path, "is_file", fake_is_file),
            ):
                report = pdf_engines.run_benchmark(args)
            short = report["results"]["short-note"]["weavon-embedded"]
            self.assertIsNone(short["peak_rss_mib"])
            self.assertEqual(short["pdf_pages"], 1)

    def test_warmup_zero_records_pdf_metadata(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            fake_weavon = _make_script(
                td_path / "weavon",
                """if [ "$1" = "--version" ]; then
  echo "weavon 0.2.0"
  exit 0
fi
out=""
while [ $# -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    shift
    out="$1"
  fi
  shift
done
printf '%%PDF-1.7\\n1 0 obj << /Type /Page >> endobj\\n%%%%EOF\\n' > "$out"
""",
            )
            args = argparse.Namespace(
                weavon=str(fake_weavon),
                pandoc=None,
                typst=None,
                tectonic=None,
                runs=1,
                warmup=0,
                rss_runs=1,
                timeout=10,
                json_out=None,
            )
            with mock.patch.dict(os.environ, {"WEAVON_ORACLE_PANDOC": "", "PATH": "/usr/bin:/bin"}, clear=False):
                report = pdf_engines.run_benchmark(args)
            short = report["results"]["short-note"]["weavon-embedded"]
            self.assertGreater(short["pdf_bytes"], 10)
            self.assertEqual(short["pdf_pages"], 1)

    def test_run_benchmark_strips_weavon_compat_and_ghcrts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            trace_file = td_path / "env.trace"
            fake_weavon = _make_script(
                td_path / "weavon",
                f"""printf '%s|%s|%s|%s|%s\\n' "${{WEAVON_COMPAT-unset}}" "${{weavon_compat-unset}}" "${{GHCRTS-unset}}" "${{ghcrts-unset}}" "$1" >> "{trace_file}"
if [ "$1" = "--version" ]; then
  echo "weavon 0.2.0"
  exit 0
fi
if [ -n "${{WEAVON_COMPAT:-}}" ] || [ -n "${{weavon_compat:-}}" ]; then
  echo "pandoc compat mode rejects --pdf-engine=embedded" >&2
  exit 6
fi
out=""
while [ $# -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    shift
    out="$1"
  fi
  shift
done
printf '%%PDF-1.7\\n1 0 obj << /Type /Page >> endobj\\n%%%%EOF\\n' > "$out"
""",
            )
            args = argparse.Namespace(
                weavon=str(fake_weavon),
                pandoc=None,
                typst=None,
                tectonic=None,
                runs=1,
                warmup=0,
                rss_runs=1,
                timeout=10,
                json_out=None,
            )
            patched_env = {
                "WEAVON_COMPAT": "pandoc",
                "weavon_compat": "pandoc",
                "GHCRTS": "-M3g",
                "ghcrts": "-M3g",
                "WEAVON_ORACLE_PANDOC": "",
                "PATH": "/usr/bin:/bin",
            }
            with mock.patch.dict(os.environ, patched_env, clear=False):
                report = pdf_engines.run_benchmark(args)
            self.assertEqual(report["results"]["short-note"]["weavon-embedded"]["pdf_pages"], 1)
            self.assertEqual(report["results"]["tech-report"]["weavon-embedded"]["pdf_pages"], 1)
            lines = trace_file.read_text(encoding="utf-8").splitlines()
            expected_doc_calls = 2 if Path("/usr/bin/time").is_file() else 1
            short_calls = [line for line in lines if line.endswith("short-note.md")]
            tech_calls = [line for line in lines if line.endswith("tech-report.md")]
            self.assertEqual(len(short_calls), expected_doc_calls, lines)
            self.assertEqual(len(tech_calls), expected_doc_calls, lines)
            for line in lines:
                self.assertTrue(line.startswith("unset|unset|unset|unset|"), line)

    def test_cli_validation_rejects_bad_timeout_and_rss_runs(self) -> None:
        for flag in (["--timeout", "0"], ["--rss-runs", "0"], ["--warmup", "-1"], ["--runs", "0"]):
            with self.assertRaises(SystemExit) as ctx:
                pdf_engines.main(flag)
            self.assertEqual(ctx.exception.code, 2)

    @unittest.skipUnless(os.name == "posix", "POSIX process groups")
    def test_timeout_kills_spawned_child_process_group(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            pid_file = Path(td) / "child.pid"
            script = _make_script(
                Path(td) / "hang.sh",
                f'sleep 30 &\necho $! > "{pid_file}"\nwait\n',
            )
            with self.assertRaises(subprocess.TimeoutExpired):
                pdf_engines.measure_wall_ms([str(script)], dict(os.environ), timeout=1)
            time.sleep(0.15)
            self.assertTrue(pid_file.is_file())
            child_pid = int(pid_file.read_text(encoding="utf-8").strip())
            alive = True
            try:
                os.kill(child_pid, 0)
            except ProcessLookupError:
                alive = False
            self.assertFalse(alive, f"grandchild pid {child_pid} survived timeout")


if __name__ == "__main__":
    unittest.main()
