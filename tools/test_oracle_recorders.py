"""Each tool that stores oracle results refuses a program other than the declared oracle."""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RECORDERS: tuple[tuple[str, tuple[str, ...], tuple[str, ...]], ...] = (
    ("crates/weavon-align/tools/record_docx_oracle.py", (), ("crates/weavon-align/tests/data/docx-oracle.tsv",)),
    ("crates/weavon-ast/tools/show_matrix.py", (), ("crates/weavon-ast/tests/show_matrix.tsv",)),
    ("crates/weavon-cli/tools/yaml_texts.py", (), ("crates/weavon-cli/tests/data/yaml-texts.json",)),
    ("crates/weavon-highlight/tools/data.py", ("oracle",), ("crates/weavon-highlight/data/replay.txt",)),
    ("crates/weavon-highlight/tools/data.py", ("long",), ("crates/weavon-highlight/data/long.txt",)),
    (
        "crates/weavon-html/tools/attributes.py",
        (),
        ("crates/weavon-html/src/attributes.rs", "crates/weavon-core/src/shared/html_attributes.rs"),
    ),
    ("crates/weavon-html/tools/math_email.py", ("record",), ("crates/weavon-html/src/math_email.jsonl",)),
    ("crates/weavon-html/tools/oracle_tests.py", (), ("crates/weavon-html/src/option_tests.rs",)),
    ("crates/weavon-html/tools/standalone.py", ("record",), ("crates/weavon-html/src/standalone.jsonl",)),
    ("crates/weavon-html/tools/toc_matrix.py", ("record",), ("crates/weavon-html/src/toc.jsonl",)),
    ("crates/weavon-latex/tools/regressions.py", (), ("crates/weavon-latex/tests/regressions.rs",)),
    ("crates/weavon-lua/tools/options-matrix.py", (), ("crates/weavon-lua/tests/replay/options-expected.txt",)),
    ("crates/weavon-lua/tools/record-replay.py", (), ("crates/weavon-lua/tests/replay/expected.txt",)),
    ("crates/weavon-lua/tools/script-matrix.py", (), ("crates/weavon-lua/tests/replay/scripts-expected.txt",)),
    ("crates/weavon-lua/tools/structure-matrix.py", (), ("crates/weavon-lua/tests/replay/structure-expected.txt",)),
    ("crates/weavon-lua/tools/walk-matrix.py", (), ("crates/weavon-lua/tests/replay/walk.txt",)),
    ("crates/weavon-markdown-writer/tools/parity_cases.py", (), ("crates/weavon-markdown-writer/tests/parity_cases.jsonl",)),
    ("crates/weavon-yaml/tools/replay.py", (), ("crates/weavon-yaml/tests/replay.json",)),
    ("scripts/gen_inventory.py", (), ("spec/inventory/extensions.json", "crates/weavon-core/src/extensions_data.rs")),
    ("tools/commonmark-cases/matrices.py", ("record",), ("tools/commonmark-cases/matrices.json",)),
)


class OracleRecorders(unittest.TestCase):
    def test_a_program_that_is_not_declared_records_nothing(self) -> None:
        for script, args, records in RECORDERS:
            with self.subTest(script=script, args=args), tempfile.TemporaryDirectory() as tmp:
                before = [(ROOT / record).read_bytes() for record in records]
                result = subprocess.run(
                    [sys.executable, "-B", str(ROOT / script), *args],
                    cwd=ROOT,
                    capture_output=True,
                    text=True,
                    timeout=120,
                    check=False,
                    env={**os.environ, "WEAVON_ORACLE_PANDOC": sys.executable, "GHCRTS": "-M3g", "TMPDIR": tmp},
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("oracle.json declares", result.stderr.replace("\\", "/"))
                self.assertEqual([(ROOT / record).read_bytes() for record in records], before)


if __name__ == "__main__":
    unittest.main()
