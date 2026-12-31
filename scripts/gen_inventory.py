#!/usr/bin/env python3
"""Generates the inventory of Pandoc features from the oracle binary.

The script runs `pandoc --list-*`, `pandoc --list-extensions=FORMAT` for each
format, and `pandoc --help`. It writes JSON files to `spec/inventory/` and the
Rust extension tables to `crates/weavon-core/src/extensions_data.rs`.

Usage: scripts/gen_inventory.py [--check]
The oracle path comes from the WEAVON_ORACLE_PANDOC environment variable. The
script stops when the binary is not the oracle that `spec/inventory/oracle.json`
declares. It never writes that file, because `weavon-harness record
--register-oracle` owns it.
With --check, the script writes nothing and fails if a file is out of date.
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path
from string import Template

ROOT = Path(__file__).resolve().parent.parent
INVENTORY = ROOT / "spec" / "inventory"
RUST_OUT = ROOT / "crates" / "weavon-core" / "src" / "extensions_data.rs"
sys.path.insert(0, str(ROOT / "tools"))

import oracle  # noqa: E402


def pandoc(*args):
    binary = os.environ["WEAVON_ORACLE_PANDOC"]
    return subprocess.run([binary, *args], capture_output=True, text=True, check=True).stdout


def lines(*args):
    return [line for line in pandoc(*args).splitlines() if line.strip()]


def extension_lines(fmt):
    """Returns the `--list-extensions` lines, or an empty list when Pandoc rejects the format."""
    binary = os.environ["WEAVON_ORACLE_PANDOC"]
    result = subprocess.run([binary, f"--list-extensions={fmt}"], capture_output=True, text=True)
    if result.returncode != 0:
        return []
    return [line for line in result.stdout.splitlines() if line.strip()]


def parse_help(text):
    """Returns one record for each option line of `pandoc --help`."""
    options = []
    for line in text.splitlines():
        if not line.startswith("  "):
            continue
        short, long, argument, optional = [], [], None, False
        for token in re.split(r"[,\s]+", line.strip()):
            match = re.fullmatch(r"--([A-Za-z0-9-]+)(\[?=(.+?)\]?)?", token)
            if match:
                long.append(match.group(1))
                if match.group(3):
                    argument = match.group(3)
                    optional = token.endswith("]")
                continue
            match = re.fullmatch(r"-([A-Za-z0-9])", token)
            if match:
                short.append(match.group(1))
        if long:
            options.append(
                {"long": long, "short": short, "argument": argument, "optional_argument": optional}
            )
    return options


def camel(name):
    return "".join(part.capitalize() for part in name.split("_"))


# The Weavon native-only extensions of ADR 34, in declaration order. Pandoc
# has no extension with the `x_` prefix, so the oracle does not list them and
# `ALL_EXTENSIONS` and `FORMAT_EXTENSIONS` do not contain them.
NATIVE_EXTENSIONS = [
    ("x_include", "file transclusion"),
    ("x_callouts", "Obsidian callouts"),
    ("x_alerts", "alert blocks in native mode"),
    ("x_embeds", "Obsidian embeds"),
    ("x_block_refs", "block references"),
    ("x_tags", "inline tags"),
    ("x_crossref", "numbered cross-references"),
    ("x_diagrams", "diagram code blocks to SVG"),
    ("x_charts", "data chart code blocks to SVG"),
    ("x_criticmarkup", "CriticMarkup changes"),
    ("x_mdx_safe", "MDX-safe escapes"),
    ("x_hidden", "include hidden PPTX slides"),
    ("x_notes", "include PPTX speaker notes"),
]


RUST_EXTENSION_MASK = """\
const fn extension_mask(list: &[Extension]) -> u128 {
    let mut mask = 0u128;
    let mut index = 0;
    while index < list.len() {
        mask |= 1u128 << (list[index] as u8);
        index += 1;
    }
    mask
}
"""

RUST_FORMAT_MASKS = Template("""\
const fn count_unique_masks() -> usize {
    let mut seen = [0u128; $masks];
    let mut len = 0usize;
    let mut index = 0;
    while index < FORMAT_EXTENSIONS.len() {
        let entry = &FORMAT_EXTENSIONS[index];
        let pair = [extension_mask(entry.default), extension_mask(entry.supported)];
        let mut p = 0;
        while p < 2 {
            let m = pair[p];
            let mut found = false;
            let mut j = 0;
            while j < len {
                if seen[j] == m {
                    found = true;
                    break;
                }
                j += 1;
            }
            if !found {
                seen[len] = m;
                len += 1;
            }
            p += 1;
        }
        index += 1;
    }
    len
}

