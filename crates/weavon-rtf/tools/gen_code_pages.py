#!/usr/bin/env python3
"""Generate the packed LZMA1 RTF code-page tables in src/lexer/windows.rs."""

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


def render(packed: bytes) -> str:
    hex_lines = []
    for start in range(0, len(packed), 16):
        chunk = ", ".join(f"0x{byte:02x}" for byte in packed[start : start + 16])
        hex_lines.append(f"    {chunk},")
    packed_block = "\n".join(hex_lines)
    return (
        "use std::sync::LazyLock;\n"
        "\n"
        "pub(super) const PAGE_COUNT: usize = 11;\n"
        "pub(super) const MAC_IDX: usize = 0;\n"
        "pub(super) const PC_IDX: usize = 1;\n"
        "pub(super) const PCA_IDX: usize = 2;\n"
        "\n"
        "const PACKED: &[u8] = &[\n"
        f"{packed_block}\n"
        "];\n"
        "\n"
        "static TABLES: LazyLock<Box<[[u16; 128]; PAGE_COUNT]>> = LazyLock::new(|| {\n"
        "    let mut tables = Box::new([[0u16; 128]; PAGE_COUNT]);\n"
        "    let Some(raw) = weavon_data::lzma_decompress_prefix(PACKED, PAGE_COUNT * 128 * 2) else {\n"
        "        return tables;\n"
        "    };\n"
        "    if raw.len() != PAGE_COUNT * 128 * 2 {\n"
        "        return tables;\n"
        "    }\n"
        "    for (page, dst) in tables.iter_mut().enumerate() {\n"
        "        let base = page * 256;\n"
        "        let mut acc = 0u16;\n"
        "        for (i, slot) in dst.iter_mut().enumerate() {\n"
        "            let v = u16::from_le_bytes([raw[base + 2 * i], raw[base + 2 * i + 1]]);\n"
        "            *slot = if page <= PC_IDX {\n"
        "                acc = acc.wrapping_add(v);\n"
        "                acc\n"
        "            } else {\n"
        "                v\n"
        "            };\n"
        "        }\n"
        "    }\n"
        "    let pc = tables[PC_IDX];\n"
        "    for (dst, base) in tables[PCA_IDX].iter_mut().zip(pc) {\n"
        "        *dst = dst.wrapping_add(base);\n"
        "    }\n"
        "    for table in &mut tables[3..] {\n"
        "        for (i, dst) in table.iter_mut().enumerate() {\n"
        "            let base = if i < 32 {\n"
        "                super::ANSI[i]\n"
        "            } else {\n"
        "                (128 + i) as u16\n"
        "            };\n"
        "            *dst = dst.wrapping_add(base);\n"
        "        }\n"
        "    }\n"
        "    tables\n"
        "});\n"
        "\n"
        "pub(super) fn lookup(page: usize, index: usize) -> u16 {\n"
        "    TABLES[page][index]\n"
        "}\n"
    )


def main() -> None:
    output = Path(__file__).resolve().parents[1] / "src/lexer/windows.rs"
    output.write_text(render(pack_tables()), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
