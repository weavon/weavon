"""Each format name that ``weavon.formats`` lists converts."""

from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import weavon  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
SAMPLES = json.loads((ROOT / "crates/weavon-wasm/tests/formats/samples.json").read_text("utf-8"))


class FormatsTest(unittest.TestCase):
    def test_each_output_and_each_input_format_converts(self) -> None:
        names = weavon.formats()
        written = {}
        for to in names["output"]:
            with self.subTest(output=to):
                output = weavon.convert_bytes(SAMPLES["document"], to, "markdown", standalone=True)
                self.assertTrue(output.startswith(b"PK") or b"lighthouse" in output.lower(), f"{to} has no text")
                written[to] = output
        for source_format in names["input"]:
            with self.subTest(input=source_format):
                expected = "lighthouse"
                if source_format in SAMPLES["inputs"]:
                    source = SAMPLES["inputs"][source_format]
                elif source_format in SAMPLES["files"]:
                    source = (ROOT / SAMPLES["files"][source_format]).read_bytes()
                    expected = '"str"'
                else:
                    source = written[source_format]
                self.assertIn(expected, weavon.convert(source, "json", source_format).lower())

    def test_the_names_of_compat_mode_are_a_part_of_the_names_of_native_mode(self) -> None:
        native, compat = weavon.formats(), weavon.formats("pandoc-3.14")
        for kind in ("input", "output"):
            self.assertLess(set(compat[kind]), set(native[kind]))
        self.assertEqual(weavon.compat.get_pandoc_formats(), (compat["input"], compat["output"]))
        self.assertIn("pdf", native["output"])
        self.assertNotIn("pdf", compat["output"])


if __name__ == "__main__":
    unittest.main()
