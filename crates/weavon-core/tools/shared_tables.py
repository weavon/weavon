#!/usr/bin/env python3
"""Writes the shared tables of weavon_core.

Outputs:
  - crates/weavon-core/src/shared/tables.rs: the tables that the crate compiles;
  - crates/weavon-core/data/{emoji,entities}.txt: names grouped by Unicode value;
  - crates/weavon-core/src/shared/classes_reference.rs: the identifier classes,
    which only the tests use.

Usage: shared_tables.py RESEARCH_DIR UNICODE_DATA_TXT

RESEARCH_DIR holds the BSD sources `commonmark-hs` (commonmark 0.3.1) and
`emojis` (0.1.5). UNICODE_DATA_TXT is `UnicodeData.txt` of Unicode 15.1.0,
the version of the GHC tables in Pandoc 3.14:
https://www.unicode.org/Public/15.1.0/ucd/UnicodeData.txt
(SHA-256 2fc713e6a31a87c4850a37fe2caffa4218180fadb5de86b43a143ddb4581fb86).
"""
import os
import re
import sys
import unicodedata

HERE = os.path.dirname(os.path.abspath(__file__))
OUTPUT = os.path.join(HERE, "..", "src", "shared", "tables.rs")
EMOJI_OUTPUT = os.path.join(HERE, "..", "data", "emoji.txt")
ENTITY_OUTPUT = os.path.join(HERE, "..", "data", "entities.txt")
CLASSES_OUTPUT = os.path.join(HERE, "..", "src", "shared", "classes_reference.rs")


def haskell_string(body):
    out, i = [], 0
    while i < len(body):
        c = body[i]
        if c != "\\":
            out.append(c)
            i += 1
            continue
        nxt = body[i + 1]
        if nxt == "&":
            i += 2
        elif nxt == "x":
            m = re.match(r"[0-9A-Fa-f]+", body[i + 2:])
            out.append(chr(int(m.group(0), 16)))
            i += 2 + len(m.group(0))
        elif nxt.isdigit():
            m = re.match(r"[0-9]+", body[i + 1:])
            out.append(chr(int(m.group(0))))
            i += 1 + len(m.group(0))
        else:
            out.append({"n": "\n", "t": "\t", '"': '"', "\\": "\\"}[nxt])
            i += 2
    return "".join(out)


PAIR = re.compile(r'\(\s*"((?:[^"\\]|\\.)*)"\s*,\s*"((?:[^"\\]|\\.)*)"\s*\)')


def entities(research):
    path = os.path.join(research, "commonmark-hs", "commonmark", "src", "Commonmark", "Entity.hs")
    text = open(path, encoding="utf-8").read()
    text = text[text.index("htmlEntities =") :]
    pairs = [(haskell_string(a), haskell_string(b)) for a, b in PAIR.findall(text)]
    return sorted(dict(pairs).items(), key=lambda p: p[0].encode())


def emojis(research):
    path = os.path.join(research, "emojis", "src", "Text", "emojis.inc")
    text = open(path, encoding="utf-8").read()
    text = text[text.index("emojis =") : text.index("baseEmojis =")]
    pairs = [(haskell_string(a), haskell_string(b)) for a, b in PAIR.findall(text)]
    by_alias = dict(pairs)
    by_emoji = {}
    for alias, emoji in pairs:
        by_emoji.setdefault(emoji, alias)
    return (
        sorted(by_alias.items(), key=lambda p: p[0].encode()),
        sorted(by_emoji.items(), key=lambda p: p[0].encode()),
    )


def categories(path):
    table = {}
    first = None
    for line in open(path, encoding="utf-8"):
        fields = line.split(";")
        code, name, category = int(fields[0], 16), fields[1], fields[2]
        if name.endswith(", First>"):
            first = code
            continue
        span = range(first, code + 1) if name.endswith(", Last>") else range(code, code + 1)
        first = None
        for c in span:
            table[c] = category
    return table


def ranges(codes):
    out = []
    for code in sorted(codes):
        if out and out[-1][1] + 1 == code:
            out[-1][1] = code
        else:
            out.append([code, code])
    return out


