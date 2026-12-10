from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
ROOT = TOOLS.parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(TOOLS))

import hygiene_anchors  # noqa: E402

READS_RS = "from pathlib import Path\ntext = Path('crates/demo/src/lib.rs').read_text()\n"
OPENS_RS = "import os\nwith open(os.path.join('src', 'symbols.rs')) as f:\n    text = f.read()\n"
WRITES_RS = "from pathlib import Path\nPath('crates/demo/src/table.rs').write_text('x')\n"
GLOBS_RS = "from pathlib import Path\nfiles = [p.read_text() for p in Path('.').rglob('*.rs')]\n"
USES_HELPER = "from source_anchor import Source\nsource = Source(__file__, 'crates/demo/src/lib.rs')\ntext = source.text\n"


def findings(files: dict[str, str], allowed: dict[str, str] | None = None) -> list[str]:
    with tempfile.TemporaryDirectory(prefix="weavon-anchors-") as tmp:
        root = Path(tmp)
        for rel, text in files.items():
            (root / rel).parent.mkdir(parents=True, exist_ok=True)
            (root / rel).write_text(text, encoding="utf-8")
        found = hygiene_anchors.check_tool_anchors(root, sorted(files), allowed or {})
    return found


def tracked_tools() -> list[str]:
    folders = [ROOT / "tools", ROOT / "scripts", *ROOT.glob("crates/*/tools")]
    return sorted(p.relative_to(ROOT).as_posix() for folder in folders for p in folder.rglob("*.py"))


class ToolAnchorRuleTests(unittest.TestCase):
    def test_a_tool_that_reads_a_rust_file_without_the_helper_is_a_finding(self) -> None:
        for rel in ("tools/demo.py", "crates/demo/tools/demo.py", "scripts/demo.py"):
            for source in (READS_RS, OPENS_RS):
                with self.subTest(rel=rel, source=source):
                    found = findings({rel: source})
                    self.assertEqual(len(found), 1)
                    self.assertTrue(found[0].startswith(f"{rel}:"), found)
                    self.assertIn("source_anchor", found[0])

    def test_a_tool_that_uses_the_helper_is_clean(self) -> None:
        self.assertEqual(findings({"tools/demo.py": USES_HELPER}), [])

    def test_a_tool_that_only_writes_or_globs_is_clean(self) -> None:
        self.assertEqual(findings({"tools/write.py": WRITES_RS, "tools/glob.py": GLOBS_RS}), [])

    def test_a_test_file_and_a_file_outside_the_tool_folders_are_clean(self) -> None:
        files = {"tools/test_demo.py": READS_RS, "crates/demo/tools/tests/helper.py": READS_RS, "docs/demo.py": READS_RS}
        self.assertEqual(findings(files), [])

    def test_an_allowed_tool_is_clean(self) -> None:
        self.assertEqual(findings({"tools/demo.py": READS_RS}, {"tools/demo.py": "reason"}), [])


class ToolAnchorTreeTests(unittest.TestCase):
    def test_each_tool_of_the_tree_uses_the_helper_or_has_a_reason(self) -> None:
        self.assertEqual(hygiene_anchors.check_tool_anchors(ROOT, tracked_tools()), [])

    def test_each_allowed_tool_is_found_without_the_allowance(self) -> None:
        found = hygiene_anchors.unhelped_readers(ROOT, tracked_tools())
        self.assertEqual(set(hygiene_anchors.ALLOWED) - found.keys(), set())

    def test_each_allowed_tool_has_a_reason(self) -> None:
        self.assertEqual([rel for rel, reason in hygiene_anchors.ALLOWED.items() if not reason.strip()], [])


if __name__ == "__main__":
    unittest.main()
