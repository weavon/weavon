#!/usr/bin/env python3
from __future__ import annotations

import contextlib
import io
import json
import pathlib
import sys
import tempfile
import unittest
import urllib.error
from unittest import mock

BENCH_DIR = pathlib.Path(__file__).resolve().parent
if str(BENCH_DIR) not in sys.path:
    sys.path.insert(0, str(BENCH_DIR))

import breadth  # noqa: E402
import rivals  # noqa: E402

FAKE_QUARTO = """\
#!/bin/sh
[ "$1" = --version ] && { echo "q2 (quarto 2) 2.1.0"; exit 0; }
case "$6" in *.typst) echo "unknown suffix" >&2; exit 1 ;; esac
"$QUARTO_PANDOC" "$4" > "$6" || { echo "ERROR: $4" >&2; exit 1; }
"""
FAKE_CONVERTER = """\
#!/bin/sh
[ "$1" = --version ] || [ "${{0##*/}}" = pandoc ] || exit 1
case "$1" in
  --version) echo "{version}" ;;
  {broken}) exit 1 ;;
  rst) echo "{rst}" ;;
  org) echo "image: $PWD/quarto-pipeline_$$/icon.png" ;;
  docx|odt|pptx|epub) exit 1 ;;
  *) echo text ;;
esac
"""


def release(tag: str, published: str, name: str = "", prerelease: bool = False) -> dict:
    digest = "sha256:" + "0" * 64
    assets = [{"name": f"tool-{tag}-arm64-macOS.zip", "digest": digest}, {"name": f"tool-{tag}.deb", "digest": digest}]
    return {"tag_name": tag, "name": name or f"tool {tag}", "prerelease": prerelease, "draft": False, "published_at": published, "assets": assets}


def github(url: str) -> object:
    if "jgm/pandoc/releases" in url:
        return [release("3.9", "2026-01-01T00:00:00Z"), release("3.15", "2026-12-17T00:00:00Z")]
    if "quarto-dev/q2/releases" in url:
        return [release("nightly", "2026-12-23T00:00:00Z", "q2 nightly 2.0.56-nightly.20261223 (84d1e0d76)", prerelease=True), release("v2.0.55", "2026-12-22T00:00:00Z")]
    if "nightly.yml" in url:
        return {"workflow_runs": [{"created_at": "2026-12-23T07:00:00Z", "head_sha": "a" * 40, "id": 7, "actor": {"login": "person"}}]}
    raise AssertionError(url)


def speed(rows: dict, *versions: str) -> dict:
    return {
        "measured_utc": "2026-12-23T00:00:00Z", "machine": "cpu", "unit": "ms of CPU time",
        "weavon": {"version": "weavon 1", "sha256": "0"}, "rivals": [f"pandoc-{v}" for v in versions], "rows": rows,
    }


