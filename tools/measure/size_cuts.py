#!/usr/bin/env python3
"""The size map of an arm64 macOS weavon program: what each byte is, and where a cut is possible.

    size_cuts.py PROGRAM --map MAP [--json FILE] [--since OLD.json] [--goal BYTES]
                 [--crates N] [--symbols N] [--rows N] [--root DIR]

PROGRAM and MAP come from `size_ledger.py --attribute DIR`. The report is
Markdown. The first table has a row for each crate and a column for each kind.
The parts that belong to no crate have rows of their own. The sum is equal to
the file size.

Kinds of code:
- own: code that the crate defines.
- library: generic code of a different crate, compiled for the types of this crate.
- drop: the code that frees a value.
- derived: implementations of Debug, Display, Clone, PartialEq, Hash and other traits of `core`.
- outlined: instruction sequences that LLVM already shares between functions.
- foreign: code with no Rust name, for example C code.

Kinds of data:
- text: strings of characters.
- format: templates of `format!` and similar macros.
- dense: large items that deflate cannot make smaller than DENSE of their size.
- packable: other large items. A large item has LARGE_ITEM bytes or more.
- small: other constants.
- jumps: jump tables of `match`.
- pointers: items with addresses, for example method tables, and writable data.

The table "Ceilings" ranks the possible cuts, and the later tables show their
parts. A ceiling is the most that a cut can save, before the code that it needs.
For a generic function, it is the code that a larger copy has too, in runs of
WINDOW instructions or more. Each large item gets its source file or line from
the checkout in --root. --json writes the full report, and --since compares it
with an earlier one.
"""

from __future__ import annotations

import argparse
import functools
import hashlib
import itertools
import json
import re
import shutil
import struct
import subprocess
import sys
import zlib
from collections import Counter, defaultdict
from collections.abc import Callable, Iterable
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(Path(__file__).resolve().parent))
import size_breakdown  # noqa: E402
from size_breakdown import AttributedMap, BreakdownError, Executable, Piece  # noqa: E402

KIND = "weavon-size-cuts"
SCHEMA_VERSION = 1
CODE_KINDS = ("own", "library", "drop", "derived", "outlined", "foreign")
DATA_KINDS = ("text", "format", "dense", "packable", "small", "jumps", "pointers")
KINDS = CODE_KINDS + DATA_KINDS
CONTENT = ("text", "rodata", "data")
LARGE_ITEM = 512
DENSE = 0.93
WINDOW = 8
UNNAMED = "unattributed"

DEMANGLERS = (("xcrun", "llvm-cxxfilt", "-_"), ("llvm-cxxfilt", "-_"))
PATH_CRATE = re.compile(r"(?<![\w:])([a-z_][a-z0-9_]*)::")
LTO_SUFFIX = re.compile(r" \(\.[\w.]+\)$")
DERIVED = re.compile(r"^<.* as core::(fmt|clone|cmp|hash|default|convert)::")
DROP = re.compile(r"^(core::ptr::drop_|<.* as core::ops::drop::Drop>::)")
PANIC = re.compile(
    r"^(core::panicking::|core::(option|result|slice|str|cell)::(\w+::)*\w*(fail|failed|panic\w*|fail_rt)$"
    r"|alloc::raw_vec::(capacity_overflow|handle_error)|alloc::alloc::handle_alloc_error|std::panicking::)"
)
IMPL_PATH = re.compile(r"_+RNv[MX](?:s[0-9A-Za-z]*_)?((?:N[a-zA-Z])*)C(?:s[0-9A-Za-z]*_)?")
V0_NAME = re.compile(r"(\d+)_?")
INITIALISER = re.compile(r"(?<![\w:])([a-z_]\w*)((?:::\w+)+)::\{closure")
FUNCTION = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+|async\s+|unsafe\s+|extern\s+\"[^\"]*\"\s+)*fn\s+(\w+)", re.M)


def demangle(symbols: list[str]) -> list[str]:
    for command in DEMANGLERS:
        if shutil.which(command[0]):
            done = subprocess.run(command, input="\n".join(symbols), capture_output=True, text=True, check=False)
            names = done.stdout.split("\n")[: len(symbols)]
            if done.returncode == 0 and len(names) == len(symbols):
                return names
    raise BreakdownError("no demangler. Install the Xcode command line tools or llvm-cxxfilt")


