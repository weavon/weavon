#!/usr/bin/env python3
"""Packs crates/weavon-docx/tools/cold_slots.txt into crates/weavon-docx/src/cold.rs.

Run with --check to verify that src/cold.rs matches cold_slots.txt byte for byte.
Run without arguments to rewrite the generated section of src/cold.rs in place.
"""

from __future__ import annotations

import argparse
import re
import sys
import zlib
from pathlib import Path

CRATE_DIR = Path(__file__).resolve().parent.parent
ROOT = CRATE_DIR.parent.parent
SLOTS_PATH = CRATE_DIR / "tools" / "cold_slots.txt"
COLD_RS_PATH = CRATE_DIR / "src" / "cold.rs"

sys.path.insert(0, str(ROOT / "tools"))
import source_anchor  # noqa: E402

START_ANCHOR = "pub(crate) const SYM_SYMBOL: usize = 0;"
END_ANCHOR = "\nstruct Pool {"
NAME_RE = re.compile(r"^_?[A-Z][A-Z0-9_]*$")
ESCAPES = {
    "\\": "\\",
    "0": "\x00",
    "n": "\n",
    "r": "\r",
    "t": "\t",
}


def unescape_slot(raw: str, line_no: int) -> str:
    out: list[str] = []
    i = 0
    n = len(raw)
    while i < n:
        ch = raw[i]
        if ch != "\\":
            out.append(ch)
            i += 1
            continue
        if i + 1 >= n or raw[i + 1] not in ESCAPES:
            bad = raw[i : i + 2]
            raise ValueError(f"{SLOTS_PATH.name}:{line_no}: invalid escape {bad!r}")
        out.append(ESCAPES[raw[i + 1]])
        i += 2
    value = "".join(out)
    if "\x1f" in value:
        raise ValueError(
            f"{SLOTS_PATH.name}:{line_no}: slot contains pool delimiter 0x1F"
        )
    return value


def parse_slots(text: str) -> list[tuple[str, str]]:
    slots: list[tuple[str, str]] = []
    seen: set[str] = set()
    for line_no, raw_line in enumerate(text.splitlines(), start=1):
        if not raw_line or raw_line.startswith("#"):
            continue
        if "\t" not in raw_line:
            raise ValueError(f"{SLOTS_PATH.name}:{line_no}: missing tab separator")
        name, encoded = raw_line.split("\t", 1)
        if not NAME_RE.match(name):
            raise ValueError(f"{SLOTS_PATH.name}:{line_no}: invalid slot name {name!r}")
        if name in seen:
            raise ValueError(f"{SLOTS_PATH.name}:{line_no}: duplicate slot name {name!r}")
        seen.add(name)
        slots.append((name, unescape_slot(encoded, line_no)))
    if not slots:
        raise ValueError(f"{SLOTS_PATH.name}: no slots found")
    return slots


def format_bytes(data: bytes) -> str:
    lines = ["const DATA: &[u8] = &["]
    current = "   "
    for byte in data:
        token = f" {byte},"
        if len(current) + len(token) > 99:
            lines.append(current)
            current = "   " + token
        else:
            current += token
    if current != "   ":
        lines.append(current)
    lines.append("];")
    return "\n".join(lines)


def render_generated(slots: list[tuple[str, str]]) -> str:
    raw = "\x1f".join(value for _, value in slots).encode("utf-8")
    compressed = zlib.compress(raw, 9)
    lines = [
        f"pub(crate) const {name}: usize = {index};"
        for index, (name, _) in enumerate(slots)
        if not name.startswith("_")
    ]
    lines.append("")
    lines.append(f"const COUNT: usize = {len(slots)};")
    lines.append(f"const RAW_LEN: usize = {len(raw)};")
    lines.append(format_bytes(compressed))
    return "\n".join(lines) + "\n"


def build_cold_rs(cold_source: source_anchor.Source, generated: str) -> str:
    start = cold_source.index(START_ANCHOR)
    end = cold_source.index(END_ANCHOR, start)
    return cold_source.text[:start] + generated + cold_source.text[end:]


def run(
    check: bool,
    slots_path: Path = SLOTS_PATH,
    cold_rs_path: Path = COLD_RS_PATH,
) -> int:
    slots = parse_slots(slots_path.read_text(encoding="utf-8"))
    cold_source = source_anchor.Source(__file__, cold_rs_path)
    expected = build_cold_rs(cold_source, render_generated(slots))

    if check:
        if cold_source.text != expected:
            for line_no, (got, want) in enumerate(
                zip(cold_source.text.splitlines(), expected.splitlines()), start=1
            ):
                if got != want:
                    print(
                        f"cold.rs out of sync with cold_slots.txt at line {line_no}:\n"
                        f"  got : {got}\n"
                        f"  want: {want}",
                        file=sys.stderr,
                    )
                    break
            else:
                print(
                    f"cold.rs length mismatch: got {len(cold_source.text)} bytes, want {len(expected)} bytes",
                    file=sys.stderr,
                )
            return 1
        print(f"pack_cold: ok ({len(slots)} slots)")
        return 0

    cold_rs_path.write_text(expected, encoding="utf-8")
    print(f"pack_cold: wrote {cold_rs_path.name} ({len(slots)} slots)")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="Verify src/cold.rs matches cold_slots.txt without modifying files.",
    )
    args = parser.parse_args(argv)
    return run(check=args.check)


if __name__ == "__main__":
    source_anchor.guarded(lambda: sys.exit(main()))
