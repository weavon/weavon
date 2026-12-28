from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

TOOLS_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS_DIR))

import pack_cold  # noqa: E402
import source_anchor  # noqa: E402


class PackColdTest(unittest.TestCase):
    def test_check_passes_on_repository_files(self) -> None:
        self.assertEqual(pack_cold.run(check=True), 0)

    def test_check_fails_on_seeded_one_byte_mismatch(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            slots = tmp_dir / "cold_slots.txt"
            cold_rs = tmp_dir / "cold.rs"
            text = pack_cold.SLOTS_PATH.read_text(encoding="utf-8")
            mutated = text.replace(
                "the attribute value is not valid",
                "the attribute value is not valiD",
                1,
            )
            self.assertNotEqual(text, mutated)
            slots.write_text(mutated, encoding="utf-8")
            cold_rs.write_text(
                pack_cold.COLD_RS_PATH.read_text(encoding="utf-8"),
                encoding="utf-8",
            )
            self.assertEqual(
                pack_cold.run(check=True, slots_path=slots, cold_rs_path=cold_rs),
                1,
            )

    def test_missing_anchor_raises_anchor_missing(self) -> None:
        bad = source_anchor.Source("pack_cold.py", pack_cold.COLD_RS_PATH, "no anchor")
        with self.assertRaises(source_anchor.AnchorMissing):
            pack_cold.build_cold_rs(bad, "generated\n")


if __name__ == "__main__":
    unittest.main()
