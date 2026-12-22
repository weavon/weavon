import sys
import tempfile
import unittest
from pathlib import Path

import native_cases
import part_native
from native_cases import Case, steps
from sides import KitError

FAKE = """#!{python}
import os, subprocess, sys, uuid
plant = {plant!r}
if sys.argv[1] == "refused":
    sys.exit(6)
if sys.argv[1] == "missing":
    sys.exit("error: cannot read missing.pdf: no such file")
if sys.argv[1] == "finding":
    sys.exit(1)
if plant == "network":
    subprocess.run(["curl", "http://127.0.0.1:9/image.png"], check=False)
source = open("in.pdf", "rb").read()
print(os.getcwd(), sys.argv[0], uuid.uuid4().hex if plant == "random" else "")
print('"id": "%s"' % uuid.uuid4())
print("a warning" + "!" * (plant == "stderr"), file=sys.stderr)
os.mkdir("made")
open("made/out.pdf", "wb").write(source + b"." * (plant == "file"))
if plant == "extra":
    open("extra", "w").close()
sys.exit(3 if plant == "exit" else 0)
"""


class PartNative(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.scratch = self.folder / "scratch"
        self.scratch.mkdir()
        self.case = Case("one", steps("pdf rotate in.pdf"), {"in.pdf": "%PDF-1.7\n"})

    def program(self, name, plant=None):
        path = self.folder / name
        path.write_text(FAKE.format(python=sys.executable, plant=plant), encoding="utf-8")
        path.chmod(0o755)
        return path

    def compare(self, plant=None, cases=None):
        return part_native.compare_programs(self.program("base"), self.program("head", plant), cases or [self.case], self.scratch)

    def assertOneDifference(self, plant, *texts):
        found = self.compare(plant)
        self.assertEqual(len(found), 1, found)
        for text in ("native: one: ", *texts):
            self.assertIn(text, found[0])

    def test_equal_programs_with_different_paths_and_random_identifiers_give_no_difference(self):
        self.assertEqual(self.compare(), [])

    def test_a_planted_byte_in_an_output_file_is_a_difference(self):
        self.assertOneDifference("file", "file made/out.pdf differs at byte 9 ", "b'%PDF-1.7\\n' on base", "b'%PDF-1.7\\n.' on head")

    def test_a_planted_exit_code_is_a_difference(self):
        self.assertOneDifference("exit", "`weavon pdf rotate in.pdf`: exit code 0 on base, 3 on head")

    def test_a_planted_byte_in_standard_error_is_a_difference(self):
        self.assertOneDifference("stderr", "standard error differs at byte 9")

    def test_a_planted_text_in_standard_output_is_a_difference(self):
        self.assertOneDifference("random", "standard output differs")

    def test_a_file_that_only_one_side_leaves_is_a_difference(self):
        self.assertOneDifference("extra", "file extra exists on head only")

    def test_a_command_that_fails_for_each_input_on_the_base_makes_the_kit_fail(self):
        with self.assertRaises(KitError) as stop:
            self.compare(cases=[self.case, Case("void", steps("refused option", "missing file", "finding"), {})])
        self.assertIn("`weavon refused option`", str(stop.exception))
        self.assertIn("`weavon missing file`: error: cannot read missing.pdf", str(stop.exception))
        self.assertNotIn("finding", str(stop.exception))
        self.assertNotIn("rotate", str(stop.exception))

    def test_a_program_that_tries_the_network_makes_the_kit_fail(self):
        with self.assertRaises(KitError) as stop:
            self.compare("network")
        self.assertIn("tried the network", str(stop.exception))

    def test_each_case_deletes_its_folder(self):
        self.compare("file")
        self.assertEqual(list(self.scratch.iterdir()), [])


class Cases(unittest.TestCase):
    def test_the_cases_cover_each_command_and_each_input_file_exists(self):
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "manifest.json").write_text('{"cases": []}', encoding="utf-8")
            pdfs = native_cases.pdf_inputs(Path(folder) / "pdf", [])
            cases = native_cases.all_cases(pdfs, Path(folder), ["html"])
            missing = [source for case in cases for source in case.files.values() if isinstance(source, Path) and not source.is_file()]
        self.assertEqual(missing, [])
        self.assertEqual(len({case.name for case in cases}), len(cases))
        commands = {step[0] if step[0] != "pdf" else " ".join(step[:2]) for case in cases for step in case.steps}
        wanted = {"inspect", "read", "extract", "check", "redact", "edit", "index", "grep"}
        wanted |= {f"pdf {name}" for name in ("info", "merge", "extract", "rotate", "crop", "repair", "optimize", "forms", "stamp", "redact")}
        self.assertEqual(wanted - commands, set())


if __name__ == "__main__":
    unittest.main()
