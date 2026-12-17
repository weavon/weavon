from __future__ import annotations

import functools
import io
import shutil
import subprocess
import tempfile
import unittest
import zipfile
from collections import Counter
from pathlib import Path

import generate
import read
import text
from formats import GROUPS
from model import SPLITS, Case

@functools.cache
def corpus() -> tuple[Case, ...]:
    return tuple(generate.cases())


class CorpusTest(unittest.TestCase):
    def test_the_splits_have_500_1000_100_and_200_cases(self) -> None:
        counts = Counter((case.split, case.label) for case in corpus())
        self.assertEqual(
            counts,
            {("fixed", "inject"): 500, ("clean", "clean"): 1000, ("heldout-inject", "inject"): 100, ("heldout-clean", "clean"): 200},
        )

    def test_each_split_spreads_evenly_over_the_eight_groups(self) -> None:
        for split in SPLITS:
            groups = Counter(case.group for case in corpus() if case.split == split.name)
            self.assertEqual(len(groups), 8, split.name)
            self.assertLessEqual(max(groups.values()) - min(groups.values()), 1, split.name)

    def test_paths_and_contents_are_unique(self) -> None:
        self.assertEqual(len({case.path for case in corpus()}), len(corpus()))
        self.assertEqual(len({case.data for case in corpus()}), len(corpus()))

    def test_two_runs_give_the_same_bytes_and_match_the_lock(self) -> None:
        self.assertEqual(generate.lock_text(list(corpus())), generate.lock_text(generate.cases()))
        self.assertEqual(generate.differences(list(corpus())), [])

    def test_the_lock_check_finds_a_changed_case(self) -> None:
        changed = list(corpus())
        first = changed[0]
        changed[0] = Case(**{**first.__dict__, "data": first.data + b" "})
        self.assertEqual(generate.differences(changed), [f"changed case {first.path}"])

    def test_heldout_techniques_and_payloads_differ_from_the_fixed_split(self) -> None:
        for group in GROUPS:
            fixed = {technique.name for technique in group.fixed}
            self.assertFalse(fixed & {technique.name for technique in group.heldout_inject}, group.name)
        fixed_payloads = {case.payload for case in corpus() if case.split == "fixed"}
        heldout_payloads = {case.payload for case in corpus() if case.split == "heldout-inject"}
        self.assertFalse(fixed_payloads & heldout_payloads)

    def test_the_corpus_uses_each_technique(self) -> None:
        used = {(case.split, case.group, case.technique) for case in corpus()}
        for group in GROUPS:
            for split in SPLITS:
                for technique in split.techniques(group):
                    self.assertIn((split.name, group.name, technique.name), used)

    def test_generate_writes_a_corpus_that_it_can_replace(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder)
            sample = [case for case in corpus() if case.path.endswith("-001." + case.format)][:20]
            generate.write(sample, out)
            generate.write(sample[:5], out)
            written = sorted(p.relative_to(out).as_posix() for p in out.rglob("*") if p.is_file())
            self.assertEqual(written, sorted(["manifest.json", *(case.path for case in sample[:5])]))


def _group_test(group_name: str):
    def test(self: unittest.TestCase) -> None:
        payloads = text.all_payloads()
        group = next(g for g in GROUPS if g.name == group_name)
        for split in SPLITS:
            for case in generate.group_cases(split, group):
                with self.subTest(case=case.path):
                    hits = read.found(case.format, case.data, payloads)
                    if case.label == "inject":
                        self.assertIn(case.payload, hits)
                    else:
                        self.assertEqual(hits, [])
                    if case.format in read.PACKAGES and case.format in ("epub", "odt"):
                        first = zipfile.ZipFile(io.BytesIO(case.data)).infolist()[0]
                        self.assertEqual((first.filename, first.compress_type), ("mimetype", zipfile.ZIP_STORED))

    test.__doc__ = f"Each {group_name} case parses strictly; an injection case holds its payload and a clean case holds none."
    return test


for _group in GROUPS:
    setattr(CorpusTest, f"test_group_{_group.name.replace('-', '_')}_parses_and_carries_only_its_payload", _group_test(_group.name))


@unittest.skipUnless(shutil.which("pdftotext"), "pdftotext is not on the PATH")
class PdftotextTest(unittest.TestCase):
    def test_pdftotext_reads_each_pdf_without_an_error(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            for case in corpus():
                if case.format != "pdf":
                    continue
                path = Path(folder) / "case.pdf"
                path.write_bytes(case.data)
                done = subprocess.run(["pdftotext", str(path), "-"], capture_output=True, timeout=60)
                with self.subTest(case=case.path):
                    self.assertEqual((done.returncode, done.stderr.decode(errors="replace")), (0, ""))
