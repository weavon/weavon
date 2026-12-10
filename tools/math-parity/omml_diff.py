#!/usr/bin/env python3
"""Compares Weavon and the Pandoc oracle on Word equations (OMML) read from DOCX.

Usage:
    python3 tools/math-parity/omml_diff.py [--weavon PROGRAM] [--native] [CORPUS]

CORPUS is a file with one OMML fragment on each line: the children of one
`<m:oMath>` element, with the `m:` and `w:` prefixes. A line that starts with
`display ` puts the equation alone in an `<m:oMathPara>`. Lines that start
with `#` are comments. The default is `omml_corpus.txt` next to this file.

The script writes one DOCX file that holds each equation in a paragraph of
its own, reads it with the declared oracle ($WEAVON_ORACLE_PANDOC) and with
Weavon in compat mode (`-f docx -t json`), and compares the blocks of each
paragraph. `--native` runs Weavon in native mode.

The script prints each fragment with a different result, then the count.
The exit code is 1 when a difference stays. A missing program stops the
script: no result is a pass.
"""

from __future__ import annotations

import argparse
import io
import json
import os
import pathlib
import subprocess
import sys
import zipfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

import oracle  # noqa: E402
from paths import cargo_binary  # noqa: E402

M = "http://schemas.openxmlformats.org/officeDocument/2006/math"
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"

CONTENT_TYPES = (
    '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
    '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
    '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
    '<Default Extension="xml" ContentType="application/xml"/>'
    '<Override PartName="/word/document.xml" '
    'ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
    "</Types>"
)
RELS = (
    '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
    '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
    '<Relationship Id="rId1" '
    'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" '
    'Target="word/document.xml"/>'
    "</Relationships>"
)


def read_corpus(path: pathlib.Path) -> list[str]:
    lines = path.read_text(encoding="utf-8").splitlines()
    return [line for line in lines if line.strip() and not line.startswith("#")]


def paragraph(fragment: str) -> str:
    if fragment.startswith("display "):
        return f"<w:p><m:oMathPara><m:oMath>{fragment.removeprefix('display ')}</m:oMath></m:oMathPara></w:p>"
    return f"<w:p><m:oMath>{fragment}</m:oMath></w:p>"


def docx(fragments: list[str]) -> bytes:
    body = "".join(paragraph(fragment) for fragment in fragments)
    document = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<w:document xmlns:w="{W}" xmlns:m="{M}"><w:body>{body}</w:body></w:document>'
    )
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("[Content_Types].xml", CONTENT_TYPES)
        archive.writestr("_rels/.rels", RELS)
        archive.writestr("word/document.xml", document)
    return buffer.getvalue()


def blocks(command: list[str], data: bytes, name: str) -> list:
    result = subprocess.run(
        [*command, "-f", "docx", "-t", "json"],
        input=data,
        capture_output=True,
        env={**os.environ, "GHCRTS": "-M3g"},
        timeout=120,
        check=False,
    )
    if result.returncode != 0:
        raise SystemExit(f"{name} exited with {result.returncode}: {result.stderr.decode(errors='replace')}")
    return json.loads(result.stdout)["blocks"]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--weavon", default=str(cargo_binary("weavon", "release")))
    parser.add_argument("--native", action="store_true")
    parser.add_argument("corpus", nargs="?", default=str(pathlib.Path(__file__).with_name("omml_corpus.txt")))
    args = parser.parse_args()

    pandoc = os.environ.get("WEAVON_ORACLE_PANDOC")
    oracle.checked_oracle(pandoc)
    if not pathlib.Path(args.weavon).is_file():
        raise SystemExit(f"{args.weavon} does not exist. Build Weavon first.")

    fragments = read_corpus(pathlib.Path(args.corpus))
    data = docx(fragments)
    want = blocks([pandoc], data, "the oracle")
    weavon = [args.weavon] if args.native else [args.weavon, "--compat=pandoc-" + oracle.declared_number()]
    got = blocks(weavon, data, "Weavon")
    if len(want) != len(fragments) or len(got) != len(fragments):
        print(f"{len(fragments)} fragments, {len(want)} oracle blocks, {len(got)} Weavon blocks")
        return 1

    differences = 0
    for fragment, expected, actual in zip(fragments, want, got):
        if expected != actual:
            differences += 1
            print(fragment)
            print(f"  oracle  {json.dumps(expected['c'], ensure_ascii=False)}")
            print(f"  weavon  {json.dumps(actual['c'], ensure_ascii=False)}")
    print(f"{differences} of {len(fragments)} fragments differ")
    return 1 if differences else 0


if __name__ == "__main__":
    sys.exit(main())
