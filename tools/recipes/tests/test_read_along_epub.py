from __future__ import annotations

import json
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

from support import live, recipe, weavon_bin

import read_along_epub

BOOK_MD = """---
title: Read Along Sample
author: Ada
---

# Chapter One

The harbor clock struck nine across the quiet bay.

Lanterns flickered along the stone pier.

This footnote paragraph has no spoken cue.

# Chapter Two

Morning fog lifted over the lighthouse.
"""

CUES_VTT = """WEBVTT

00:00:00.000 --> 00:00:01.200
Chapter One

00:00:01.200 --> 00:00:04.500
The harbor clock struck nine across the quiet bay.

00:00:06.000 --> 00:00:09.250
Lanterns flickered along the stone pier.

00:00:10.000 --> 00:00:11.500
Chapter Two

00:00:11.500 --> 00:00:15.000
Morning fog lifted over the lighthouse.
"""

DUMMY_MP3 = b"ID3\x03\x00\x00\x00\x00\x00\x00" + b"\xff\xfb\x90\x00" * 32


class ReadAlongEpubTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="weavon-read-along-")
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def test_cue_parser_and_gap_detector(self) -> None:
        cues = read_along_epub.parse_cues(CUES_VTT)
        self.assertEqual(len(cues), 5)
        self.assertEqual((cues[0].start_ms, cues[0].end_ms), (0, 1200))
        self.assertEqual((cues[-1].start_ms, cues[-1].end_ms), (11500, 15000))
        gaps = read_along_epub.detect_gaps(cues, threshold_ms=500)
        self.assertEqual([(g.after_cue, g.before_cue, g.gap_ms) for g in gaps], [(2, 3, 1500), (3, 4, 750)])

    @live
    def test_live_builds_valid_media_overlay_epub_and_alignment_report(self) -> None:
        book = self.root / "book.md"
        cues = self.root / "cues.vtt"
        audio = self.root / "book.mp3"
        out_epub = self.root / "read-along.epub"
        report_path = self.root / "report.json"
        book.write_text(BOOK_MD, encoding="utf-8")
        cues.write_text(CUES_VTT, encoding="utf-8")
        audio.write_bytes(DUMMY_MP3)

        result = recipe(
            "read_along_epub.py",
            str(book),
            "--media-overlays",
            str(cues),
            "--audio",
            str(audio),
            "--report",
            str(report_path),
            "--weavon",
            weavon_bin(),
            "-o",
            str(out_epub),
        )
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        self.assertEqual(read_along_epub.validate_epub_overlays(out_epub), [])

        report = json.loads(report_path.read_text(encoding="utf-8"))
        self.assertEqual(report["matched_count"], 5)
        self.assertEqual(report["unmatched_passage_count"], 1)
        self.assertEqual(report["unmatched_cue_count"], 0)
        self.assertEqual(report["gap_count"], 2)
        self.assertIn("no spoken cue", report["unmatched_passages"][0]["text"])

        with zipfile.ZipFile(out_epub, "r") as archive:
            self.assertEqual(archive.read("EPUB/audio/book.mp3"), DUMMY_MP3)
            smil_files = sorted(name for name in archive.namelist() if name.endswith(".smil"))
            self.assertGreaterEqual(len(smil_files), 1)
            smil_times: list[tuple[str, str]] = []
            for smil_name in smil_files:
                smil_root = ET.fromstring(archive.read(smil_name))
                for audio_el in smil_root.iter(f"{{{read_along_epub.SMIL_NS}}}audio"):
                    smil_times.append((audio_el.attrib["clipBegin"], audio_el.attrib["clipEnd"]))
            expected_times = [
                ("00:00:00.000", "00:00:01.200"),
                ("00:00:01.200", "00:00:04.500"),
                ("00:00:06.000", "00:00:09.250"),
                ("00:00:10.000", "00:00:11.500"),
                ("00:00:11.500", "00:00:15.000"),
            ]
            self.assertEqual(smil_times, expected_times)
            css = archive.read("EPUB/styles/stylesheet1.css").decode("utf-8")
            self.assertIn("-epub-media-overlay-active", css)
            opf = archive.read("EPUB/content.opf").decode("utf-8")
            self.assertIn("media:duration", opf)
            self.assertIn("media:active-class", opf)

    def test_missing_audio_or_empty_cues_fails_cleanly(self) -> None:
        book = self.root / "book.md"
        cues = self.root / "empty.vtt"
        book.write_text("# Hi\n\nBody.\n", encoding="utf-8")
        cues.write_text("WEBVTT\n", encoding="utf-8")
        r = recipe(
            "read_along_epub.py",
            str(book),
            "--media-overlays",
            str(cues),
            "--audio",
            str(self.root / "missing.mp3"),
            "-o",
            str(self.root / "out.epub"),
        )
        self.assertNotEqual(r.returncode, 0)


if __name__ == "__main__":
    unittest.main()
