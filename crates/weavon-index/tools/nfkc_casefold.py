#!/usr/bin/env python3
"""Writes crates/weavon-index/src/fold_table.rs, the NFKC_Casefold mapping.

Usage: nfkc_casefold.py UCD_DIR

UCD_DIR holds two files of the Unicode Character Database 18.0.0, the version
of the NFC tables of weavon_core::shared:
  https://www.unicode.org/Public/18.0.0/ucd/DerivedNormalizationProps.txt
  (SHA-256 98ac7f67d985fe781e317f6182e885e94cabb0c314769e6dd73e48b226931ccd)
  https://www.unicode.org/Public/18.0.0/ucd/UnicodeData.txt
  (SHA-256 0736451de439ae7baf1425136617da495e09ee5afbe6e394374db7009ea08950)

`fold.rs` maps each character of a text and then applies NFC, as the
header of the data file requires for strings.

The script checks that each NFC_QC=No code point has a mapping and that no
mapping holds one. So only a character with a canonical combining class that
is not zero or with NFC_QC=Maybe makes NFC change a string of mapped
characters.

The mapping leaves out the CJK compatibility ideographs, because their mapping
is their canonical decomposition, which weavon_core::shared holds. The script
checks this against UnicodeData.txt.

`pack` writes the table as a text in columns, and `RangeTable::unpack` in
`fold.rs` reads them. Neighbours with the same gap, span and length share one
entry with a count, so the reader has half of the text to read. The stream is
raw LZMA1 (`lc=2, lp=0, pb=0`) with a little-endian `u32` length prefix for
`weavon_data::lzma_decompress_prefix`.
"""
import hashlib
import itertools
import lzma
import os
import struct
import sys

INPUTS = {
    "DerivedNormalizationProps.txt": "98ac7f67d985fe781e317f6182e885e94cabb0c314769e6dd73e48b226931ccd",
    "UnicodeData.txt": "0736451de439ae7baf1425136617da495e09ee5afbe6e394374db7009ea08950",
}
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "src", "fold_table.rs")
PER_LINE = 32
ASCII_FAST_PATH_END = 0x80
COMPATIBILITY_IDEOGRAPHS = (range(0xF900, 0xFB00), range(0x2F800, 0x2FA20))
SURROGATES = range(0xD800, 0xE000)


def read_properties(path):
    mappings, quick_check = {}, {}
    for line in open(path, encoding="utf-8"):
        fields = [field.strip() for field in line.split("#", 1)[0].split(";")]
        if len(fields) != 3 or fields[1] not in ("NFKC_CF", "NFC_QC"):
            continue
        first, _, last = fields[0].partition("..")
        for code in range(int(first, 16), int(last or first, 16) + 1):
            if fields[1] == "NFC_QC":
                quick_check[code] = fields[2]
            elif code >= ASCII_FAST_PATH_END:
                mappings[code] = "".join(chr(int(part, 16)) for part in fields[2].split())
    return mappings, quick_check


def canonical_decompositions(path):
    single = {}
    for line in open(path, encoding="utf-8"):
        fields = line.split(";")
        if fields[5] and not fields[5].startswith("<"):
            single[int(fields[0], 16)] = [int(part, 16) for part in fields[5].split()]

    def full(code):
        return "".join(map(full, single[code])) if code in single else chr(code)

    return {code: full(code) for code in single}


def ranges(mappings):
    out = []
    for code in sorted(mappings):
        target = mappings[code]
        if out and out[-1][1] == code - 1 and out[-1][2] == target:
            out[-1][1] = code
        else:
            out.append([code, code, target])
    return out


def number(value):
    """A character that holds a number. A text has no surrogate, so the character skips them."""
    return chr(value if value < SURROGATES[0] else value + len(SURROGATES))


def pack(entries):
    assert sum(len(target.encode("utf-8")) for _, _, target in entries) < 1 << 16
    shapes, steps, rest = [], "", ""
    end = distance = 0
    for first, last, target in entries:
        shapes.append((first - end, last - first, len(target)))
        end = last + 1
        step = ord(target[0]) - first - distance if target else 0
        distance += step
        steps += number(step * 2 if step >= 0 else step * -2 - 1)
        rest += target[1:]
    repeats, gaps, spans, lengths = ("" for _ in range(4))
    for (gap, span, length), same in itertools.groupby(shapes):
        repeats += number(len(list(same)) - 1)
        gaps += number(gap)
        spans += number(span)
        lengths += number(length)
    columns = [repeats, gaps, spans, lengths, steps, rest]
    return "".join([number(len(column.encode("utf-8"))) for column in columns] + columns)


def compress(data):
    filters = [
        {
            "id": lzma.FILTER_LZMA1,
            "lc": 2,
            "lp": 0,
            "pb": 0,
            "dict_size": 65536,
            "preset": 9 | lzma.PRESET_EXTREME,
        }
    ]
    coded = lzma.compress(data, format=lzma.FORMAT_RAW, filters=filters)
    assert coded[0] == 0
    return struct.pack("<I", len(data)) + coded[1:]


def rust_bytes(name, data):
    lines = [f"pub(crate) static {name}: [u8; {len(data)}] = ["]
    for start in range(0, len(data), PER_LINE):
        lines.append("    " + ", ".join(map(str, data[start : start + PER_LINE])) + ",")
    return lines + ["];"]


def write(entries):
    text = pack(entries).encode("utf-8")
    lines = [
        "// @generated by crates/weavon-index/tools/nfkc_casefold.py. Do not edit.",
        "",
        f"pub(crate) const TEXT_BYTES: usize = {len(text)};",
        *rust_bytes("MAPPING", compress(text)),
        "",
    ]
    with open(OUT, "w", encoding="utf-8", newline="\n") as handle:
        handle.write("\n".join(lines))


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    paths = {name: os.path.join(sys.argv[1], name) for name in INPUTS}
    for name, path in paths.items():
        digest = hashlib.sha256(open(path, "rb").read()).hexdigest()
        if digest != INPUTS[name]:
            sys.exit(f"{path}: SHA-256 {digest}, expected {INPUTS[name]}")
    mappings, quick_check = read_properties(paths["DerivedNormalizationProps.txt"])
    never = {code for code, value in quick_check.items() if value == "N"}
    unmapped = sorted(code for code in never if code not in mappings)
    if unmapped:
        sys.exit(f"NFC_QC=No without an NFKC_CF mapping: {unmapped[:5]}")
    if any(ord(char) in never for target in mappings.values() for char in target):
        sys.exit("an NFKC_CF mapping holds an NFC_QC=No character")
    decompositions = canonical_decompositions(paths["UnicodeData.txt"])
    for code in (code for block in COMPATIBILITY_IDEOGRAPHS for code in block):
        if mappings.pop(code, chr(code)) != decompositions.get(code, chr(code)):
            sys.exit(f"U+{code:04X} does not map to its canonical decomposition")
    entries = ranges(mappings)
    write(entries)
    print(f"wrote {len(entries)} ranges to {os.path.normpath(OUT)}")


if __name__ == "__main__":
    main()
