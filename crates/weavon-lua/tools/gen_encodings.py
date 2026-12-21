#!/usr/bin/env python3
"""Generate crates/weavon-lua/src/encodings.lzma from standard IANA/Unicode
codec tables (verified against the Pandoc 3.14 black-box oracle).

Format of uncompressed payload:
  Each entry stores the signed difference between a code point and its
  prediction. The prediction is the previous code point of the table.
  GBK contains GB 2312, and CP949 contains KS X 1001. The cells of the older
  standard come first. Most of the other cells list the rest of one Unicode
  block in code point order. There, the prediction is the next code point of
  the block that the older standard does not have.
  Zigzag encoding maps small differences to small unsigned values.
  All high bytes precede all low bytes.
  Counts (in u16 entries):
    - 31 single-byte encodings * 128 = 3,968
    - JIS X 0208 (94 * 94)           = 8,836
    - GBK (126 * 190)                = 23,940
    - Big5 (126 * 157)               = 19,782
    - CP949 (126 * 178)              = 22,428
    Total u16 entries                = 78,954 (157,908 bytes uncompressed)
"""

import lzma
import os

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "src", "encodings.lzma")

SINGLE_BYTE = [
    ("ISO-8859-2", "iso8859_2"),
    ("ISO-8859-3", "iso8859_3"),
    ("ISO-8859-4", "iso8859_4"),
    ("ISO-8859-5", "iso8859_5"),
    ("ISO-8859-6", "iso8859_6"),
    ("ISO-8859-7", "iso8859_7"),
    ("ISO-8859-8", "iso8859_8"),
    ("ISO-8859-9", "iso8859_9"),
    ("ISO-8859-10", "iso8859_10"),
    ("ISO-8859-11", "iso8859_11"),
    ("ISO-8859-13", "iso8859_13"),
    ("ISO-8859-14", "iso8859_14"),
    ("ISO-8859-15", "iso8859_15"),
    ("ISO-8859-16", "iso8859_16"),
    ("CP1250", "cp1250"),
    ("CP1251", "cp1251"),
    ("CP1252", "cp1252"),
    ("CP1253", "cp1253"),
    ("CP1254", "cp1254"),
    ("CP1255", "cp1255"),
    ("CP1256", "cp1256"),
    ("CP1257", "cp1257"),
    ("CP1258", "cp1258"),
    ("KOI8-R", "koi8_r"),
    ("KOI8-U", "koi8_u"),
    ("MACROMAN", "mac_roman"),
    ("CP437", "cp437"),
    ("CP850", "cp850"),
    ("CP852", "cp852"),
    ("CP866", "cp866"),
    ("CP874", "cp874"),
]

# IBM/macOS CP874 additional 8 positions (0xDB..0xDE, 0xFC..0xFF) beyond Windows-874
CP874_EXTRA = {
    0xDB: 0x0E49,
    0xDC: 0x0E4A,
    0xDD: 0x0E4B,
    0xDE: 0x0E4C,
    0xFC: 0x00A2,
    0xFD: 0x00AC,
    0xFE: 0x00A6,
    0xFF: 0x00A0,
}


def decode_1(codec, b):
    try:
        s = bytes([b]).decode(codec)
        return ord(s) if len(s) == 1 and ord(s) <= 0xFFFF else 0
    except UnicodeDecodeError:
        return 0


def decode_2(codec, b1, b2):
    try:
        s = bytes([b1, b2]).decode(codec)
        return ord(s) if len(s) == 1 and ord(s) <= 0xFFFF else 0
    except UnicodeDecodeError:
        return 0


# The first row of the older standard that GBK and CP949 extend.
ROW_OF_LEAD_A1 = 0xA1 - 0x81
GBK = {"width": 190, "standard_column": 96, "completed_block": range(0x4E00, 0x9FA6)}
CP949 = {"width": 178, "standard_column": 84, "completed_block": range(0xAC00, 0xD7A4)}


def deltas(table):
    previous = 0
    for value in table:
        yield value - previous
        previous = value


def extended_deltas(table, width, standard_column, completed_block):
    def is_standard(cell):
        return cell // width >= ROW_OF_LEAD_A1 and cell % width >= standard_column

    standard = [value for cell, value in enumerate(table) if is_standard(cell)]
    yield from deltas(standard)
    known = set(standard)
    following = completed_block.start
    for cell, value in enumerate(table):
        if is_standard(cell):
            continue
        while following in known:
            following += 1
        yield value - following
        if value in completed_block:
            following = value + 1


def zigzag(delta):
    delta = (delta + 32768) % 65536 - 32768
    return (delta << 1) ^ (delta >> 15)


def compress(raw):
    """One LZMA1 stream for `weavon_data::lzma_decompress_prefix`."""
    filters = [{"id": lzma.FILTER_LZMA1, "preset": 9 | lzma.PRESET_EXTREME, "lc": 2, "lp": 0, "pb": 0}]
    stream = lzma.compress(raw, format=lzma.FORMAT_RAW, filters=filters)
    # The first byte of an LZMA range coder stream is always zero. The decoder does not read it.
    return len(raw).to_bytes(4, "little") + stream[1:]


def main():
    u16s = []

    # 1. Single-byte tables (31 * 128)
    for name, codec in SINGLE_BYTE:
        for b in range(0x80, 0x100):
            if name == "CP874" and b in CP874_EXTRA:
                cp = CP874_EXTRA[b]
            else:
                cp = decode_1(codec, b)
            u16s.append(cp)

    # 2. JIS X 0208 (94 * 94) via EUC-JP 0xA1..=0xFE x 0xA1..=0xFE
    for r in range(0xA1, 0xFF):
        for c in range(0xA1, 0xFF):
            u16s.append(decode_2("euc_jp", r, c))

    # 3. GBK (126 * 190)
    gbk_trails = list(range(0x40, 0x7F)) + list(range(0x80, 0xFF))
    for b1 in range(0x81, 0xFF):
        for b2 in gbk_trails:
            u16s.append(decode_2("gbk", b1, b2))

    # 4. Big5 (126 * 157)
    big5_trails = list(range(0x40, 0x7F)) + list(range(0xA1, 0xFF))
    for b1 in range(0x81, 0xFF):
        for b2 in big5_trails:
            u16s.append(decode_2("big5", b1, b2))

    # 5. CP949 (126 * 178)
    cp949_trails = list(range(0x41, 0x5B)) + list(range(0x61, 0x7B)) + list(range(0x81, 0xFF))
    for b1 in range(0x81, 0xFF):
        for b2 in cp949_trails:
            u16s.append(decode_2("cp949", b1, b2))

    assert len(u16s) == 31 * 128 + 94 * 94 + 126 * 190 + 126 * 157 + 126 * 178

    single_byte, jis = 31 * 128, 94 * 94
    gbk = single_byte + jis
    big5 = gbk + 126 * 190
    cp949 = big5 + 126 * 157
    values = [
        zigzag(delta)
        for table in (
            deltas(u16s[:single_byte]),
            deltas(u16s[single_byte:gbk]),
            extended_deltas(u16s[gbk:big5], **GBK),
            deltas(u16s[big5:cp949]),
            extended_deltas(u16s[cp949:], **CP949),
        )
        for delta in table
    ]
    hi = bytes(v >> 8 for v in values)
    lo = bytes(v & 0xFF for v in values)
    compressed = compress(hi + lo)
    with open(OUT, "wb") as f:
        f.write(compressed)
    print(f"Wrote {OUT}: {len(u16s)} u16 entries -> {len(compressed)} bytes")


if __name__ == "__main__":
    main()