def write_names(path, rows, primary=None):
    """Store each value once, with its primary alias or its bare HTML names."""
    grouped = {}
    bare = {}
    for name, value in rows:
        if primary is None:
            if not name.endswith(";"):
                bare[name] = value
                continue
            name = name[:-1]
            if name in bare:
                if bare.pop(name) != value:
                    raise ValueError(name)
                name = "+" + name
        grouped.setdefault(value, []).append(name)
    if bare:
        raise ValueError("HTML names without semicolon twins")
    with open(path, "w", encoding="utf-8", newline="\n") as out:
        for value, names in sorted(grouped.items()):
            if primary is not None:
                first = primary[value]
                names.remove(first)
                names.insert(0, first)
            codes = " ".join(f"{ord(c):X}" for c in value)
            out.write(f"{codes}\t{','.join(names)}\n")


def write_classes(out, cats):
    rows = []
    for code in sorted(cats):
        category = cats[code]
        name = CLASSES.get(category) or CLASSES.get(category[0])
        if name is None:
            continue
        if rows and rows[-1][1] + 1 == code and rows[-1][2] == name:
            rows[-1][1] = code
        else:
            rows.append([code, code, name])
    out.write("/// Ranges of code points and their class, from the general categories.\n")
    out.write("pub(super) static CLASSES: [(u32, u32, Class); %d] = [\n" % len(rows))
    for low, high, name in rows:
        out.write("    (0x%04X, 0x%04X, Class::%s),\n" % (low, high, name))
    out.write("];\n\n")


def write_ascii(out, pairs, common):
    if not set(common).issubset(pairs):
        raise ValueError("CommonMark entries must be a subset of the ASCII mappings")
    out.write("//! Tables for `weavon_core::shared`.\n\n")
    out.write("/// The ASCII form of a character: the first character of its canonical decomposition.\n")
    out.write("/// Bit 7 (`0x80`) of byte 2 marks entries also present in CommonMark's `asciiMap`.\n")
    out.write(f"pub(super) static PANDOC_ASCII: [[u8; 3]; {len(pairs)}] = [\n")
    for a, b in pairs:
        lo, hi = ord(a).to_bytes(2, "little")
        byte = b.replace("\\", "\\\\").replace("'", "\\'")
        flag = " | 0x80" if (a, b) in common else ""
        out.write(f"    [0x{lo:02X}, 0x{hi:02X}, b'{byte}'{flag}],\n")
    out.write("];\n")


def pandoc_ascii(cats):
    # The oracle maps U+0131 to `i`. It has no canonical decomposition.
    pairs = {"ı": "i"}
    for code in cats:
        if code < 0x80:
            continue
        first = unicodedata.normalize("NFD", chr(code))[0]
        if ord(first) < 0x80:
            pairs[chr(code)] = first
    return sorted(pairs.items())


def commonmark_ascii(research):
    path = os.path.join(
        research, "commonmark-hs", "commonmark-extensions", "src", "Commonmark", "Extensions", "AutoIdentifiers.hs"
    )
    text = open(path, encoding="utf-8").read()
    text = text[text.index("asciiMap =") :]
    pairs = re.findall(r"\('((?:[^'\\]|\\[0-9])+)','(.)'\)", text)
    return sorted((haskell_string(a), b) for a, b in pairs)


def main():
    research, unicode_data = sys.argv[1], sys.argv[2]
    if unicodedata.unidata_version != "16.0.0":
        raise SystemExit("PANDOC_ASCII needs the decompositions of Unicode 16.0.0, Python has %s" % unicodedata.unidata_version)
    cats = categories(unicode_data)
    by_alias, by_emoji = emojis(research)
    write_names(ENTITY_OUTPUT, entities(research))
    write_names(EMOJI_OUTPUT, by_alias, dict(by_emoji))
    with open(OUTPUT, "w", encoding="utf-8") as out:
        write_ascii(out, pandoc_ascii(cats), commonmark_ascii(research))
    with open(CLASSES_OUTPUT, "w", encoding="utf-8") as out:
        out.write("//! The identifier classes of Unicode 15.1.0, from `UnicodeData.txt`. Only the\n")
        out.write("//! tests use this table: they check that `weavon_ast::ucd` gives the same classes.\n")
        out.write("//! `tools/shared_tables.py` writes this file. Do not edit it.\n\n")
        out.write("use super::identifiers::Class;\n\n")
        write_classes(out, cats)


if __name__ == "__main__":
    main()
