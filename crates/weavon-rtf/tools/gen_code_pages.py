#!/usr/bin/env python3
"""Generate the packed LZMA1 RTF code-page tables in src/lexer/code_pages.bin."""

import lzma
import struct
from pathlib import Path

ANSI = (
    8364, 129, 8218, 402, 8222, 8230, 8224, 8225, 710, 8240, 352, 8249, 338, 141, 381, 143,
    144, 8216, 8217, 8220, 8221, 8226, 8211, 8212, 732, 8482, 353, 8250, 339, 157, 382, 376,
)

MAC = (
    196, 197, 199, 201, 209, 214, 220, 225, 224, 226, 228, 227, 229, 231, 233, 232, 234, 235, 237,
    236, 238, 239, 241, 243, 242, 244, 246, 245, 250, 249, 251, 252, 221, 176, 162, 163, 167, 215,
    182, 223, 174, 169, 178, 180, 168, 179, 198, 216, 185, 177, 188, 189, 165, 181, 182, 183, 184,
    185, 190, 170, 186, 189, 230, 248, 191, 161, 172, 321, 402, 715, 198, 171, 187, 166, 160, 192,
    195, 213, 338, 339, 173, 209, 210, 211, 322, 213, 247, 215, 255, 376, 218, 164, 208, 240, 222,
    254, 253, 183, 226, 227, 228, 194, 202, 193, 203, 200, 205, 206, 207, 204, 211, 212, 240, 210,
    218, 219, 217, 305, 710, 732, 175, 728, 729, 730, 184, 733, 731, 711,
)

WINDOWS_PAGES = (1250, 1251, 1253, 1254, 1255, 1256, 1257, 1258)


def decode_page(codec: str) -> list[int]:
    return [ord(ch) for ch in bytes(range(128, 256)).decode(codec, errors="replace")]


def delta_encode(values: list[int] | tuple[int, ...]) -> list[int]:
    out = []
    acc = 0
    for value in values:
        out.append((value - acc) & 0xFFFF)
        acc = value
    return out


def pack_tables() -> bytes:
    pc = decode_page("cp437")
    pca = decode_page("cp850")
    pages = [
        delta_encode(MAC),
        delta_encode(pc),
        [(a - b) & 0xFFFF for a, b in zip(pca, pc)],
    ]
    for page in WINDOWS_PAGES:
        values = decode_page(f"cp{page}")
        pages.append(
            [
                (val - (ANSI[i] if i < 32 else 128 + i)) & 0xFFFF
                for i, val in enumerate(values)
            ]
        )
    raw = bytearray()
    for page in pages:
        for value in page:
            raw.extend(struct.pack("<H", value))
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
    coded = lzma.compress(bytes(raw), format=lzma.FORMAT_RAW, filters=filters)
    assert coded[0] == 0
    return struct.pack("<I", len(raw)) + coded[1:]


def main() -> None:
    output = Path(__file__).resolve().parents[1] / "src/lexer/code_pages.bin"
    output.write_bytes(pack_tables())


if __name__ == "__main__":
    main()
