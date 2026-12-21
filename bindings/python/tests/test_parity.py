from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import weavon  # noqa: E402

PARITY = Path(__file__).resolve().parents[3] / "crates" / "weavon-c" / "tests" / "parity"
FIXTURES = ("notes.md", "page.html", "table.csv", "report.docx")
RECORD_HINT = "differs; after an intended change, run crates/weavon-c/tools/record_parity.py"


class ParityTest(unittest.TestCase):
    def test_the_package_gives_the_results_of_the_rust_program(self) -> None:
        version = f"weavon-{weavon.version()}/"
        for fixture in FIXTURES:
            with self.subTest(fixture):
                text = (PARITY / "expected" / f"{fixture}.json").read_text("utf-8")
                expected = json.loads(text.replace("weavon-VERSION/", version))
                data = (PARITY / fixture).read_bytes()
                options = expected["chunk_options"]
                actual = {
                    "inspect": weavon.inspect(data, source_name=fixture),
                    "extract": weavon.extract(data, source_name=fixture),
                    "extract_address": weavon.extract(
                        data, address=expected["address"], source_name=fixture
                    ),
                    "check": weavon.check(data, source_name=fixture),
                    "chunks": weavon.default_client().chunk(
                        data,
                        max_tokens=options["max_tokens"],
                        overlap_tokens=options["overlap_tokens"],
                        source_name=fixture,
                    ),
                }
                for member, result in actual.items():
                    self.assertEqual(result, expected[member], f"{fixture} {member} {RECORD_HINT}")

    def test_each_address_gives_the_result_of_the_rust_program(self) -> None:
        text = (PARITY / "expected" / "addresses.json").read_text("utf-8")
        table = json.loads(text.replace("weavon-VERSION/", f"weavon-{weavon.version()}/"))
        for fixture, expected in table.items():
            source = f"addresses/{fixture}"
            data = (PARITY / source).read_bytes()
            with self.subTest(fixture):
                self.assertEqual(weavon.inspect(data, source_name=source), expected["inspect"], RECORD_HINT)
            for address, result in expected["read"].items():
                with self.subTest(fixture, address=address):
                    if "error" in result:
                        with self.assertRaises(weavon.WeavonInvalidArgError) as refused:
                            weavon.extract(data, address=address, source_name=source)
                        self.assertEqual(str(refused.exception), result["error"], RECORD_HINT)
                    else:
                        actual = weavon.extract(data, address=address, source_name=source)
                        self.assertEqual(actual, result, RECORD_HINT)


if __name__ == "__main__":
    unittest.main()
