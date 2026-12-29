from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
RUN = HERE.parent / "run.py"
sys.path.insert(0, str(HERE.parent))
import corpus  # noqa: E402
import run  # noqa: E402

FAKE_WEAVON = """\
import json, os, sys
args = sys.argv[1:]
if args == ["--version"]:
    print("weavon fake")
    sys.exit(0)
to = args[args.index("-t") + 1]
source = next(a for i, a in enumerate(args) if not a.startswith("-") and args[i - 1] not in ("-f", "-t", "-o"))
tree = json.loads(open(source, encoding="utf-8").read())
if to == "json":
    sys.exit(3) if os.environ.get("PLANT_FAIL") else print(json.dumps(tree))
    sys.exit(0)
if to != "markdown" and os.environ.get("PLANT_DROP_TABLES"):
    tree["blocks"] = [block for block in tree["blocks"] if block["t"] != "Table"]
open(args[args.index("-o") + 1], "w", encoding="utf-8").write(json.dumps(tree))
"""


def para(*words: str) -> dict:
    inlines: list[dict] = []
    for word in words:
        inlines += [{"t": "Space"}] if inlines else []
        inlines.append({"t": "Str", "c": word})
    return {"t": "Para", "c": inlines}


def table(*cells: str) -> dict:
    row = [["", [], []], [[["", [], []], {"t": "AlignDefault"}, 1, 1, [{"t": "Plain", "c": [{"t": "Str", "c": cell}]}]] for cell in cells]]
    return {"t": "Table", "c": [["", [], []], [None, []], [], [["", [], []], []], [[["", [], []], 0, [], [row]]], [["", [], []], []]]}


def doc(*blocks: dict, meta: dict | None = None) -> dict:
    return {"pandoc-api-version": [1, 23, 1, 2], "meta": meta or {}, "blocks": list(blocks)}


def link(url: str, *inlines: dict) -> dict:
    return {"t": "Link", "c": [["", [], []], list(inlines), [url, ""]]}


DOCUMENT = doc(para("one", "two", "three"), table("four", "five"), para("six"))
REPOSITORY_ONLY = {"files": 0, "errors": 0, "text": None, "structure": None}


