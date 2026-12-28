from __future__ import annotations

import json
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

from support import RECIPES, live, recipe, weavon

import edl_cutlist as edl

VTT = """WEBVTT

00:00:01.000 --> 00:00:04.000
Opening welcome line.

00:00:05.000 --> 00:00:09.000
Section kept verbatim.

00:00:12.000 --> 00:00:16.000
Cut out middle chatter.

00:00:20.000 --> 00:00:25.000
Closing summary remark.
"""


class EdlCutlistTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="weavon-edl-")
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def test_cut_keeps_only_overlapping_words_and_retimes_them(self) -> None:
        words = (edl.WordSpan("one", 0, 1), edl.WordSpan("two", 1, 2))
        cue = edl.Cue(1, 0, 2, "one two", words)
        result = edl.retime_cues_for_cuts([cue], [edl.Cut("audio.wav", 1, 2)])
        self.assertEqual(result, [edl.Cue(1, 0, 1, "two", (edl.WordSpan("two", 0, 1),))])

    def test_edl_cue_only_flags_every_cue_only_cut_and_keeps_word_cuts_clear(self) -> None:
        transcript = {
            "cues": [
                {
                    "start": 0.0,
                    "end": 10.0,
                    "text": "Word timed opening segment",
                    "words": [
                        {"text": "Word", "start": 1.0, "end": 1.4},
                        {"text": "segment", "start": 7.5, "end": 8.0},
                    ],
                },
                {
                    "start": 15.0,
                    "end": 22.0,
                    "text": "Cue only second segment",
                },
                {
                    "start": 30.0,
                    "end": 35.0,
                    "text": "Another cue only segment",
                },
            ]
        }
        cuts = [
            {"source": "ep01.wav", "start": 1.0, "end": 8.0, "note": "word aligned"},
            {"source": "ep01.wav", "start": 15.0, "end": 22.0, "note": "cue boundary"},
            {"source": "ep01.wav", "start": 30.0, "end": 35.0, "note": "second cue boundary"},
        ]
        cues_path = self.root / "transcript.json"
        cuts_path = self.root / "cuts.json"
        edl_path = self.root / "edit.edl"
        rep_path = self.root / "report.json"
        cues_path.write_text(json.dumps(transcript), encoding="utf-8")
        cuts_path.write_text(json.dumps(cuts), encoding="utf-8")

        result = recipe(
            "edl_cutlist.py",
            "cut",
            str(cues_path),
            "--cuts",
            str(cuts_path),
            "--title",
            "Test Edit",
            "--fps",
            "30",
            "--edl",
            str(edl_path),
            "--report",
            str(rep_path),
        )
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        report = json.loads(rep_path.read_text(encoding="utf-8"))
        self.assertEqual(report["cut_count"], 3)
        self.assertEqual(report["cue_only_count"], 2)
        self.assertEqual([c["cue_only"] for c in report["cuts"]], [False, True, True])

        edl = edl_path.read_text(encoding="utf-8")
        self.assertEqual(edl.count("* WARNING: CUE-ONLY CUT"), 2)
        self.assertEqual(edl.count("* FROM CLIP NAME: ep01.wav"), 3)
        self.assertIn("00:00:01:00 00:00:08:00 00:00:00:00 00:00:07:00", edl)
        self.assertIn("00:00:15:00 00:00:22:00 00:00:07:00 00:00:14:00", edl)
        self.assertIn("00:00:30:00 00:00:35:00 00:00:14:00 00:00:19:00", edl)

    def test_retimed_captions_shift_to_cut_timeline_with_no_drift(self) -> None:
        vtt_path = self.root / "source.vtt"
        cuts_path = self.root / "cuts.json"
        edl_path = self.root / "out.edl"
        out_vtt = self.root / "retimed.vtt"
        vtt_path.write_text(VTT, encoding="utf-8")
        cuts_path.write_text(json.dumps([
            {"source": "a.wav", "start": "00:00:05.000", "end": "00:00:10.000"},
            {"source": "a.wav", "start": "00:00:20.000", "end": "00:00:25.000"},
        ]), encoding="utf-8")

        result = recipe(
            "edl_cutlist.py",
            "cut",
            str(vtt_path),
            "--cuts",
            str(cuts_path),
            "--edl",
            str(edl_path),
            "--captions",
            str(out_vtt),
        )
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        retimed = out_vtt.read_text(encoding="utf-8")
        self.assertIn("00:00:00.000 --> 00:00:04.000\nSection kept verbatim.", retimed)
        self.assertIn("00:00:05.000 --> 00:00:10.000\nClosing summary remark.", retimed)
        self.assertNotIn("Cut out middle chatter.", retimed)
        self.assertNotIn("Opening welcome line.", retimed)

    def test_retime_offset_and_ssml_xml_generation(self) -> None:
        vtt_path = self.root / "in.vtt"
        srt_path = self.root / "shifted.srt"
        ssml_path = self.root / "speech.ssml"
        vtt_path.write_text(VTT, encoding="utf-8")

        r1 = recipe("edl_cutlist.py", "retime", str(vtt_path), "--offset", "2.5", "--rate", "1.0", "-o", str(srt_path))
        self.assertEqual(r1.returncode, 0, r1.stderr.decode())
        srt = srt_path.read_text(encoding="utf-8")
        self.assertIn("00:00:03,500 --> 00:00:06,500\nOpening welcome line.", srt)

        r2 = recipe("edl_cutlist.py", "ssml", str(vtt_path), "--lang", "en-GB", "-o", str(ssml_path))
        self.assertEqual(r2.returncode, 0, r2.stderr.decode())
        root = ET.fromstring(ssml_path.read_text(encoding="utf-8"))
        self.assertTrue(root.tag.endswith("speak"))
        self.assertEqual(root.attrib["{http://www.w3.org/XML/1998/namespace}lang"], "en-GB")
        breaks = [el.attrib["time"] for el in root if el.tag.endswith("break")]
        self.assertEqual(breaks, ["1000ms", "3000ms", "4000ms"])

    @live
    def test_live_weavon_runs_edl_lua_writer_directly(self) -> None:
        cuts_md = self.root / "cuts.md"
        cuts_md.write_text(
            "---\n"
            "title: Live Cut\n"
            "fps: 25\n"
            "---\n\n"
            "| source | reel | in | out | precision | note |\n"
            "| --- | --- | --- | --- | --- | --- |\n"
            "| master.wav | R01 | 00:00:02.000 | 00:00:06.000 | word | clean |\n"
            "| master.wav | R01 | 00:00:10.000 | 00:00:14.000 | cue-only | rough |\n",
            encoding="utf-8",
        )
        out_edl = self.root / "live.edl"
        weavon(str(cuts_md), "-t", str(RECIPES / "edl.lua"), "-o", str(out_edl))
        text = out_edl.read_text(encoding="utf-8")
        self.assertIn("TITLE: Live Cut", text)
        self.assertIn("001  R01      AA/V  C        00:00:02:00 00:00:06:00 00:00:00:00 00:00:04:00", text)
        self.assertIn("002  R01      AA/V  C        00:00:10:00 00:00:14:00 00:00:04:00 00:00:08:00", text)
        self.assertEqual(text.count("* FROM CLIP NAME: master.wav"), 2)
        self.assertEqual(text.count("* WARNING: CUE-ONLY CUT"), 1)


if __name__ == "__main__":
    unittest.main()
