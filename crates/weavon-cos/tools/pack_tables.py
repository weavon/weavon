#!/usr/bin/env python3
"""Generate or verify crates/weavon-cos/src/tables.rs.

It holds the tables of tools/tables/*.txt and the texts of the `cold!` and
`say!` calls in src, each in a zlib stream.

Usage:
    python3 -B crates/weavon-cos/tools/pack_tables.py
    python3 -B crates/weavon-cos/tools/pack_tables.py --check
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import zlib
from pathlib import Path

TOOLS_DIR = Path(__file__).resolve().parent
CRATE_DIR = TOOLS_DIR.parent
REPO_ROOT = CRATE_DIR.parents[1]
TABLES_DIR = TOOLS_DIR / "tables"
SRC_DIR = CRATE_DIR / "src"
OUT_PATH = SRC_DIR / "tables.rs"

sys.path.insert(0, str(REPO_ROOT / "tools"))
import source_anchor  # noqa: E402

TABLES: tuple[tuple[str, str, str], ...] = (
    ("NAMES_SYNTAX", "names_syntax.txt", " "),
    ("XMP_SCHEMAS", "xmp_schemas.txt", "\n"),
    ("XMP_STRUCTURES", "xmp_structures.txt", "\n"),
    ("XMP_VALUE_TYPES", "xmp_value_types.txt", " "),
    ("GLYPH_TEXT", "glyph_text.txt", ""),
    ("CMAP_SYNTAX", "cmap_syntax.txt", " "),
    ("INFLECTION_SUFFIXES", "inflection_suffixes.txt", " "),
    ("COMPOUND_PAIRS", "compound_pairs.txt", " "),
    ("COMPOUND_PREFIXES", "compound_prefixes.txt", " "),
)


def load_table(filename: str, separator: str) -> bytes:
    path = TABLES_DIR / filename
    raw = path.read_text(encoding="utf-8")
    lines = [
        line
        for line in raw.splitlines()
        if line and not line.startswith("#")
    ]
    return separator.join(lines).encode("utf-8")


MESSAGE_CALL = re.compile(
    r'''(?<!\w)(?:cold|say)!\(\s*(?:r(#*)"(.*?)"\1|"((?:[^"\\]|\\.)*)")''', re.DOTALL
)
ESCAPE = re.compile(r"\\(?:u\{([0-9a-fA-F_]+)\}|x([0-9a-fA-F]{2})|\n\s*|(.))")
NAMED_ESCAPES = {"n": "\n", "r": "\r", "t": "\t", "0": "\0"}


def unescape(match: re.Match[str]) -> str:
    code = match[1] or match[2]
    if code:
        return chr(int(code.replace("_", ""), 16))
    return NAMED_ESCAPES.get(match[3], match[3] or "")


def collect_messages() -> list[str]:
    texts: set[str] = set()
    for path in SRC_DIR.rglob("*.rs"):
        if path != OUT_PATH:
            source = path.read_text(encoding="utf-8").replace("\r\n", "\n")
            for call in MESSAGE_CALL.finditer(source):
                plain = call[3] is None
                texts.add(call[2] if plain else ESCAPE.sub(unescape, call[3]))
    for text in texts:
        if any(char < " " and char not in "\n\r\t" for char in text):
            raise ValueError(f"control character in the message {text!r}")
    return sorted(texts)


def format_blob(data: bytes) -> str:
    rows = []
    for offset in range(0, len(data), 16):
        chunk = data[offset : offset + 16]
        rows.append("    " + ", ".join(f"0x{byte:02X}" for byte in chunk) + ",")
    return "\n".join(rows)


def format_digest(digest: bytes) -> str:
    rows = []
    for offset in range(0, len(digest), 13):
        chunk = digest[offset : offset + 13]
        rows.append("                    " + ", ".join(f"0x{byte:02x}" for byte in chunk) + ",")
    return "\n".join(rows)


def render() -> str:
    parts: list[tuple[str, str, str, bytes]] = []
    slots: list[tuple[int, int]] = []
    cursor = 0
    for const_name, filename, separator in TABLES:
        data = load_table(filename, separator)
        end = cursor + len(data)
        if end > 0xFFFF:
            raise ValueError(f"table buffer length {end} exceeds u16::MAX")
        slots.append((cursor, end))
        parts.append((const_name, filename, separator, data))
        cursor = end

    raw = b"".join(data for _, _, _, data in parts)
    blob = zlib.compress(raw, 9)
    messages = collect_messages()
    message_blob = zlib.compress("\x0c".join(messages).encode("utf-8"), 9)
    message_rows = "\n".join(
        f"    {json.dumps(text, ensure_ascii=False)}," for text in messages
    )

    consts = "\n".join(
        f"pub(crate) const {const_name}: usize = {index};"
        for index, (const_name, _, _, _) in enumerate(parts)
    )
    slot_rows = "\n".join(f"    ({start}, {end})," for start, end in slots)
    checksum_rows = "\n".join(
        "            (\n"
        f"                {const_name},\n"
        "                [\n"
        f"{format_digest(hashlib.sha256(data).digest())}\n"
        "                ],\n"
        "            ),"
        for const_name, _, _, data in parts
    )
    source_rows = "\n".join(
        "            (\n"
        f"                {const_name},\n"
        "                include_str!(concat!(\n"
        '                    env!("CARGO_MANIFEST_DIR"),\n'
        f'                    "/tools/tables/{filename}"\n'
        "                )),\n"
        f'                "{separator.encode("unicode_escape").decode("ascii")}",\n'
        "            ),"
        for const_name, filename, separator, _ in parts
    )

    return (
        "//! Lazily inflated lookup tables and cold messages for `weavon-cos`.\n"
        "//!\n"
        "//! Generated from `crates/weavon-cos/tools/tables/*.txt` and from the `cold!`\n"
        "//! and `say!` calls in `crates/weavon-cos/src` by\n"
        "//! `python3 -B crates/weavon-cos/tools/pack_tables.py`.\n"
        "\n"
        "use std::fmt;\n"
        "use std::sync::OnceLock;\n"
        "\n"
        "use weavon_core::{MessageId, MessageTable};\n"
        "\n"
        f"{consts}\n"
        "\n"
        f"const UNCOMPRESSED_LEN: usize = {len(raw)};\n"
        "\n"
        f"static SLOTS: [(u16, u16); {len(slots)}] = [\n"
        f"{slot_rows}\n"
        "];\n"
        "\n"
        "#[rustfmt::skip]\n"
        f"static BLOB: &[u8; {len(blob)}] = &[\n"
        f"{format_blob(blob)}\n"
        "];\n"
        "\n"
        "static CACHE: OnceLock<String> = OnceLock::new();\n"
        "\n"
        "#[inline(never)]\n"
        "pub(crate) fn get(id: usize) -> &'static str {\n"
        "    let text = CACHE.get_or_init(|| weavon_core::inflate_text(BLOB, UNCOMPRESSED_LEN));\n"
        "    let (start, end) = SLOTS.get(id).copied().unwrap_or((0, 0));\n"
        "    text.get(usize::from(start)..usize::from(end))\n"
        "        .unwrap_or_default()\n"
        "}\n"
        "\n"
        "/// The texts of the messages in their order. Only the compiler reads them.\n"
        "#[rustfmt::skip]\n"
        "const MESSAGES: &[&str] = &[\n"
        f"{message_rows}\n"
        "];\n"
        "\n"
        "#[rustfmt::skip]\n"
        f"static MESSAGE_BLOB: &[u8; {len(message_blob)}] = &[\n"
        f"{format_blob(message_blob)}\n"
        "];\n"
        "\n"
        "pub(crate) const fn cold_id(text: &str, values: usize) -> MessageId {\n"
        "    weavon_core::message_id(MESSAGES, text, values)\n"
        "}\n"
        "\n"
        "#[cold]\n"
        "#[inline(never)]\n"
        "pub(crate) fn cold(id: MessageId) -> &'static str {\n"
        "    static TABLE: MessageTable = MessageTable::new();\n"
        "    weavon_core::nth_message(&TABLE, MESSAGE_BLOB, id)\n"
        "}\n"
        "\n"
        "#[cold]\n"
        "#[inline(never)]\n"
        "pub(crate) fn shown(id: MessageId, values: &[&dyn fmt::Display]) -> String {\n"
        "    weavon_core::format_template(cold(id), values)\n"
        "}\n"
        "\n"
        "#[cold]\n"
        "#[inline(never)]\n"
        "pub(crate) fn show_one(id: MessageId, value: &dyn fmt::Display) -> String {\n"
        "    shown(id, &[value])\n"
        "}\n"
        "\n"
        "#[cold]\n"
        "#[inline(never)]\n"
        "pub(crate) fn show_two(id: MessageId, a: &dyn fmt::Display, b: &dyn fmt::Display) -> String {\n"
        "    shown(id, &[a, b])\n"
        "}\n"
        "\n"
        "#[cfg(test)]\n"
        "mod tests {\n"
        "    use super::*;\n"
        "    use weavon_core::shared::sha256;\n"
        "\n"
        "    fn parse_source(raw: &str, sep: &str) -> String {\n"
        "        let lines: Vec<&str> = raw\n"
        "            .lines()\n"
        "            .filter(|line| !line.is_empty() && !line.starts_with('#'))\n"
        "            .collect();\n"
        "        lines.join(sep)\n"
        "    }\n"
        "\n"
        "    #[test]\n"
        "    fn unpacked_tables_match_expected_checksums() {\n"
        "        let expected: &[(usize, [u8; 32])] = &[\n"
        f"{checksum_rows}\n"
        "        ];\n"
        "        for &(id, digest) in expected {\n"
        '            assert_eq!(sha256(get(id).as_bytes()), digest, "table {id}");\n'
        "        }\n"
        '        assert_eq!(get(usize::MAX), "");\n'
        "    }\n"
        "\n"
        "    #[test]\n"
        "    fn unpacked_tables_match_plain_text_sources() {\n"
        "        let sources: &[(usize, &str, &str)] = &[\n"
        f"{source_rows}\n"
        "        ];\n"
        "        for &(id, raw, sep) in sources {\n"
        "            let expected = parse_source(raw, sep);\n"
        '            assert_eq!(get(id).as_bytes(), expected.as_bytes(), "table {id}");\n'
        "        }\n"
        "    }\n"
        "\n"
        "    #[test]\n"
        "    fn unpacked_messages_match_their_sources() {\n"
        "        for (id, text) in MESSAGES.iter().enumerate() {\n"
        "            assert_eq!(cold(MessageId(id as u16)), *text);\n"
        "        }\n"
        "    }\n"
        "}\n"
    )


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Generate or verify crates/weavon-cos/src/tables.rs from tools/tables/*.txt."
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Verify that crates/weavon-cos/src/tables.rs matches the generated output.",
    )
    args = parser.parse_args()

    generated = render()
    if args.check:
        current = source_anchor.Source(__file__, OUT_PATH).text
        if current != generated:
            for lineno, (a, b) in enumerate(
                zip(current.splitlines(), generated.splitlines()), start=1
            ):
                if a != b:
                    sys.stderr.write(
                        f"tables.rs differs at line {lineno}:\n  got:  {a!r}\n  want: {b!r}\n"
                    )
                    break
            else:
                sys.stderr.write(
                    f"tables.rs length differs: got {len(current)} bytes, want {len(generated)} bytes\n"
                )
            sys.stderr.write(
                "Run `python3 -B crates/weavon-cos/tools/pack_tables.py` to regenerate.\n"
            )
            return 1
        return 0

    OUT_PATH.write_text(generated, encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