def without_types(name: str) -> str:
    name, out, depth = LTO_SUFFIX.sub("", name), [], 0
    for index, char in enumerate(name):
        if char == "<" and index:
            depth += 1
        elif char == ">" and depth and name[index - 1] != "-":
            depth -= 1
        elif not depth:
            out.append(char)
    return "".join(out).replace("::::", "::").rstrip(":")


def owner(name: str) -> str:
    """The standard library runs the closure that fills a static table. Then the owner is the last
    function of another crate in the name."""
    first = PATH_CRATE.search(name)
    if first and first.group(1) in size_breakdown.STANDARD_CRATES:
        found = [m for m in INITIALISER.finditer(name) if m.group(1) not in size_breakdown.STANDARD_CRATES]
        if found:
            return found[-1].group(1) + found[-1].group(2)
    return name


def code_kind(name: str, crate: str) -> str:
    if "OUTLINED_FUNCTION" in name:
        return "outlined"
    defined_in = PATH_CRATE.search(name)
    if not defined_in:
        return "foreign"
    if DROP.match(name):
        return "drop"
    if DERIVED.match(name):
        return "derived"
    return "own" if defined_in.group(1) == crate else "library"


def is_text(item: bytes) -> bool:
    try:
        text = item.decode()
    except UnicodeDecodeError:
        return False
    return all(char.isprintable() or char in "\n\t\r\x1b" for char in text)


def is_sentence(text: bytes) -> bool:
    return len(text) >= 16 and text.count(b" ") >= 2


def is_format_template(item: bytes) -> bool:
    """The compiler stores the text of `format!` as parts with a length byte. A byte of 0xC0
    or more is an argument, its low bits say which options follow, and 0 ends the template."""
    at, arguments = 0, 0
    while at < len(item):
        head, at = item[at], at + 1
        if head == 0:
            return arguments > 0 and len(item) - at < 8
        if head >= 0xC0:
            arguments += 1
            at += 4 * (head & 1) + 2 * (head >> 1 & 1) + 2 * (head >> 2 & 1) + 2 * (head >> 3 & 1)
            continue
        if head > 0x80:
            return False
        size = head
        if head == 0x80:
            size, at = int.from_bytes(item[at : at + 2], "little"), at + 2
        if not is_text(item[at : at + size]):
            return False
        at += size
    return False


def packed_bytes(item: bytes) -> int:
    packer = zlib.compressobj(9, zlib.DEFLATED, -15)
    return len(packer.compress(item) + packer.flush())


def data_kind(piece: Piece, item: bytes) -> str:
    if not piece.section.startswith("__TEXT,"):
        return "pointers"
    if size_breakdown.SECTION_START.match(piece.symbol):
        return "jumps"
    if piece.section == "__TEXT,__cstring" or is_text(item):
        return "text"
    if is_format_template(item):
        return "format"
    if piece.size < LARGE_ITEM:
        return "small"
    return "dense" if packed_bytes(item) > DENSE * piece.size else "packable"


@dataclass(frozen=True)
class Item:
    piece: Piece
    crate: str
    kind: str
    name: str
    user: str


def check_overlap(pieces: Iterable[Piece]) -> None:
    """Without this check, a piece that is too large takes bytes from the unattributed row, and the sum stays correct."""
    ordered = sorted((piece for piece in pieces if piece.size), key=lambda piece: (piece.section, piece.address))
    for piece, after in itertools.pairwise(ordered):
        if piece.section == after.section and piece.address + piece.size > after.address:
            raise BreakdownError(f"two symbols of the map have the same byte: {piece.symbol} and {after.symbol}")


def items_of(attributed: AttributedMap, names: list[str], sections: set[str], read: Callable[[Piece], bytes]) -> list[Item]:
    items = []
    for piece, crate, source, name in zip(attributed.linker_map.pieces, attributed.crates, attributed.via, names):
        if piece.section not in sections:
            continue
        if piece.section == size_breakdown.CODE_SECTION["mach-o"]:
            kind = code_kind(name, crate)
        elif piece.section == "__TEXT,__stubs":
            kind = "foreign"
        else:
            kind = data_kind(piece, read(piece))
        items.append(Item(piece, crate, kind, name, "" if source is None else owner(names[source])))
    return items


