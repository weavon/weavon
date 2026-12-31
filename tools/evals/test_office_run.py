from __future__ import annotations

import contextlib
import hashlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/site"))

import collect_proof  # noqa: E402
import office_edit_corpus  # noqa: E402

FAKE_WEAVON = """#!{python}
import hashlib, json, shutil, sys
from pathlib import Path

args = sys.argv[1:]
if args == ["--version"]:
    print("weavon (test fake)")
    sys.exit(0)
with open({log!r}, "a", encoding="utf-8") as log:
    log.write(json.dumps([args, json.load(sys.stdin)]) + "\\n")
inp = Path(args[1])
output = Path(args[args.index("-o") + 1])
if output.name == "office-0003.docx" and {fail_case!r}:
    sys.exit("E_NOT_FOUND: planted refusal")
if output.exists():
    sys.exit(f"{{output}} exists")
shutil.copyfile(Path({reference!r}) / output.name, output)
if "--json" in args:
    print(json.dumps({{
        "schema": "weavon.edit",
        "schema_version": "1.0",
        "status": "changed",
        "checker_version": "0.0.0-test",
        "binary_sha256": hashlib.sha256(Path(__file__).resolve().read_bytes()).hexdigest(),
        "input_sha256": hashlib.sha256(inp.read_bytes()).hexdigest(),
        "output_sha256": hashlib.sha256(output.read_bytes()).hexdigest(),
    }}))
"""


def quiet(function, *args):
    stream = io.StringIO()
    with contextlib.redirect_stdout(stream):
        code = function(*args)
    return code, stream.getvalue()


class RunTest(unittest.TestCase):
    def test_run_gives_each_case_to_the_editor_and_verifies_each_output(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            corpus, reference, outputs, log = root / "c", root / "ref", root / "out", root / "calls.jsonl"
            quiet(office_edit_corpus.main, office_edit_corpus.GATE, ["generate", str(corpus)])
            quiet(office_edit_corpus.main, office_edit_corpus.GATE, ["reference", str(corpus), str(reference)])
            weavon = root / "weavon"
            weavon.write_text(FAKE_WEAVON.format(python=sys.executable, log=str(log), reference=str(reference), fail_case=True))
            weavon.chmod(0o755)
            outputs.mkdir()
            (outputs / "office-0004.docx").write_bytes(b"an output of an earlier run")
            argv = [str(corpus), str(outputs), "--weavon", str(weavon), "--report", str(root / "r.json")]
            code, output = quiet(office_edit_corpus.run_weavon, argv)
            cases = len(json.loads((corpus / "cases.json").read_text())["records"])
            self.assertEqual(code, 1, output)
            self.assertIn("office-0003 (docx.replace_text): weavon edit exited with 1: E_NOT_FOUND: planted refusal", output)
            self.assertIn("office-0003 (docx.replace_text): no output", output)
            self.assertIn(f"office: {cases - 1} of {cases} cases pass", output)
            report = json.loads((root / "r.json").read_text())
            self.assertEqual(report["passed"], cases - 1)
            self.assertEqual(report["producer"], "weavon")
            self.assertEqual(report["binary_sha256"], hashlib.sha256(weavon.resolve().read_bytes()).hexdigest())
            self.assertEqual(report["checker_sha256"], office_edit_corpus.checker_digest())
            self.assertEqual(report["checker_version"], "0.0.0-test")
            calls = [json.loads(line) for line in log.read_text().splitlines()]
            self.assertEqual(len(calls), cases)
            for args, spec in calls:
                name = Path(args[args.index("-o") + 1]).name
                self.assertEqual(args, ["edit", str(corpus / "inputs" / name), "--ops", "-", "-o", str(outputs / name), "--json"])
                self.assertTrue(spec and all(isinstance(step.get("op"), str) for step in spec), spec)

    def test_reference_cannot_produce_weavon_proof_and_different_binaries_diverge(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            corpus, reference, outputs = root / "c", root / "ref", root / "out"
            quiet(office_edit_corpus.main, office_edit_corpus.GATE, ["generate", str(corpus)])
            quiet(office_edit_corpus.main, office_edit_corpus.GATE, ["reference", str(corpus), str(reference)])
            ref_report = root / "ref.json"
            code, _ = quiet(office_edit_corpus.main, office_edit_corpus.GATE, ["verify", str(corpus), str(reference), "--report", str(ref_report)])
            self.assertEqual(code, 0)

            weavon_a = root / "weavon-a"
            weavon_a.write_text(FAKE_WEAVON.format(python=sys.executable, log=str(root / "a.jsonl"), reference=str(reference), fail_case=False))
            weavon_a.chmod(0o755)
            cli_report_a = root / "cli-a.json"
            code, out = quiet(office_edit_corpus.run_weavon, [str(corpus), str(outputs), "--weavon", str(weavon_a), "--report", str(cli_report_a)])
            self.assertEqual(code, 0, out)

            weavon_b = root / "weavon-b"
            weavon_b.write_text(
                FAKE_WEAVON.format(python=sys.executable, log=str(root / "b.jsonl"), reference=str(reference), fail_case=False) + "\n# variant b\n"
            )
            weavon_b.chmod(0o755)
            cli_report_b = root / "cli-b.json"
            code, out = quiet(office_edit_corpus.run_weavon, [str(corpus), str(root / "out-b"), "--weavon", str(weavon_b), "--report", str(cli_report_b)])
            self.assertEqual(code, 0, out)

            commit = "0123456789abcdef0123456789abcdef01234567"
            ts = "2026-12-31T17:00:00Z"
            ref_dir, dir_a, dir_b = root / "proof-ref", root / "proof-a", root / "proof-b"
            code, out = quiet(collect_proof.main, ["--write", str(ref_report), "--dir", str(ref_dir), "--commit", commit, "--measured-utc", ts])
            self.assertEqual(code, 1, out)
            self.assertIn("did not come from office_edit_corpus.py run --weavon", out)
            self.assertFalse(ref_dir.exists())

            code, out = quiet(collect_proof.main, ["--write", str(cli_report_a), "--dir", str(dir_a), "--commit", commit, "--measured-utc", ts])
            self.assertEqual(code, 0, out)
            code, out = quiet(collect_proof.main, ["--write", str(cli_report_b), "--dir", str(dir_b), "--commit", commit, "--measured-utc", ts])
            self.assertEqual(code, 0, out)

            receipt_a = json.loads((dir_a / "eval-office-edits.json").read_text(encoding="utf-8"))
            receipt_b = json.loads((dir_b / "eval-office-edits.json").read_text(encoding="utf-8"))
            self.assertNotEqual(receipt_a, receipt_b)
            self.assertNotEqual(receipt_a["binary_sha256"], receipt_b["binary_sha256"])
            self.assertEqual(receipt_a["binary_sha256"], hashlib.sha256(weavon_a.resolve().read_bytes()).hexdigest())
            self.assertEqual(receipt_a["input_sha256"], json.loads(cli_report_a.read_text())["inputs_sha256"])
            self.assertEqual(receipt_a["output_sha256"], json.loads(cli_report_a.read_text())["outputs_sha256"])
            self.assertEqual(receipt_a["checker_sha256"], office_edit_corpus.checker_digest())
            self.assertEqual(receipt_a["checker_version"], "0.0.0-test")


if __name__ == "__main__":
    unittest.main()