class RecordTest(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = pathlib.Path(folder.name)
        self.file = self.dir / "rivals.json"
        network = mock.patch("urllib.request.urlopen", side_effect=AssertionError("network"))
        network.start()
        self.addCleanup(network.stop)

    def main(self, *args: object, get: object = github) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(rivals, "fetch", get), contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = rivals.main(["--file", str(self.file), *map(str, args)])
        return code, out.getvalue(), err.getvalue()

    def program(self, name: str, text: str) -> pathlib.Path:
        path = self.dir / name
        path.write_text(text, encoding="utf-8")
        path.chmod(0o755)
        return path

    def record(self) -> dict:
        return json.loads(self.file.read_text(encoding="utf-8"))


class StoredRecordTest(unittest.TestCase):
    def test_the_record_of_the_repository_is_valid_and_has_no_private_path(self):
        text = rivals.RECORD.read_text(encoding="utf-8")
        self.assertEqual(list(rivals.problems(json.loads(text))), [])
        self.assertNotIn("/Users/", text)
        self.assertNotIn(str(pathlib.Path.home()), text)


class UpdateTest(RecordTest):
    def test_an_update_stores_the_releases_and_the_nightly_builds(self):
        self.assertEqual(self.main("update")[0], 0)
        record = self.record()
        self.assertEqual([r["version"] for r in record["pandoc"]["releases"]], ["3.15", "3.9"])
        self.assertEqual([r["version"] for r in record["quarto"]["releases"]], ["2.0.56-nightly.20261223", "2.0.55"])
        self.assertEqual(list(record["pandoc"]["releases"][0]["assets"]), ["tool-3.15-arm64-macOS.zip"])
        self.assertEqual(record["pandoc"]["nightlies"], [{"date": "2026-12-23T07:00:00Z", "commit": "a" * 40, "run": 7}])

    def test_an_update_keeps_the_results(self):
        rivals.store(self.file, rivals.empty_record() | {"speed": speed({}, "3.15")})
        self.main("update")
        self.assertEqual(self.record()["speed"]["rivals"], ["pandoc-3.15"])

    def test_an_update_without_a_network_does_not_change_the_record(self):
        self.main("update")
        before = self.file.read_bytes()

        def offline(url: str) -> object:
            raise urllib.error.URLError("no route to host")

        code, _, err = self.main("update", get=offline)
        self.assertEqual((code, self.file.read_bytes()), (3, before))
        self.assertIn("the record did not change", err)

    def test_the_check_opens_no_connection(self):
        self.main("update")
        self.assertEqual(self.main("check", get=rivals.fetch)[0], 0)

    def test_a_record_that_is_not_valid_is_an_error(self):
        nightly = {"releases": [], "nightlies": [{"date": "2026-01-01", "commit": "x"}]}
        for change in ({"schema_version": 2}, {"extra": 1}, {"checked_utc": "today"}, {"pandoc": nightly}):
            self.file.write_text(json.dumps(rivals.empty_record() | change), encoding="utf-8")
            self.assertEqual(self.main("check")[0], 2, change)
        self.file.write_text("{", encoding="utf-8")
        self.assertEqual(self.main("check")[0], 2)


class AlertTest(RecordTest):
    def alerts(self, **change: object) -> list[str]:
        return list(rivals.alerts(rivals.empty_record() | change))

    def test_a_release_without_a_result_gives_an_alert(self):
        releases = [{"version": "3.9", "published": "2026-01-01"}, {"version": "3.15", "published": "2026-12-17"}]
        pandoc = {"releases": releases, "nightlies": []}
        self.assertEqual(self.alerts(pandoc=pandoc, speed=speed({}, "3.9")), ["Pandoc 3.15 has no speed result. Run breadth.py run --pandoc with it"])
        self.assertEqual(self.alerts(pandoc=pandoc, speed=speed({}, "3.9", "3.15")), [])

    def test_a_row_where_pandoc_catches_up_gives_an_alert(self):
        rows = {
            "read:slow": {"weavon": 100, "pandoc-3.9": 250, "pandoc-3.15": 90},
            "read:close": {"weavon": 100, "pandoc-3.9": 190, "pandoc-3.15": 185},
            "read:gain": {"weavon": 100, "pandoc-3.9": 500, "pandoc-3.15": 400},
            "read:safe": {"weavon": 100, "pandoc-3.9": 9000, "pandoc-3.15": 5000},
            "read:only-pandoc": {"pandoc-3.9": 9, "pandoc-3.15": 5},
        }
        self.assertEqual(self.alerts(speed=speed(rows, "3.15", "3.9")), [
            "read:close: Weavon is only 1.90 times as fast as pandoc-3.9",
            "read:close: Weavon is only 1.85 times as fast as pandoc-3.15",
            "read:gain: pandoc-3.15 needs 20% less than pandoc-3.9, ratio 4.00",
            "read:slow: pandoc-3.15 is faster than Weavon, ratio 0.90",
            "read:slow: pandoc-3.15 needs 64% less than pandoc-3.9, ratio 0.90",
        ])

    def test_strict_gives_exit_code_1_for_an_alert(self):
        self.main("update")
        self.assertEqual(self.main("check")[0], 0)
        self.assertEqual(self.main("check", "--strict")[0], 1)


class SpeedTest(RecordTest):
    def result(self, name: str, sha256: str, counted: bool, **tools: dict) -> pathlib.Path:
        path = self.dir / name
        jobs = [{"id": f"read:{name}", "suite": "matrix", "scale": 50, "tools": {
            key.replace("_", "-"): {"cpu_ms": [2.0, 1.0, 9.0], **({"instructions": [2_000_000, 1_000_000, 9_000_000]} if counted else {}), **tool}
            for key, tool in tools.items()
        }}]
        path.write_text(json.dumps({
            "kind": breadth.KIND, "schema_version": breadth.SCHEMA_VERSION, "measured_utc": "2026-12-23T00:00:00Z",
            "machine": {"cpu_model": "cpu"}, "jobs": jobs,
            "tools": {"weavon": {"version": "weavon 1", "sha256": sha256}, "pandoc-3.15": {"version": "pandoc 3.15", "sha256": "1"}},
        }), encoding="utf-8")
        return path

    def test_the_results_of_one_program_go_into_one_record(self):
        both = {"weavon": {}, "pandoc-3.15": {}}
        code, _, err = self.main("record", self.result("a", "0", True, **both), self.result("b", "0", True, **both, empty_program={}))
        self.assertEqual(code, 0, err)
        found = self.record()["speed"]
        self.assertEqual(found["unit"], "million instructions")
        self.assertEqual(found["rows"], {"read:a x50": {"weavon": 2.0, "pandoc-3.15": 2.0}, "read:b x50": {"weavon": 2.0, "pandoc-3.15": 2.0}})

    def test_a_system_without_instruction_counts_stores_times(self):
        self.main("record", self.result("a", "0", False, **{"weavon": {}, "pandoc-3.15": {}}))
        self.assertEqual(self.record()["speed"]["unit"], "ms of CPU time")

    def test_a_tool_with_an_error_is_not_in_the_row(self):
        self.main("record", self.result("a", "0", True, **{"weavon": {}, "pandoc-3.15": {"error": "exit code 1"}}))
        self.assertEqual(self.record()["speed"]["rows"], {})

    def test_results_of_two_programs_are_an_error(self):
        code, _, err = self.main("record", self.result("a", "0", True, weavon={}), self.result("b", "1", True, weavon={}))
        self.assertEqual((code, self.file.exists()), (2, False))
        self.assertIn("different Weavon programs", err)


class QuartoTest(RecordTest):
    def test_each_format_has_a_state(self):
        q2 = self.program("q2", FAKE_QUARTO)
        weavon = self.program("weavon", FAKE_CONVERTER.format(version="weavon 9.1", broken="plain", rst="a"))
        pandoc = self.program("pandoc", FAKE_CONVERTER.format(version="pandoc 3.14", broken="none", rst="b"))
        code, _, err = self.main("quarto", "--q2", q2, "--weavon", weavon, "--pandoc", pandoc)
        self.assertEqual(code, 0, err)
        found = self.record()["quarto_compatibility"]
        self.assertEqual((found["quarto"], found["weavon"], found["pandoc"]), ("2.1.0", "weavon 9.1", "pandoc 3.14"))
        states = found["formats"]
        self.assertEqual({name: states[name] for name in ("json", "typst", "rst", "plain", "docx", "org")}, {
            "json": "equal", "typst": "equal", "rst": "different", "plain": "failed", "docx": "not supported", "org": "equal",
        })
        self.assertIn("Quarto 2.1.0 fails to write plain with Weavon", self.main("check")[1])

    def test_a_converter_that_is_not_weavon_is_an_error(self):
        pandoc = self.program("pandoc", FAKE_CONVERTER.format(version="pandoc 3.14", broken="none", rst="b"))
        code, _, err = self.main("quarto", "--q2", self.program("q2", FAKE_QUARTO), "--weavon", pandoc, "--pandoc", pandoc)
        self.assertEqual((code, self.file.exists()), (2, False))
        self.assertIn("is not Weavon", err)


if __name__ == "__main__":
    unittest.main()