const UNIQUE_MASK_COUNT: usize = count_unique_masks();

type FormatMaskEntry = ((u16, u16), u8, u8);
type PackedMasks = ([u128; UNIQUE_MASK_COUNT], [FormatMaskEntry; $formats]);

const fn build_packed_masks() -> PackedMasks {
    let mut masks = [0u128; UNIQUE_MASK_COUNT];
    let mut entries = [((0u16, 0u16), 0u8, 0u8); $formats];
    let mut len = 0usize;
    let mut index = 0;
    while index < FORMAT_EXTENSIONS.len() {
        let entry = &FORMAT_EXTENSIONS[index];
        let pair = [extension_mask(entry.default), extension_mask(entry.supported)];
        let mut idxs = [0u8; 2];
        let mut p = 0;
        while p < 2 {
            let m = pair[p];
            let mut pos = len;
            let mut j = 0;
            while j < len {
                if masks[j] == m {
                    pos = j;
                    break;
                }
                j += 1;
            }
            if pos == len {
                masks[len] = m;
                len += 1;
            }
            idxs[p] = pos as u8;
            p += 1;
        }
        entries[index] = (FORMAT_NAME_SPANS[index], idxs[0], idxs[1]);
        index += 1;
    }
    (masks, entries)
}

const PACKED_MASKS: PackedMasks = build_packed_masks();

/// Deduplicated extension bitmasks referenced by [`FORMAT_EXTENSION_INDEX`].
pub(crate) static UNIQUE_EXTENSION_MASKS: [u128; UNIQUE_MASK_COUNT] = PACKED_MASKS.0;