def piece_reader(executable: Executable, sections: Iterable[tuple[str, int, int]], data: bytes) -> Callable[[Piece], bytes]:
    offsets = {s.name: s.offset for s in executable.sections}
    starts = {name: offsets[name] - address for name, address, _ in sections if name in offsets}

    def read(piece: Piece) -> bytes:
        at = starts[piece.section] + piece.address
        return data[at : at + piece.size]

    return read


def impl_modules(symbol: str) -> tuple[str, ...]:
    """A v0 symbol has the modules around the `impl` block of a method, but no demangler shows them."""
    found = IMPL_PATH.match(symbol)
    if not found:
        return ()
    names, at = [], found.end()
    for _ in range(1 + len(found.group(1)) // 2):
        size = V0_NAME.match(symbol, at)
        if not size:
            return ()
        at = size.end() + int(size.group(1))
        names.append(symbol[size.end() : at])
    return tuple(names[1:])


class Sources:
    def __init__(self, root: Path) -> None:
        self.root = root

    @functools.cache
    def functions(self, crate: str) -> dict[str, list[tuple[tuple[str, ...], str, int]]]:
        found = defaultdict(list)
        folder = self.root / "crates" / crate.replace("_", "-") / "src"
        for path in sorted(folder.rglob("*.rs")):
            module = path.relative_to(folder).with_suffix("").parts
            module = module[:-1] if module[-1] in ("mod", "lib", "main") else module
            text = path.read_text(encoding="utf-8")
            for match in FUNCTION.finditer(text):
                line = text.count("\n", 0, match.start(1)) + 1
                found[match.group(1)].append((module, str(path.relative_to(self.root)), line))
        return found

    def find(self, name: str, symbol: str = "") -> str:
        plain = re.sub(r" as [^>]*>", ">", without_types(name))
        parts = [part for part in re.sub(r"[<>&]|\{closure#\d+\}|\bmut ", "", plain).split("::") if part]
        if len(parts) < 2:
            return ""
        modules = impl_modules(symbol) or tuple(parts[1:-1])
        found = [place for place in self.functions(parts[0]).get(parts[-1], ()) if place[0] == modules[: len(place[0])]]
        if not found:
            return ""
        deepest = max(len(module) for module, _, _ in found)
        found = [place for place in found if len(place[0]) == deepest]
        return f"{found[0][1]}:{found[0][2]}" if len(found) == 1 else found[0][1]


def crate_rows(items: list[Item]) -> dict[str, dict[str, int]]:
    rows: dict[str, Counter[str]] = defaultdict(Counter)
    for item in items:
        rows[item.crate][item.kind] += item.piece.size
    return {crate: dict(row) for crate, row in sorted(rows.items(), key=lambda row: (-sum(row[1].values()), row[0]))}


def file_rows(executable: Executable, file_bytes: int, items: list[Item]) -> dict[str, int]:
    categories = size_breakdown.category_bytes(executable, file_bytes)
    rows = {name: categories[name] for name in ("unwind", "linkedit", "debug", "overhead")}
    content = sum(categories[name] for name in CONTENT)
    rows[UNNAMED] = content - sum(item.piece.size for item in items)
    if rows[UNNAMED] < 0:
        raise BreakdownError(f"the map has {-rows[UNNAMED]:,} B more than the sections of the executable")
    return rows


def operation(word: int) -> int:
    """An arm64 instruction without its registers and addresses. They are different in copies of the same code."""
    if (word >> 26) & 0x1F == 0b00101:
        return word >> 26
    if (word >> 24) & 0x1F == 0b10000:
        return word & 0x9F000000
    if (word >> 24) & 0x7E in (0x34, 0x36) or word >> 24 == 0x54:
        return word >> 24
    return word >> 21


def repeated_bytes(copies: list[bytes]) -> int:
    """The code that a larger copy has too, in runs of WINDOW instructions or more. Two functions that
    are not copies share shorter runs by chance. The body of a closure is different in each copy."""
    seen: set[tuple[int, ...]] = set()
    repeated = 0
    for copy in sorted(copies, key=lambda copy: (-len(copy), copy)):
        code = [operation(word) for (word,) in struct.iter_unpack("<I", copy[: len(copy) & ~3])]
        runs = [tuple(code[at : at + WINDOW]) for at in range(len(code) - WINDOW + 1)]
        known = {at + step for at, run in enumerate(runs) if run in seen for step in range(WINDOW)}
        seen.update(runs)
        repeated += 4 * len(known)
    return repeated


def families(items: list[Item], read: Callable[[Piece], bytes]) -> list[dict]:
    groups: dict[str, list[Item]] = defaultdict(list)
    for item in items:
        if item.kind in ("own", "library", "drop", "derived") and (family := without_types(item.name)) != LTO_SUFFIX.sub("", item.name):
            groups[family].append(item)
    rows = []
    for family, copies in groups.items():
        if len(copies) > 1:
            crates = Counter()
            for copy in copies:
                crates[copy.crate] += copy.piece.size
            rows.append({"family": family, "copies": len(copies), "bytes": sum(crates.values()),
                         "ceiling": repeated_bytes([read(copy.piece) for copy in copies]),
                         "crates": [name for name, _ in crates.most_common(3)]})
    return sorted(rows, key=lambda row: (-row["ceiling"], row["family"]))


def table_rows(items: list[Item], read: Callable[[Piece], bytes]) -> list[dict]:
    rows = [
        {"name": item.name, "crate": item.crate, "kind": item.kind, "bytes": item.piece.size,
         "packed": packed_bytes(read(item.piece)), "user": item.user}
        for item in items if item.kind in ("text", "dense", "packable") and item.piece.size >= LARGE_ITEM
    ]
    for row in rows:
        row["ceiling"] = max(0, row["bytes"] - row["packed"])
    return sorted(rows, key=lambda row: (-row["ceiling"], -row["bytes"], row["name"]))


def text_rows(items: list[Item], read: Callable[[Piece], bytes]) -> list[dict]:
    """One packed block can hold all sentences of a crate. A name must stay plain, because the code compares it."""
    strings = [(item.crate, read(item.piece)) for item in items if item.kind in ("text", "format") and item.piece.size < LARGE_ITEM]
    sentences: dict[str, list[bytes]] = defaultdict(list)
    names: Counter[str] = Counter()
    for crate, text in strings:
        if is_sentence(text):
            sentences[crate].append(text)
        else:
            names[crate] += len(text)
    rows = []
    for crate in set(sentences) | set(names):
        texts = sentences.get(crate, [])
        size, packed = sum(map(len, texts)), packed_bytes(b"\0".join(texts)) if texts else 0
        rows.append({"crate": crate, "names": names[crate], "sentences": len(texts), "bytes": size, "packed": packed,
                     "ceiling": max(0, size - packed)})
    return sorted(rows, key=lambda row: (-row["ceiling"], row["crate"]))


def panic_calls(executable: Executable, attributed: AttributedMap, names: list[str], data: bytes) -> dict[str, int]:
    pieces = attributed.linker_map.pieces
    targets = {piece.address for piece, name in zip(pieces, names) if PANIC.match(without_types(name))}
    calls: Counter[str] = Counter()
    for index, address in size_breakdown.code_references(attributed.linker_map, executable, data):
        if address in targets:
            calls[attributed.crates[index]] += 1
    return dict(calls)


def symbol_rows(items: list[Item], sources: Sources) -> list[dict]:
    largest = sorted(items, key=lambda item: (-item.piece.size, item.piece.address))
    return [
        {"name": item.name, "crate": item.crate, "kind": item.kind, "bytes": item.piece.size, "user": item.user,
         "source": sources.find(item.user) if item.kind in DATA_KINDS and item.user else sources.find(item.name, item.piece.symbol)}
        for item in largest if item.piece.size >= LARGE_ITEM
    ]


def source_rows(symbols: list[dict]) -> list[dict]:
    files: dict[str, list[int]] = defaultdict(list)
    for row in symbols:
        if row["kind"] == "own" and row["source"]:
            files[row["source"].partition(":")[0]].append(row["bytes"])
    rows = [{"file": name, "functions": len(sizes), "bytes": sum(sizes)} for name, sizes in files.items()]
    return sorted(rows, key=lambda row: (-row["bytes"], row["file"]))


def build_report(label: str, data: bytes, map_text: str, sources: Sources, demangler: Callable[[list[str]], list[str]]) -> dict:
    executable = size_breakdown.parse_executable(data)
    if (executable.format, executable.arch) != ("mach-o", "arm64"):
        raise BreakdownError(f"the program is {executable.format} {executable.arch}. The tool reads only mach-o arm64")
    attributed = size_breakdown.attribute_map(executable, data, map_text)
    check_overlap(attributed.linker_map.pieces)
    names = demangler([piece.symbol for piece in attributed.linker_map.pieces])
    read = piece_reader(executable, attributed.linker_map.sections, data)
    items = items_of(attributed, names, {s.name for s in executable.sections if s.category in CONTENT}, read)
    symbols = symbol_rows(items, sources)
    report = {
        "kind": KIND,
        "schema_version": SCHEMA_VERSION,
        "program": label,
        "sha256": hashlib.sha256(data).hexdigest(),
        "file_bytes": len(data),
        "crates": crate_rows(items),
        "rest": file_rows(executable, len(data), items),
        "panic_calls": panic_calls(executable, attributed, names, data),
        "symbols": symbols,
        "sources": source_rows(symbols),
        "families": families(items, read),
        "tables": table_rows(items, read),
        "texts": text_rows(items, read),
    }
    total = sum(sum(row.values()) for row in report["crates"].values()) + sum(report["rest"].values())
    if total != len(data):
        raise BreakdownError(f"the rows have {total:,} B and the file has {len(data):,} B")
    return report


def table(header: list[str], rows: Iterable[Iterable[object]]) -> list[str]:
    lines = [f"| {' | '.join(header)} |", f"|{'|'.join(' --- ' if i == 0 else ' ---: ' for i in range(len(header)))}|"]
    return [*lines, *(f"| {' | '.join(f'{c:,}' if isinstance(c, int) else str(c) for c in row)} |" for row in rows)]


def short(name: str, width: int = 110) -> str:
    name = LTO_SUFFIX.sub("", name).replace("|", "\\|")
    return f"`{name if len(name) <= width else name[: width - 3] + '...'}`"


def rank_cuts(report: dict) -> list[tuple[str, int, str]]:
    cuts = [
        ("Sentences and format templates in one packed block for each crate", sum(r["ceiling"] for r in report["texts"]), "the code that unpacks a sentence"),
        ("Repeated code in the copies of generic functions", sum(r["ceiling"] for r in report["families"]), "the dynamic calls that replace the copies, and code that is similar but not equal"),
        ("Large items in packed form", sum(r["ceiling"] for r in report["tables"]), "the unpack step at the first use"),
        ("Unwind tables", report["rest"]["unwind"], "the frames of the Lua binding"),
    ]
    return sorted(cuts, key=lambda cut: -cut[1])


def render(report: dict, args: argparse.Namespace) -> str:
    size = report["file_bytes"]
    lines = [f"`{report['program']}`, {size:,} bytes, SHA-256 `{report['sha256']}`."]
    if args.goal:
        lines.append(f"The goal is {args.goal:,} bytes, so {max(0, size - args.goal):,} bytes must go.")
    crates = list(report["crates"].items())
    totals = Counter()
    for _, row in crates:
        totals.update(row)
    shown = [(f"`{crate}`", row) for crate, row in crates[: args.crates]]
    if hidden := crates[args.crates :]:
        other: Counter[str] = Counter()
        for _, row in hidden:
            other.update(row)
        shown.append((f"{len(hidden)} other crates", other))
    lines += ["", f"## Bytes of each crate, first {args.crates}", "", *table(
        ["Crate", "Total", *KINDS],
        [*([name, sum(row.values()), *(row.get(kind, 0) for kind in KINDS)] for name, row in shown),
         *([name, amount, *([""] * len(KINDS))] for name, amount in report["rest"].items() if amount),
         ["Sum, equal to the file", size, *(totals[kind] for kind in KINDS)]],
    )]
    lines += ["", "## Ceilings", "", *table(
        ["Cut", "Ceiling", "Not included"], rank_cuts(report),
    )]
    lines += ["", f"## Largest items, first {args.symbols}", "", *table(
        ["Item", "Bytes", "Crate", "Kind", "Source"],
        ([short(r["name"] if r["kind"] in CODE_KINDS or not r["user"] else f"constant of {r['user']}"), r["bytes"], f"`{r['crate']}`", r["kind"], r["source"]]
         for r in report["symbols"][: args.symbols]),
    )]
    lines += ["", f"## Source files with the most code, first {args.rows}", "", *table(
        ["File", "Large functions", "Bytes"], ([r["file"], r["functions"], r["bytes"]] for r in report["sources"][: args.rows]),
    )]
    lines += ["", f"## Generic functions, first {args.rows}", "", *table(
        ["Function", "Copies", "Bytes", "Ceiling", "Crates"],
        ([short(r["family"]), r["copies"], r["bytes"], r["ceiling"], ", ".join(r["crates"])] for r in report["families"][: args.rows]),
    )]
    lines += ["", f"## Large items that are not code, first {args.rows}", "", *table(
        ["Item", "Bytes", "Packed", "Ceiling", "Kind", "Crate"],
        ([short(r["user"] or r["name"]), r["bytes"], r["packed"], r["ceiling"], r["kind"], f"`{r['crate']}`"] for r in report["tables"][: args.rows]),
    )]
    lines += ["", f"## Strings that are not large items, first {args.rows}", "", *table(
        ["Crate", "Names", "Sentences", "Bytes of sentences", "Packed", "Ceiling"],
        ([f"`{r['crate']}`", r["names"], r["sentences"], r["bytes"], r["packed"], r["ceiling"]] for r in report["texts"][: args.rows]),
    )]
    calls = sorted(report["panic_calls"].items(), key=lambda row: (-row[1], row[0]))
    lines += ["", f"## Calls of panic functions, first {args.rows} of {len(calls)} crates, {sum(report['panic_calls'].values()):,} calls", "",
              *table(["Crate", "Calls"], ([f"`{crate}`", count] for crate, count in calls[: args.rows]))]
    return "\n".join(lines)


def render_change(old: dict, new: dict, rows: int) -> str:
    changes = []
    for crate in old["crates"].keys() | new["crates"].keys():
        before, after = old["crates"].get(crate, {}), new["crates"].get(crate, {})
        if change := sum(after.values()) - sum(before.values()):
            kinds = sorted(((kind, after.get(kind, 0) - before.get(kind, 0)) for kind in KINDS), key=lambda k: -abs(k[1]))
            changes.append((change, crate, ", ".join(f"{kind} {value:+,}" for kind, value in kinds[:3] if value)))
    changes.sort(key=lambda row: (-abs(row[0]), row[1]))
    size = new["file_bytes"] - old["file_bytes"]
    cells = ([f"`{crate}`", f"{change:+,}", parts] for change, crate, parts in changes[:rows])
    return "\n".join(["", f"## Change of {size:+,} bytes since `{old['program']}`", "", *table(["Crate", "Change", "Largest parts"], cells)])


def load_report(path: Path) -> dict:
    report = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(report, dict) or report.get("kind") != KIND or report.get("schema_version") != SCHEMA_VERSION:
        raise BreakdownError(f"{path} is not a {KIND} report of schema {SCHEMA_VERSION}")
    return report


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("program", type=Path)
    parser.add_argument("--map", type=Path, required=True, help="linker map of the same build")
    parser.add_argument("--json", type=Path, help="write the full report to this file")
    parser.add_argument("--since", type=Path, help="full report of an earlier build")
    parser.add_argument("--goal", type=int, default=0, help="size to reach, in bytes")
    parser.add_argument("--crates", type=int, default=25)
    parser.add_argument("--symbols", type=int, default=50)
    parser.add_argument("--rows", type=int, default=25, help="rows of each other table")
    parser.add_argument("--root", type=Path, default=ROOT, help="checkout of the measured commit, for the source lines")
    args = parser.parse_args(argv)
    try:
        old = load_report(args.since) if args.since else None
        label, data = size_breakdown.read_executable(args.program)
        report = build_report(label, data, args.map.read_text(encoding="utf-8", errors="replace"), Sources(args.root), demangle)
    except (OSError, BreakdownError, json.JSONDecodeError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 2
    if args.json:
        args.json.write_text(json.dumps(report, indent=1) + "\n", encoding="utf-8")
    print(render(report, args))
    if old:
        print(render_change(old, report, args.rows))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
