#!/usr/bin/env python3
"""Records the Pandoc tree of each DOCX input of the link tests.

The inputs are in tests/data/docx-inputs.zip. The script reads each input
with the oracle Pandoc (WEAVON_ORACLE_PANDOC) and writes one line for each
input to tests/data/docx-oracle.tsv: the name, a tab and the JSON tree.

Usage, from the repository root, with `WEAVON_ORACLE_PANDOC` set:

    python3 -B crates/weavon-align/tools/record_docx_oracle.py
"""

import os
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

DATA = Path(__file__).resolve().parent.parent / "tests" / "data"


def main() -> int:
    oracle = os.environ.get("WEAVON_ORACLE_PANDOC")
    if not oracle:
        print("WEAVON_ORACLE_PANDOC is not set")
        return 1
    version = subprocess.run([oracle, "--version"], stdin=subprocess.DEVNULL,
                             capture_output=True, text=True).stdout.split("\n")[0]
    lines = []
    with zipfile.ZipFile(DATA / "docx-inputs.zip") as inputs, tempfile.TemporaryDirectory() as tmp:
        for name in sorted(inputs.namelist()):
            path = Path(tmp) / Path(name).name
            path.write_bytes(inputs.read(name))
            proc = subprocess.run(
                ["perl", "-e", "alarm 60; exec @ARGV", oracle, "-f", "docx", "-t", "json", str(path)],
                stdin=subprocess.DEVNULL, capture_output=True, text=True,
            )
            if proc.returncode != 0:
                print(f"{name}: exit {proc.returncode} {proc.stderr.strip()}")
                return 1
            lines.append(f"{Path(name).stem}\t{proc.stdout.strip()}")
    (DATA / "docx-oracle.tsv").write_text("\n".join(lines) + "\n")
    print(f"{len(lines)} trees from {version}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
