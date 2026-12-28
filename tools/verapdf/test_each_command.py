import contextlib
import io
import json
import shlex
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import each_command as ec  # noqa: E402

FAKE_VERAPDF = r'''
import json, sys
args = sys.argv[1:]
if args == ["--version"]:
    print("veraPDF VERSION")
    sys.exit(0)
flavour = args[args.index("--flavour") + 1]
jobs = []
for name in args[args.index("--format") + 2:]:
    text = open(name, encoding="utf-8").read()
    if "stops veraPDF" in text:
        sys.exit("no memory")
    bad = f"fails {flavour}" in text
    rules = [{"clause": "7.1", "testNumber": 3, "status": "failed"}] if bad else []
    jobs.append({"itemDetails": {"name": name}, "validationResult": [
        {"jobEndStatus": "normal", "compliant": not bad, "details": {"ruleSummaries": rules}}]})
print(json.dumps({"report": {"jobs": jobs}}))
'''

FAKE_WEAVON = r'''
import json, pathlib, sys
args = sys.argv[1:]
if args == ["--help", "--json"]:
    print(HELP)
elif args == ["--list-input-formats"]:
    print("markdown")
elif "-o" in args:
    pathlib.Path(args[args.index("-o") + 1]).write_text("%PDF-1.7 a new writer")
'''


def help_for(names, output=()):
    plain = [name for name in names if not name.startswith(("pdf ", "--"))]
    commands = [{"name": name, "usage": "", "options": ["--output"] if name in output else []} for name in plain]
    usage = "\n".join(f"weavon {name} FILE" for name in names if name.startswith("pdf "))
    options = [name for name in names if name.startswith("--")]
    return {"commands": [*commands, {"name": "pdf", "usage": usage, "options": options}]}


def jobs_that_write(texts):
    def jobs(_bench):
        for text in texts:
            yield ec.Job("convert", "markdown", "a.md", lambda folder, text=text: (folder / "out.pdf").write_text(text))

    return jobs


