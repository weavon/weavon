#!/usr/bin/env python3
"""Writes the MIME table of `weavon-archive` from the declared Pandoc oracle.

Usage:
    python3 tools/mime-table/probe.py [--candidates FILE ...] [PANDOC]

PANDOC is the oracle that spec/inventory/oracle.json declares. The default
is $WEAVON_ORACLE_PANDOC.

The script learns the table only by running the oracle. It converts one
document with an image for each candidate extension three times:

- to HTML, where the element shows whether Pandoc knows the extension: an
  unknown extension gives `img`, as an image type does;
- to HTML with `--embed-resources`, where the data URI shows the type;
- to EPUB, where the media file name shows the extension that Pandoc gives
  each type.

The candidates are the extensions of the current table, the extensions in
each FILE (Apache `mime.types` lines or one extension on each line), the
extensions that the Python `mimetypes` module knows, and each string of one
to three ASCII letters or digits.

The script writes `crates/weavon-archive/data/mime.tsv`, one known extension
and its type on each line, and `crates/weavon-archive/cold_tables/
mime_exceptions.txt`, the preferred extension of each type for which it is
not the last extension of that type in the table.
"""

import argparse
import gzip
import itertools
import mimetypes
import os
import pathlib
import re
import string
import subprocess
import sys
import tempfile
import zipfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

import oracle  # noqa: E402

TABLE = ROOT / "crates/weavon-archive/data/mime.tsv"
EXCEPTIONS = ROOT / "crates/weavon-archive/cold_tables/mime_exceptions.txt"
OCTET_STREAM = "application/octet-stream"
EXTENSION = re.compile(r"[a-z0-9][a-z0-9+_-]*")
SHORT = 3
BATCH = 4000


def table_rows(path: pathlib.Path) -> list[tuple[str, str]]:
    if not path.exists():
        return []
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if line and not line.startswith("#"):
            ext, mime = line.split("\t")
            rows.append((ext, mime))
    return rows


def file_extensions(path: pathlib.Path) -> set[str]:
    found = set()
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        words = line.split("#", 1)[0].split()
        if len(words) == 1:
            found.add(words[0].lstrip("."))
        elif len(words) > 1 and "/" in words[0]:
            found.update(words[1:])
    return found


def candidates(files: list[pathlib.Path]) -> list[str]:
    found = {ext for ext, _ in table_rows(TABLE)}
    for path in files:
        found |= file_extensions(path)
    mimetypes.init()
    found |= {ext.lstrip(".") for ext in mimetypes.types_map}
    alphabet = string.ascii_lowercase + string.digits
    for length in range(1, SHORT + 1):
        found |= {"".join(chars) for chars in itertools.product(alphabet, repeat=length)}
    return sorted(ext for ext in {e.lower() for e in found} if EXTENSION.fullmatch(ext))


def run(program: str, args: list[str], cwd: str) -> bytes:
    result = subprocess.run(
        ["perl", "-e", "alarm 900; exec @ARGV", program, *args],
        cwd=cwd,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        env={**os.environ, "GHCRTS": "-M3g"},
        check=False,
    )
    if result.returncode != 0:
        raise SystemExit(f"{program} {' '.join(args)} failed: {result.stderr.decode()}")
    return result.stdout


def tags(html: bytes, pattern: str) -> list[tuple[str, str]]:
    text = html.decode().replace("\n", " ")
    return re.findall(rf'<(img|video|audio|embed) src="{pattern}', text)


def contents(ext: str) -> bytes:
    """Pandoc decompresses a `.gz` or `.svgz` file before it finds the type."""
    if ext == "svgz":
        return gzip.compress(b'<svg xmlns="http://www.w3.org/2000/svg"/>', mtime=0)
    if ext == "gz":
        return gzip.compress(b"x", mtime=0)
    return b"x"


def probe(program: str, exts: list[str]) -> tuple[list[tuple[str, str]], dict[str, str]]:
    with tempfile.TemporaryDirectory() as work:
        for ext in exts:
            pathlib.Path(work, f"a.{ext}").write_bytes(contents(ext))
        pathlib.Path(work, "in.md").write_text(
            "".join(f"![](a.{ext})\n\n" for ext in exts), encoding="utf-8"
        )
        elements = tags(run(program, ["in.md", "-t", "html"], work), r"a\.([^\"]+)")
        types = tags(
            run(program, ["in.md", "-t", "html", "--embed-resources"], work), r"data:([^;,\"]*)"
        )
        run(program, ["in.md", "-o", "out.epub"], work)
        with zipfile.ZipFile(pathlib.Path(work, "out.epub")) as book:
            package = book.read("EPUB/content.opf").decode()
    if [ext for _, ext in elements] != exts or len(types) != len(exts):
        raise SystemExit("The oracle output does not have one media element for each candidate.")
    files = {
        int(number): suffix
        for number, suffix in re.findall(r'href="media/file(\d+)(?:\.([^"]*))?"', package)
    }
    known, preferred = [], {}
    for index, ext in enumerate(exts):
        element, mime = elements[index][0], types[index][1]
        if element == "img" and mime == OCTET_STREAM:
            continue
        if not files.get(index):
            raise SystemExit(f"The oracle gave no file extension to the type {mime} of .{ext}.")
        known.append((ext, mime))
        preferred.setdefault(mime, files[index])
    return known, preferred


def write(version: str, known: list[tuple[str, str]], preferred: dict[str, str]) -> None:
    TABLE.write_text(
        f"# The MIME type of each file extension that {version.replace('pandoc', 'Pandoc')}"
        " knows, from tools/mime-table/probe.py.\n"
        + "".join(f"{ext}\t{mime}\n" for ext, mime in known),
        encoding="utf-8",
    )
    last = {mime: ext for ext, mime in known}
    pairs = sorted((mime, ext) for mime, ext in preferred.items() if last[mime] != ext)
    EXCEPTIONS.write_bytes("\0".join(f"{mime}\0{ext}" for mime, ext in pairs).encode())


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--candidates", type=pathlib.Path, action="append", default=[])
    parser.add_argument("pandoc", nargs="?", default=os.environ.get("WEAVON_ORACLE_PANDOC"))
    args = parser.parse_args()
    version = oracle.checked_oracle(args.pandoc)
    exts = candidates(args.candidates)
    known, preferred = [], {}
    for start in range(0, len(exts), BATCH):
        batch_known, batch_preferred = probe(args.pandoc, exts[start : start + BATCH])
        known += batch_known
        for mime, ext in batch_preferred.items():
            preferred.setdefault(mime, ext)
    write(version, known, preferred)
    print(f"{len(exts)} candidates, {len(known)} known extensions, {len(preferred)} types")


if __name__ == "__main__":
    main()
