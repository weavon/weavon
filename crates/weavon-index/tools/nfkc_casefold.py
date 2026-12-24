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

The second table holds each code point with a canonical combining class that
is not zero or with NFC_QC=Maybe. Only such a character makes NFC change a
string of mapped characters, because the script checks that each NFC_QC=No
code point has a mapping and that no mapping holds one. So `fold.rs` skips NFC
when the mapped text has none.

The mapping leaves out the CJK compatibility ideographs, because their mapping
is their canonical decomposition, which weavon_core::shared holds. The script
checks this against UnicodeData.txt.

`pack` writes each table in columns, and `RangeTable::unpack` in `fold.rs`
reads them. A column with small distances compresses better than rows. The
stream is raw LZMA for weavon_core::lzma_decompress_prefix.
"""
import hashlib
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
SUPPLEMENTARY = 0x40
# The literal and position settings are the ones of weavon_buildutil::lzma_compress.
LZMA = {"id": lzma.FILTER_LZMA1, "lc": 2, "lp": 0, "pb": 0, "dict_size": 1 << 20, "mode": lzma.MODE_NORMAL}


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


def combining_codes(path):
    codes = set()
    for line in open(path, encoding="utf-8"):
        fields = line.split(";")
        if int(fields[3]) != 0:
            codes.add(int(fields[0], 16))
    return codes


def code_ranges(codes):
    out = []
    for code in sorted(codes):
        if out and out[-1][1] == code - 1:
            out[-1][1] = code
        else:
            out.append([code, code])
    return out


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


def varint(value):
    out = bytearray()
    while value >= 0x80:
        out.append(value & 0x7F | 0x80)
        value >>= 7
    out.append(value)
    return out


def pack(entries):
    """The columns of the ranges, and then the high and the low bytes of the target characters.

    A length with the bit SUPPLEMENTARY has its characters in plane 1. The low
    byte of the first character is a distance to the range before.
    """
    assert sum(len(target.encode("utf-8")) for _, _, target in entries) < 1 << 16
    gaps, spans, lengths, highs, lows = (bytearray() for _ in range(5))
    end = lead = 0
    for first, last, target in entries:
        gaps += varint(first - end - 1)
        spans += varint(last - first)
        end = last
        codes = [ord(char) for char in target]
        planes = {code >> 16 for code in codes}
        assert len(codes) < SUPPLEMENTARY and planes in (set(), {0}, {1})
        lengths.append(len(codes) | (SUPPLEMENTARY if planes == {1} else 0))
        for at, code in enumerate(codes):
            highs.append(code >> 8 & 0xFF)
            lows.append((code - (lead if at == 0 else 0)) & 0xFF)
        lead = codes[0] if codes else lead
    return varint(len(entries)) + varint(len(highs)) + gaps + spans + lengths + highs + lows


def compress(data):
    """The smallest stream of the match finders, with the length of the data and no first zero byte."""
    streams = (
        lzma.compress(bytes(data), format=lzma.FORMAT_RAW, filters=[{**LZMA, "nice_len": length, "mf": finder}])
        for length in (16, 24, 32, 64, 273)
        for finder in (lzma.MF_BT2, lzma.MF_BT3, lzma.MF_BT4)
    )
    return struct.pack("<I", len(data)) + min(streams, key=len)[1:]


def rust_bytes(name, data):
    lines = [f"pub(crate) static {name}: [u8; {len(data)}] = ["]
    for start in range(0, len(data), PER_LINE):
        lines.append("    " + ", ".join(map(str, data[start : start + PER_LINE])) + ",")
    return lines + ["];"]


def write(entries, composing):
    lines = [
        "// @generated by crates/weavon-index/tools/nfkc_casefold.py. Do not edit.",
        "",
        *rust_bytes("TABLES", compress(pack(entries) + pack([(first, last, "") for first, last in composing]))),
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
    maybe = {code for code, value in quick_check.items() if value == "M"}
    composing = code_ranges(combining_codes(paths["UnicodeData.txt"]) | maybe)
    write(entries, composing)
    print(f"wrote {len(entries)} ranges and {len(composing)} composing ranges to {os.path.normpath(OUT)}")


if __name__ == "__main__":
    main()