class Gate(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)

    def program(self, name, source):
        path = self.folder / f"{name}.py"
        path.write_text(source, encoding="utf-8")
        return shlex.join([sys.executable, str(path)])

    def run_main(self, help_json, *args, version=ec.VERAPDF_VERSION):
        weavon = self.program("weavon", FAKE_WEAVON.replace("HELP", repr(json.dumps(help_json))))
        verapdf = self.program("verapdf", FAKE_VERAPDF.replace("VERSION", version))
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = ec.main(["--weavon", weavon, "--verapdf", verapdf, *args])
        return code, out.getvalue(), err.getvalue()

    def run_with_pdfs(self, texts, *args, **kwargs):
        tables = [
            mock.patch.dict(ec.WRITES, {"convert": jobs_that_write(texts)}, clear=True),
            mock.patch.dict(ec.READS, clear=True),
            mock.patch.dict(ec.PROBES, clear=True),
        ]
        with tables[0], tables[1], tables[2]:
            return self.run_main(help_for(["convert"]), *args, **kwargs)

    def test_a_planted_failing_pdf_stops_the_gate(self):
        good = ["%PDF good"] * ec.MIN_FILES
        self.assertEqual(self.run_with_pdfs(good)[0], 0)
        code, table, err = self.run_with_pdfs([*good, "%PDF fails ua1"])
        self.assertEqual(code, 1)
        self.assertIn("| convert | markdown | 11 |  | 11/11 | 10/11 | PDF/UA-1 7.1-3 (1) |", table)
        self.assertIn("checks: 22, failures: 1", err)

    def test_a_verapdf_that_stops_is_a_failure_with_its_reason(self):
        code, table, err = self.run_with_pdfs(["%PDF stops veraPDF"] * ec.MIN_FILES)
        self.assertEqual(code, 1)
        self.assertIn("veraPDF exit 1 with no JSON report: no memory (10)", table)
        self.assertIn("checks: 20, failures: 20", err)

    def test_too_few_files_and_another_verapdf_do_not_pass(self):
        code, _, err = self.run_with_pdfs(["%PDF good"] * (ec.MIN_FILES - 1))
        self.assertEqual(code, 1)
        self.assertIn("convert has 9 PDFs, and 10 are necessary", err)
        code, _, err = self.run_with_pdfs(["%PDF good"] * ec.MIN_FILES, version="1.0.0")
        self.assertEqual(code, ec.EXIT_TOOL_MISSING)
        self.assertIn("not veraPDF 1.30.4", err)

    def test_a_command_that_fails_or_writes_nothing_is_a_failure(self):
        def fail(_folder):
            raise RuntimeError("exit 4")

        jobs = [ec.Job("convert", "a", "a.md", fail), ec.Job("convert", "b", "b.md", lambda folder: None)]
        results = ec.check(jobs, [], self.folder / "jobs")
        self.assertEqual([(r.job.label, r.verdict) for r in results], [("a", "fail"), ("b", "fail")])

    def test_only_refuses_a_text_that_no_command_has(self):
        self.assertEqual(self.run_with_pdfs(["%PDF good"], "--only=conv")[0], 0)
        code, _, err = self.run_with_pdfs(["%PDF good"], "--only=--toc")
        self.assertEqual(code, 1)
        self.assertIn("no command contains --toc", err)

    def test_list_refuses_a_name_that_no_table_has(self):
        names = [*ec.WRITES, *ec.READS]
        self.assertEqual(ec.list_problems(help_for(names, output=ec.PROBES)), [])
        for name in ("sign", "pdf encrypt", "--pdf-overlay"):
            code, table, err = self.run_main(help_for([*names, name], output=ec.PROBES), "--list")
            self.assertEqual(code, 1)
            self.assertIn(f"{name} is in `weavon --help --json` and in neither WRITES nor READS", err)
            self.assertIn("pdf merge\n", table)

    def test_list_refuses_a_name_that_weavon_lost(self):
        names = [name for name in (*ec.WRITES, *ec.READS) if name != "pdf stamp"]
        problems = ec.list_problems(help_for(names, output=ec.PROBES))
        self.assertEqual(problems, ["pdf stamp is listed, and `weavon --help --json` does not have it"])

    def test_list_refuses_a_reader_that_starts_to_write_pdf(self):
        names = [*ec.WRITES, *ec.READS]
        self.assertEqual(
            ec.list_problems(help_for(names, output=[*ec.PROBES, "lint"])),
            ["lint has --output and no call in PROBES"],
        )
        code, _, err = self.run_main(help_for(names, output=ec.PROBES), "--list")
        self.assertEqual(code, 1)
        self.assertIn("chunk is in READS", err)

    def test_verapdf_refuses_a_planted_untagged_pdf(self):
        try:
            verapdf = ec.verapdf_command(None)
        except ec.ToolMissing as error:
            self.skipTest(f"{error}, LIM-593")
        objects = {
            1: {"Type": ec.ps.Name("Catalog"), "Pages": ec.ps.Ref(2)},
            2: {"Type": ec.ps.Name("Pages"), "Kids": [ec.ps.Ref(3)], "Count": 1},
            3: {"Type": ec.ps.Name("Page"), "Parent": ec.ps.Ref(2), "MediaBox": [0, 0, 99, 99]},
        }
        data = ec.ps.Writer().write(objects, {"Root": ec.ps.Ref(1)})
        job = ec.Job("convert", "planted", "planted.pdf", lambda folder: (folder / "out.pdf").write_bytes(data))
        results = ec.check([job], verapdf, self.folder / "jobs")
        self.assertEqual([(r.profile, r.verdict) for r in results], [(ec.A2U, "fail"), (ec.UA1, "fail")])
        self.assertIn("6.2-1", results[1].rules)


if __name__ == "__main__":
    unittest.main()
