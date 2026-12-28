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

OLD, NEW = "3.9", "3.15"
QUARTO = "2.0.55"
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
  json) echo '{{"pandoc-api-version":[{rst}],"meta":{{}},"blocks":[]}}' ;;
  docx|odt|pptx|epub) exit 1 ;;
  *) echo text ;;
esac
"""


def release(tag: str, published: str, name: str = "", prerelease: bool = False) -> dict:
    names = (f"tool-{tag}-arm64-macOS.pkg", f"tool-{tag}-x86_64-macOS.zip", f"tool-{tag}-arm64-macOS.zip")
    assets = [{"name": name, "digest": f"sha256:{index}" + "0" * 63} for index, name in enumerate(names)]
    return {"tag_name": tag, "name": name or f"tool {tag}", "prerelease": prerelease, "draft": False, "published_at": published, "assets": assets}


def github(url: str) -> object:
    if "jgm/pandoc/releases" in url:
        return [release(OLD, "2026-01-01T00:00:00Z"), release(NEW, "2026-12-17T00:00:00Z")]
    if "quarto-dev/q2/releases" in url:
        return [release("nightly", "2026-12-23T00:00:00Z", "q2 nightly 2.0.56-nightly.20261223 (84d1e0d76)", prerelease=True), release(f"v{QUARTO}", "2026-12-22T00:00:00Z")]
    if "nightly.yml" in url:
        return {"workflow_runs": [{"created_at": "2026-12-23T07:00:00Z", "head_sha": "a" * 40, "id": 7, "actor": {"login": "person"}}]}
    raise AssertionError(url)


def speed(ratios: dict, failures: tuple[str, ...] = ()) -> dict:
    return {
        "measured_utc": "2026-12-23T00:00:00Z", "machine": "cpu", "weavon": {"version": QUARTO, "sha256": "0"},
        "ratios": ratios, "failures": list(failures),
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
        self.assertEqual([r["version"] for r in record["pandoc"]["releases"]], [NEW, OLD])
        self.assertEqual([r["version"] for r in record["quarto"]["releases"]], ["2.0.56-nightly.20261223", QUARTO])
        self.assertEqual(record["pandoc"]["releases"][0]["macos_arm64_archive_sha256"], "2" + "0" * 63)
        self.assertEqual(record["pandoc"]["nightlies"], [{"date": "2026-12-23T07:00:00Z", "commit": "a" * 40, "run": 7}])

    def test_an_update_keeps_the_results(self):
        rivals.store(self.file, rivals.empty_record() | {"speed": speed({"read:a": {NEW: 8.5}})})
        self.main("update")
        self.assertEqual(self.record()["speed"]["ratios"], {"read:a": {NEW: 8.5}})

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
        releases = [{"version": OLD, "published": "2026-01-01"}, {"version": NEW, "published": "2026-12-17"}]
        pandoc = {"releases": releases, "nightlies": []}
        self.assertEqual(self.alerts(pandoc=pandoc, speed=speed({"read:a": {OLD: 9}})), [f"Pandoc {NEW} has no speed result. Run breadth.py run --pandoc with it"])
        self.assertEqual(self.alerts(pandoc=pandoc, speed=speed({"read:a": {OLD: 9, NEW: 9}})), [])
        self.assertEqual(self.alerts(pandoc=pandoc, speed=speed({"pdf:book": {f"{NEW}+typst": 9}})), [])

    def test_a_row_where_pandoc_catches_up_gives_an_alert(self):
        ratios = {
            "read:slow": {OLD: 2.5, NEW: 0.9},
            "read:gain": {NEW: 4.0, OLD: 5.0},
            "read:noise": {OLD: 4.2, NEW: 4.0},
            "read:safe": {OLD: 90.0, NEW: 50.0},
        }
        self.assertEqual(self.alerts(speed=speed(ratios)), [
            f"read:gain: the ratio went from 5.00 to 4.00 with {NEW}",
            f"read:slow: the ratio to {NEW} is 0.90",
        ])

    def test_a_pdf_engine_is_compared_only_with_itself(self):
        ratios = {f"{OLD}+tectonic": 8.0, f"{OLD}+typst": 2.6, f"{NEW}+tectonic": 7.0, f"{NEW}+typst": 2.5}
        self.assertEqual(self.alerts(speed=speed({"pdf:book": ratios})), [])
        self.assertEqual(self.alerts(speed=speed({"pdf:book": ratios | {f"{NEW}+typst": 2.1}})), [f"pdf:book: the ratio went from 2.60 to 2.10 with {NEW}+typst"])

    def test_a_failure_of_weavon_gives_an_alert(self):
        self.assertEqual(self.alerts(speed=speed({"read:a": {NEW: 9}}, ("read:b x50: exit code 1",))), ["Weavon fails in read:b x50: exit code 1"])

    def test_strict_gives_exit_code_1_for_an_alert(self):
        self.main("update")
        self.assertEqual(self.main("check")[0], 0)
        self.assertEqual(self.main("check", "--strict")[0], 1)


class SpeedTest(RecordTest):
    def result(self, name: str, *jobs: dict, sha256: str = "0") -> pathlib.Path:
        path = self.dir / name
        path.write_text(json.dumps({
            "kind": breadth.KIND, "schema_version": breadth.SCHEMA_VERSION, "measured_utc": "2026-12-23T00:00:00Z",
            "machine": {"cpu_model": "cpu"}, "jobs": jobs, "tools": {"weavon": {"version": f"weavon {QUARTO} (x)", "sha256": sha256}},
        }), encoding="utf-8")
        return path

    @staticmethod
    def job(name: str, scale: int = 50, **cpu: float | str) -> dict:
        tools = {
            key: {"error": value} if isinstance(value, str) else {"cpu_ms": [value], "output_bytes": 1, "output_sha256": ""}
            for key, value in cpu.items()
        }
        return {"id": name, "suite": "matrix", "scale": scale, "tools": tools}

    def record_speed(self, *paths: pathlib.Path) -> dict:
        code, _, err = self.main("record", *paths)
        self.assertEqual(code, 0, err)
        return self.record()["speed"]

    def test_the_lowest_ratio_of_all_scales_and_files_is_the_ratio_of_a_job(self):
        old, new = f"pandoc-{OLD}", f"pandoc-{NEW}"
        first = self.result("1", self.job("read:a", **{"weavon": 2.0, old: 20.0}), self.job("read:a", 200, **{"weavon": 2.0, old: 9.0}))
        second = self.result("2", self.job("read:a", **{"weavon": 4.0, new: 12.0}), self.job("pdf:b", **{"weavon": 1.0, f"{new}+typst": 3.0}))
        for paths in ((first, second), (second, first)):
            self.assertEqual(self.record_speed(*paths)["ratios"], {"read:a": {OLD: 4.5, NEW: 3.0}, "pdf:b": {f"{NEW}+typst": 3.0}})
        self.assertEqual(self.record()["speed"]["weavon"]["version"], QUARTO)

    def test_a_failure_of_weavon_stays_in_the_record(self):
        new = f"pandoc-{NEW}"
        found = self.record_speed(self.result("1", self.job("read:a", **{"weavon": "exit code 1", new: 1.0}), self.job("read:b", **{"weavon": 1.0, new: 9.0})))
        self.assertEqual((found["failures"], list(found["ratios"])), (["read:a x50: exit code 1"], ["read:b"]))

    def test_a_result_without_a_ratio_is_an_error(self):
        code, _, err = self.main("record", self.result("1", self.job("read:a", **{"weavon": 1.0, f"pandoc-{NEW}": "time limit"})))
        self.assertEqual((code, self.file.exists()), (2, False))
        self.assertIn("speed has no date, no Weavon program, no ratios", err)

    def test_results_of_two_programs_are_an_error(self):
        job = self.job("read:a", weavon=1.0)
        code, _, err = self.main("record", self.result("a", job), self.result("b", job, sha256="1"))
        self.assertEqual((code, self.file.exists()), (2, False))
        self.assertIn("different Weavon programs", err)


class QuartoTest(RecordTest):
    def test_each_format_has_a_state(self):
        q2 = self.program("q2", FAKE_QUARTO)
        weavon = self.program("weavon", FAKE_CONVERTER.format(version=f"weavon {NEW}", broken="plain", rst="1"))
        pandoc = self.program("pandoc", FAKE_CONVERTER.format(version=f"pandoc {OLD}", broken="none", rst="2"))
        code, _, err = self.main("quarto", "--q2", q2, "--weavon", weavon, "--pandoc", pandoc)
        self.assertEqual(code, 0, err)
        found = self.record()["quarto_compatibility"]
        self.assertEqual((found["quarto"], found["weavon"], found["pandoc"]), ("2.1.0", NEW, OLD))
        states = found["formats"]
        self.assertEqual({name: states[name] for name in ("json", "typst", "rst", "plain", "docx", "org")}, {
            "json": "different", "typst": "equal", "rst": "different", "plain": "failed", "docx": "not supported", "org": "equal",
        })
        self.assertIn("Quarto 2.1.0 fails to write plain with Weavon", self.main("check")[1])

    def test_a_converter_that_is_not_weavon_is_an_error(self):
        pandoc = self.program("pandoc", FAKE_CONVERTER.format(version=f"pandoc {OLD}", broken="none", rst="2"))
        code, _, err = self.main("quarto", "--q2", self.program("q2", FAKE_QUARTO), "--weavon", pandoc, "--pandoc", pandoc)
        self.assertEqual((code, self.file.exists()), (2, False))
        self.assertIn("is not Weavon", err)


if __name__ == "__main__":
    unittest.main()