/// Packed format extension table, sorted by format name (zero pointers, no padding).
pub(crate) static FORMAT_EXTENSION_INDEX: [FormatMaskEntry; $formats] = PACKED_MASKS.1;
""")


def pack_names(names):
    text = ""
    for name in sorted(names, key=lambda name: (-len(name), name)):
        if name not in text:
            text += name
    spans = [(text.index(name), text.index(name) + len(name)) for name in names]
    return text, spans


def rust_text(text, width=88):
    return [f'    "{text[at:at + width]}",' for at in range(0, len(text), width)]


def rust_name_tables(extensions, formats):
    extension_text, extension_spans = pack_names(extensions)
    format_text, format_spans = pack_names(formats)
    rows = [", ".join(map(str, format_spans[at:at + 8])) for at in range(0, len(formats), 8)]
    return [
        "",
        "/// Packed extension name blob (zero pointers in `__DATA_CONST`).",
        "/// The text of `EXTENSION_NAME_SPANS`.",
        "pub(crate) const EXTENSION_NAMES_TEXT: &str = concat!(",
        *rust_text(extension_text),
        ");",
        "",
        "/// Each Pandoc extension with its name span in `EXTENSION_NAMES_TEXT`.",
        f"pub(crate) static EXTENSION_NAME_SPANS: [(Extension, (u16, u16)); {len(extensions)}] = [",
        *(f"    (Extension::{camel(name)}, {span})," for name, span in zip(extensions, extension_spans)),
        "];",
        "",
        "/// The text of `FORMAT_EXTENSION_MASKS`.",
        "pub(crate) const FORMAT_NAMES_TEXT: &str = concat!(",
        *rust_text(format_text),
        ");",
        "",
        RUST_EXTENSION_MASK,
        f"const FORMAT_NAME_SPANS: [(u16, u16); {len(formats)}] = [",
        *(f"    {row}," for row in rows),
        "];",
        "",
        RUST_FORMAT_MASKS.substitute(formats=len(formats), masks=2 * len(formats)),
    ]


def rust_tables(number, extensions, by_format):
    out = [
        f"// Generated by scripts/gen_inventory.py from Pandoc {number}. Do not edit.",
        "",
        "/// A syntax extension that a format can enable or disable.",
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]",
        "#[repr(u8)]",
        "pub enum Extension {",
    ]
    for name in extensions:
        out.append(f"    /// The `{name}` extension.")
        out.append(f"    {camel(name)},")
    out += [
        "    // The Weavon native-only extensions of ADR 34 follow. Pandoc has no",
        "    // extension with the `x_` prefix, so `ALL_EXTENSIONS` and",
        "    // `FORMAT_EXTENSIONS` do not list them. `scripts/gen_inventory.py` writes",
        "    // these variants from its `NATIVE_EXTENSIONS` table.",
    ]
    for name, summary in NATIVE_EXTENSIONS:
        out.append(f"    /// The native `{name}` extension: {summary}.")
        out.append(f"    {camel(name)},")
    out += [
        "}",
        "",
        "/// Each extension with its Pandoc name, in name order.",
        f"pub const ALL_EXTENSIONS: [(Extension, &str); {len(extensions)}] = [",
    ]
    for name in extensions:
        out.append(f'    (Extension::{camel(name)}, "{name}"),')
    out += [
        "];",
        "",
        "/// The extensions of one format.",
        "pub struct FormatExtensions {",
        "    /// The format name.",
        "    pub format: &'static str,",
        "    /// The extensions that are on by default.",
        "    pub default: &'static [Extension],",
        "    /// The extensions that the format accepts.",
        "    pub supported: &'static [Extension],",
        "}",
        "",
        "/// The extension sets of each format, in format name order.",
        f"pub const FORMAT_EXTENSIONS: [FormatExtensions; {len(by_format)}] = [",
    ]
    for fmt in sorted(by_format):
        data = by_format[fmt]
        default = ", ".join(f"Extension::{camel(n)}" for n in data["default"])
        supported = ", ".join(f"Extension::{camel(n)}" for n in data["supported"])
        out += [
            "    FormatExtensions {",
            f'        format: "{fmt}",',
            f"        default: &[{default}],",
            f"        supported: &[{supported}],",
            "    },",
        ]
    out += ["];", *rust_name_tables(extensions, sorted(by_format))]
    return "\n".join(out)


def main():
    check = "--check" in sys.argv[1:]
    version = oracle.checked_oracle(os.environ.get("WEAVON_ORACLE_PANDOC"))
    input_formats = lines("--list-input-formats")
    output_formats = lines("--list-output-formats")

    by_format = {}
    names = set()
    for fmt in sorted(set(input_formats) | set(output_formats)):
        default, supported = [], []
        for line in extension_lines(fmt):
            sign, name = line[0], line[1:]
            supported.append(name)
            if sign == "+":
                default.append(name)
            names.add(name)
        by_format[fmt] = {"default": sorted(default), "supported": sorted(supported)}
    extensions = sorted(names)

    files = {
        INVENTORY / "input-formats.json": input_formats,
        INVENTORY / "output-formats.json": output_formats,
        INVENTORY / "extensions.json": {"extensions": extensions, "formats": by_format},
        INVENTORY / "highlight-languages.json": lines("--list-highlight-languages"),
        INVENTORY / "highlight-styles.json": lines("--list-highlight-styles"),
        INVENTORY / "options.json": parse_help(pandoc("--help")),
    }
    rendered = {path: json.dumps(data, indent=1, ensure_ascii=False) + "\n" for path, data in files.items()}
    rendered[RUST_OUT] = rust_tables(oracle.declared_number(), extensions, by_format)

    stale = []
    for path, text in rendered.items():
        current = path.read_text(encoding="utf-8") if path.exists() else None
        if current == text:
            continue
        stale.append(path)
        if not check:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
    if check and stale:
        sys.exit("gen_inventory: out of date: " + ", ".join(str(p.relative_to(ROOT)) for p in stale))
    print(
        f"gen_inventory: {version}: {len(input_formats)} input formats, "
        f"{len(output_formats)} output formats, {len(extensions)} extensions, "
        f"{len(files[INVENTORY / 'options.json'])} options"
    )


if __name__ == "__main__":
    main()
