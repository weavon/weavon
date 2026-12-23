"""Tests of gen_inventory.py on the stored inventory and on a small fake oracle."""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gen_inventory  # noqa: E402

ROOT = Path(__file__).resolve().parents[1]
VERSION = "9.9"
FAKE_ORACLE = f"""#!/bin/sh
case "$1" in
  --version) echo "pandoc {VERSION}" ;;
  --list-input-formats) echo "org" ;;
  --list-output-formats) printf 'org\\nman\\n' ;;
  --list-extensions=org) printf '+smart\\n-citations\\n' ;;
  --list-extensions=man) exit 1 ;;
  --list-highlight-languages) echo "ada" ;;
  --list-highlight-styles) echo "kate" ;;
  --help) echo "  -f FORMAT  --from=FORMAT" ;;
  *) exit 2 ;;
esac
"""


class StoredTables(unittest.TestCase):
    def test_the_rust_tables_are_the_output_of_the_generator(self) -> None:
        stored = json.loads((ROOT / "spec/inventory/extensions.json").read_text(encoding="utf-8"))
        number = json.loads((ROOT / "spec/inventory/oracle.json").read_text(encoding="utf-8"))["version"].split()[1]
        self.assertEqual(
            gen_inventory.rust_tables(number, stored["extensions"], stored["formats"]),
            (ROOT / "crates/weavon-core/src/extensions_data.rs").read_text(encoding="utf-8"),
        )


@unittest.skipIf(os.name == "nt", "the fake oracle is a shell script, I-SETUP-04")
class FakeOracle(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory(prefix="weavon-inventory-")
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.binary = self.root / "pandoc"
        self.binary.write_text(FAKE_ORACLE, encoding="utf-8")
        self.binary.chmod(0o755)
        self.inventory = self.root / "spec/inventory"
        self.inventory.mkdir(parents=True)
        self.declaration = self.inventory / "oracle.json"
        self.declare(VERSION)
        self.rust = self.root / "extensions_data.rs"
        for target, name, value in (
            (gen_inventory, "ROOT", self.root),
            (gen_inventory, "INVENTORY", self.inventory),
            (gen_inventory, "RUST_OUT", self.rust),
            (gen_inventory.oracle, "ROOT", self.root),
            (gen_inventory.oracle, "DECLARED", self.declaration),
        ):
            patch = mock.patch.object(target, name, value)
            patch.start()
            self.addCleanup(patch.stop)
        patch = mock.patch.dict(os.environ, {"WEAVON_ORACLE_PANDOC": str(self.binary)})
        patch.start()
        self.addCleanup(patch.stop)

    def declare(self, version: str) -> None:
        digest = hashlib.sha256(self.binary.read_bytes()).hexdigest()
        declared = {"version": f"pandoc {version}", "sha256": digest, "data_files": {"epub.css": "00"}}
        self.declaration.write_text(json.dumps(declared, indent=2) + "\n", encoding="utf-8")

    def run_tool(self, *args: str) -> None:
        with mock.patch.object(sys, "argv", ["gen_inventory.py", *args]), contextlib.redirect_stdout(io.StringIO()):
            gen_inventory.main()

    def test_a_run_writes_the_inventory_and_keeps_the_declaration(self) -> None:
        before = self.declaration.read_bytes()
        self.run_tool()
        self.assertEqual(self.declaration.read_bytes(), before)
        extensions = json.loads((self.inventory / "extensions.json").read_text(encoding="utf-8"))
        self.assertEqual(extensions["extensions"], ["citations", "smart"])
        self.assertEqual(extensions["formats"]["org"], {"default": ["smart"], "supported": ["citations", "smart"]})
        self.assertEqual(extensions["formats"]["man"], {"default": [], "supported": []})
        rust = self.rust.read_text(encoding="utf-8")
        self.assertIn(f"from Pandoc {VERSION}.", rust)
        self.assertEqual(re.findall(r"FORMAT_EXTENSION_INDEX: \[FormatMaskEntry; (\d+)\]", rust), ["2"])
        self.assertIn('"citationssmart",', rust)
        self.assertIn("(Extension::Smart, (9, 14)),", rust)
        self.run_tool("--check")

    def test_check_names_an_old_file_and_writes_nothing(self) -> None:
        self.run_tool()
        styles = self.inventory / "highlight-styles.json"
        styles.write_text("[]\n", encoding="utf-8")
        with self.assertRaisesRegex(SystemExit, "out of date: spec/inventory/highlight-styles.json$"):
            self.run_tool("--check")
        self.assertEqual(styles.read_text(encoding="utf-8"), "[]\n")

    def test_an_oracle_that_is_not_declared_writes_nothing(self) -> None:
        self.declare("9.8")
        with self.assertRaisesRegex(SystemExit, r"declares 'pandoc 9\.8'"):
            self.run_tool()
        self.assertEqual(sorted(path.name for path in self.inventory.iterdir()), ["oracle.json"])
        self.assertFalse(self.rust.exists())


if __name__ == "__main__":
    unittest.main()