class RoundTripRunTest(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory(prefix="weavon-roundtrip-test-")
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.weavon = self.tmp / "weavon"
        self.weavon.write_text(f"#!{sys.executable}\n{FAKE_WEAVON}", encoding="utf-8")
        self.weavon.chmod(0o755)
        (self.tmp / "doc.docx").write_text(json.dumps(DOCUMENT), encoding="utf-8")
        (self.tmp / "doc.md").write_text(json.dumps(DOCUMENT), encoding="utf-8")
        self.files = self.tmp / "files.txt"
        self.files.write_text("docx doc.docx\nmarkdown doc.md\n", encoding="utf-8")

    def run_suite(self, out: str, *extra: str, **plants: str) -> tuple[subprocess.CompletedProcess, dict]:
        env = {key: value for key, value in os.environ.items() if not key.startswith("PLANT_")} | plants
        argv = [sys.executable, "-B", str(RUN), "--weavon", str(self.weavon), "--out", str(self.tmp / out)]
        proc = subprocess.run(
            [*argv, "--files", str(self.files), "--root", str(self.tmp), *extra], env=env, capture_output=True, text=True
        )
        result = json.loads((self.tmp / out).read_text(encoding="utf-8")) if (self.tmp / out).exists() else {}
        return proc, result

    def test_a_lossless_writer_scores_100(self) -> None:
        proc, result = self.run_suite("clean.json")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(
            result["summary"]["docx"],
            {"files": 1, "errors": 0, "text": 100.0, "structure": 100.0, "repository": {"files": 1, "errors": 0, "text": 100.0, "structure": 100.0}, "synthetic": REPOSITORY_ONLY},
        )
        self.assertIn("docx       all            1      0  100.0     100.0", proc.stdout)
        self.assertIn("docx       repository     1      0  100.0     100.0", proc.stdout)
        self.assertNotIn("synthetic", proc.stdout)

    def test_a_planted_writer_loss_lowers_the_scores_of_that_format_only(self) -> None:
        proc, result = self.run_suite("lossy.json", PLANT_DROP_TABLES="1")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        docx = next(row for row in result["files"] if row["format"] == "docx")
        self.assertEqual(docx["changed"], {"Table": [1, 0]})
        self.assertLess(result["summary"]["docx"]["structure"], 100.0)
        self.assertLess(result["summary"]["docx"]["text"], 100.0)
        self.assertEqual(result["summary"]["markdown"]["structure"], 100.0)

    def test_a_lower_score_than_the_baseline_exits_1(self) -> None:
        self.run_suite("baseline.json")
        baseline = str(self.tmp / "baseline.json")
        proc, _ = self.run_suite("same.json", "--baseline", baseline)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        proc, _ = self.run_suite("lossy.json", "--baseline", baseline, PLANT_DROP_TABLES="1")
        self.assertEqual(proc.returncode, 1)
        self.assertIn("docx: the structure score", proc.stderr)

    def test_a_different_file_count_than_the_baseline_exits_1(self) -> None:
        self.run_suite("baseline.json")
        self.files.write_text("docx doc.docx\ndocx doc.docx\nmarkdown doc.md\n", encoding="utf-8")
        proc, _ = self.run_suite("more.json", "--baseline", str(self.tmp / "baseline.json"))
        self.assertEqual(proc.returncode, 1)
        self.assertIn("docx: 2 files, the baseline has 1", proc.stderr)

    def test_a_failed_conversion_scores_0_and_is_not_a_match(self) -> None:
        proc, result = self.run_suite("failed.json", PLANT_FAIL="1")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(result["summary"]["docx"]["repository"], {"files": 1, "errors": 1, "text": 0.0, "structure": 0.0})
        self.assertIn("exit code 3", result["files"][0]["error"])

    def test_a_different_sample_of_the_same_size_needs_its_own_scores(self) -> None:
        sample = str(self.tmp / "sample.json")
        self.run_suite("original.json", "--summary-out", sample)
        (self.tmp / "other.docx").write_text(json.dumps(DOCUMENT), encoding="utf-8")
        self.files.write_text("docx other.docx\nmarkdown doc.md\n", encoding="utf-8")
        for name in ("original.json", "sample.json"):
            proc, _ = self.run_suite("new.json", "--baseline", str(self.tmp / name))
            self.assertEqual(proc.returncode, 1)
            self.assertIn("different inputs", proc.stderr)

    def test_replay_catches_a_loss_on_a_document_no_longer_sampled(self) -> None:
        self.run_suite("original.json")
        (self.tmp / "other.docx").write_text(json.dumps(doc(para("new"))), encoding="utf-8")
        self.files.write_text("docx other.docx\nmarkdown doc.md\n", encoding="utf-8")
        sample = str(self.tmp / "sample.json")
        self.run_suite("current.json", "--summary-out", sample)
        args = ("--baseline", sample, "--replay", str(self.tmp / "original.json"))
        proc, result = self.run_suite("same.json", *args)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(len(result["files"]), 2)
        proc, _ = self.run_suite("lossy.json", *args, PLANT_DROP_TABLES="1")
        self.assertEqual(proc.returncode, 1)
        self.assertIn("docx: the structure score", proc.stderr)

    def test_more_errors_than_the_baseline_exits_1(self) -> None:
        self.run_suite("baseline.json")
        proc, _ = self.run_suite("failed.json", "--baseline", str(self.tmp / "baseline.json"), PLANT_FAIL="1")
        self.assertEqual(proc.returncode, 1)
        self.assertIn("docx: 1 conversions fail, the baseline has 0", proc.stderr)

    def test_a_missing_program_exits_with_the_tool_missing_code(self) -> None:
        self.weavon.unlink()
        proc, _ = self.run_suite("none.json")
        self.assertEqual(proc.returncode, 77)
        self.assertIn("is not an executable file", proc.stderr)


class ScoreTest(unittest.TestCase):
    def test_the_text_score_is_the_share_of_equal_words(self) -> None:
        self.assertEqual(run.score(doc(para("a", "b", "c", "d")), doc(para("a", "b", "c")))["text"], 85.7)

    def test_the_structure_score_weights_each_element(self) -> None:
        first = doc(table("x"), table("y"), para("z"))
        last = doc(table("x"), para("y"), para("z"))
        self.assertEqual(run.score(first, last)["structure"], 50.0)

    def test_each_planted_loss_scores_below_100(self) -> None:
        words = [{"t": "Str", "c": "keep"}]
        first = doc(
            {"t": "Para", "c": [{"t": "Emph", "c": words}, {"t": "Strong", "c": words}, link("https://a.example/", *words)]},
            {"t": "RawBlock", "c": ["html", "<div>raw words</div>"]},
            meta={"title": {"t": "MetaInlines", "c": [{"t": "Str", "c": "Title"}]}, "lang": {"t": "MetaString", "c": "en"}},
        )
        losses = {
            "link target": json.loads(json.dumps(first).replace("https://a.example/", "https://b.example/")),
            "emphasis": json.loads(json.dumps(first).replace('{"t": "Emph", "c": [{"t": "Str", "c": "keep"}]}', '{"t": "Str", "c": "keep"}')),
            "strong emphasis": json.loads(json.dumps(first).replace('{"t": "Strong", "c": [{"t": "Str", "c": "keep"}]}', '{"t": "Str", "c": "keep"}')),
            "raw block": json.loads(json.dumps(first).replace("raw words", "")),
            "metadata": {**first, "meta": {}},
            "metadata string": {**first, "meta": {**first["meta"], "lang": {"t": "MetaString", "c": "fr"}}},
        }
        self.assertEqual(run.score(first, first), {"text": 100.0, "structure": 100.0, "changed": {}})
        added = {**first, "meta": {**first["meta"], "generator": {"t": "MetaString", "c": "weavon"}}}
        self.assertEqual(run.score(first, added)["text"], 100.0)
        for name, last in losses.items():
            with self.subTest(loss=name):
                result = run.score(first, last)
                self.assertLess(min(result["text"], result["structure"]), 100.0, result)


class SummaryTest(unittest.TestCase):
    def test_the_summary_gives_repository_and_synthetic_inputs_apart(self) -> None:
        records = [
            {"format": "docx", "source": "conformance/fixtures/a.docx", "text": 100.0, "structure": 100.0},
            {"format": "docx", "source": "generated:1", "text": 90.0, "structure": 80.0},
            {"format": "docx", "source": "generated:2", "text": 0.0, "structure": 0.0, "error": "x"},
        ]
        self.assertEqual(
            run.summarize(records)["docx"],
            {
                "files": 3, "errors": 1, "text": 63.3, "structure": 60.0,
                "repository": {"files": 1, "errors": 0, "text": 100.0, "structure": 100.0},
                "synthetic": {"files": 2, "errors": 1, "text": 45.0, "structure": 40.0},
            },
        )


class CorpusTest(unittest.TestCase):
    def test_help_prints_the_usage_and_writes_nothing(self) -> None:
        before = corpus.FILES.stat().st_mtime_ns
        proc = subprocess.run([sys.executable, "-B", str(HERE.parent / "corpus.py"), "--help"], capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertTrue(proc.stdout.startswith("usage: corpus.py"))
        self.assertEqual(corpus.FILES.stat().st_mtime_ns, before)

    def test_files_txt_is_the_output_of_the_corpus_tool(self) -> None:
        stored = corpus.FILES.read_text(encoding="utf-8")
        self.assertEqual(stored, corpus.render(corpus.selection()), "run python3 tools/roundtrip/corpus.py")

    def test_each_format_has_100_inputs_that_load(self) -> None:
        chosen = corpus.read_list()
        for fmt in corpus.FORMATS:
            with self.subTest(format=fmt):
                sources = [source for f, source in chosen if f == fmt]
                self.assertEqual(len(sources), corpus.PER_FORMAT)
                self.assertTrue(all(corpus.source_bytes(fmt, source) for source in sources))


if __name__ == "__main__":
    unittest.main()
