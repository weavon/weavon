"""Rust cleanup-rule counters used by `check_repo_hygiene.py`."""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from bisect import bisect_left, bisect_right
from collections import Counter
from functools import cached_property
from pathlib import Path
from typing import NamedTuple

from source_anchor import Source
from tool_missing import EXIT_TOOL_MISSING, ToolMissing, run_rule

RUST_RULES = (
    "file-lines",
    "test-file-lines",
    "fn-lines",
    "flat-match",
    "allow-reason",
    "ignore-reason",
    "helper-copy",
    "test-assert",
    "format-string",
    "tool-reader",
    "layer-link",
    "unused-dep",
    "host-call",
)
FILE_LINES_LIMIT = 1000
TEST_FILE_LINES_LIMIT = 2000
FN_LINES_LIMIT = 200
FLAT_ARM_MAX_LINES = 3
SHAPE_MIN_BODY_LINES = 5
SHAPE_MIN_TOKENS = 60
REPO_CRATE = "(repo)"
HELPER_COPY_ALLOW_FILE = "tools/repo-hygiene-baseline.json"
LAYER_CHECK_SCRIPT = "tools/adr/check_crates.py"
FORMAT_LIST_FILES = (
    "crates/weavon-data/data/cold/cli_info_input_formats.txt",
    "crates/weavon-data/data/cold/cli_info_output_formats.txt",
)
NATIVE_FORMATS_FILE = "crates/weavon/src/formats.rs"
HOST_EXEMPT_CRATES = frozenset(
    {
        "weavon",
        "weavon-c",
        "weavon-cli",
        "weavon-harness",
        "weavon-lua",
        "weavon-server",
        "weavon-wasm",
        "weavon-wasm-filter",
    }
)
# weavon-pdf defines `PdfHost`, and its `impl` for `NativeHost` in staging.rs calls `std::fs::File::create_new`.
HOST_CALL_ALLOW = ("crates/weavon-core/src/context/", "crates/weavon-buildutil/", "crates/weavon-pdf/src/staging.rs")
TOOL_SCRIPT_SUFFIXES = {".py", ".sh", ".js", ".mjs", ".ts", ".rb", ".pl"}
TOOL_DATA_DIRS = {"fixtures", "data", "cases", "golden", "expected", "results", "inputs", "__pycache__", "node_modules"}
READER_SUFFIXES = {".py", ".sh", ".js", ".mjs", ".ts", ".rb", ".pl", ".md", ".yml", ".yaml", ".toml", ".rs", ".json"}
READER_MAX_BYTES = 3_000_000

_LEX_RE = re.compile(
    r"(?P<line>//[^\n]*)"
    r"|(?P<block>/\*)"
    r'|(?P<raw>(?<!\w)b?r(?P<hashes>#*)")'
    r'|(?P<str>(?<!\w)b?")'
    r"|(?P<chr>(?<!\w)b?'(?:\\(?:x[0-9A-Fa-f]{2}|u\{[0-9A-Fa-f_]+\}|.)|[^\\'\n])')"
)
_STR_END_RE = re.compile(r'(?:\\.|[^"\\])*"', re.S)
_NON_NEWLINE_RE = re.compile(r"[^\n]")
_BRACE_RE = re.compile(r"[{}]")
_SIGNATURE_TOKEN_RE = re.compile(r"[(\[{;)\]]")
_CALL_OR_BRACE_RE = re.compile(r"[(){}\[\],]")
_FN_RE = re.compile(r"(?<![\w$])fn\s+([A-Za-z_]\w*)")
_ATTR_START_RE = re.compile(r"#!?\[")
_CFG_RE = re.compile(r"#(?P<inner>!?)\[\s*cfg\s*\((?P<body>[^\]]*)\)\s*\]")
_TEST_WORD_RE = re.compile(r"\btest\b")
_NOT_TEST_RE = re.compile(r"\bnot\s*\(\s*test\b")
_MOD_TESTS_RE = re.compile(r"\bmod\s+tests\s*\{")
_MOD_DECL_RE = re.compile(r"\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;")
_TEST_ATTR_RE = re.compile(r"#\[\s*(?:\w+::)*test\s*\]")
_BETWEEN_ATTRS_RE = re.compile(r"(?:\s|#\[[^\]]*\])*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?")
_ALLOW_RE = re.compile(r"#!?\[\s*allow\s*\((?P<body>[^\]]*?)\)\s*\]")
_IGNORE_RE = re.compile(r"#\[\s*ignore\s*\]")
_REASON_RE = re.compile(r"\breason\s*=")
_ASSERT_RE = re.compile(r"\bassert\w*|\bpanic!|\bunwrap(?:_err)?\s*\(|\bexpect(?:_err)?\s*\(|\?|\bmatches!|\bunreachable!")
_CALLEE_RE = re.compile(r"\b([A-Za-z_]\w*)\s*!?\s*[(\[{]")
_MACRO_RULES_RE = re.compile(r"macro_rules!\s*(\w+)\s*\{")
_SHAPE_TOKEN_RE = re.compile(r"[A-Za-z_]\w*|\d[\w.]*|::|->|=>|\S")
_CHAR_LITERAL_RE = re.compile(r"b?'(?:\\(?:x[0-9A-Fa-f]{2}|u\{[0-9A-Fa-f_]+\}|.)|[^\\'\n])'")
_RUST_KEYWORDS = frozenset(
    "as break const continue else enum false fn for if impl in let loop match mut pub ref return self Self "
    "struct true type use where while Some None Ok Err".split()
)
_HOST_CALL_RE = re.compile(r"\bstd\s*::\s*(?:fs|env|process)\b|\bstd\s*::\s*\{[^}]*\b(?:fs|env|process)\b[^}]*\}")
_BOX_ERROR_RE = re.compile(r"\b(?:struct|type)\s+BoxError\b")
_ESCAPE_NAME_RE = re.compile(r"escape|esc\b|esc_")
_MARKUP_ENTITY_RE = re.compile(r"&amp;|&lt;")
_FORMAT_ARRAY_RE = re.compile(r"const\s+NATIVE_(?:READERS|WRITERS)\b[^=]*=\s*&\[(?P<body>.*?)\];", re.S)
_FORMAT_FOLLOW_RE = re.compile(r'\s*(?:==|!=|(?:\|\s*"[^"\n]*"\s*)*=>)')
_WORD_RE = re.compile(r"[\w.\-/]+")
_HELPER_FAMILIES = (
    ("app-err", re.compile(r"app_err")),
    ("stringify", re.compile(r"stringify")),
    ("percent-encode", re.compile(r"(?:percent|pct)_?enc|url_?encode")),
    ("slug", re.compile(r"slug|auto_id")),
)


class Literal(NamedTuple):
    start: int
    end: int
    value: str


class TestItems(NamedTuple):
    ranges: list[tuple[int, int]]
    whole_file: bool
    child_modules: list[str]


class FnSpan(NamedTuple):
    name: str
    start: int
    open: int
    close: int


Hit = tuple[str, str]
Findings = dict[str, "list[Hit] | None"]


def _block_comment_end(text: str, start: int) -> int:
    depth = 1
    pos = start + 2
    while depth:
        close = text.find("*/", pos)
        if close < 0:
            return len(text)
        nested = text.find("/*", pos)
        if 0 <= nested < close:
            depth += 1
            pos = nested + 2
        else:
            depth -= 1
            pos = close + 2
    return pos


def _blank(segment: str, quotes: tuple[int, int | None] | None = None) -> str:
    chars = list(_NON_NEWLINE_RE.sub(" ", segment))
    if quotes is not None:
        chars[quotes[0]] = '"'
        if quotes[1] is not None:
            chars[quotes[1]] = '"'
    return "".join(chars)


def mask_rust(text: str) -> tuple[str, list[Literal]]:
    pieces: list[str] = []
    literals: list[Literal] = []
    last = 0
    pos = 0
    while True:
        match = _LEX_RE.search(text, pos)
        if match is None:
            break
        start = match.start()
        if match.group("line") is not None:
            end = match.end()
            blanked = _blank(text[start:end])
        elif match.group("block") is not None:
            end = _block_comment_end(text, start)
            blanked = _blank(text[start:end])
        elif match.group("raw") is not None:
            closer = '"' + match.group("hashes")
            found = text.find(closer, match.end())
            end = len(text) if found < 0 else found + len(closer)
            inner_end = len(text) if found < 0 else found
            literals.append(Literal(start, end, text[match.end() : inner_end]))
            blanked = _blank(text[start:end], (match.end() - 1 - start, None if found < 0 else found - start))
        elif match.group("str") is not None:
            closing = _STR_END_RE.match(text, match.end())
            end = len(text) if closing is None else closing.end()
            literals.append(Literal(start, end, text[match.end() : end - 1 if closing else end]))
            blanked = _blank(text[start:end], (match.end() - 1 - start, end - 1 - start if closing else None))
        else:
            end = match.end()
            blanked = _blank(text[start:end])
        pieces.append(text[last:start])
        pieces.append(blanked)
        last = pos = end
    pieces.append(text[last:])
    return "".join(pieces), literals


def match_braces(masked: str) -> dict[int, int]:
    closing: dict[int, int] = {}
    stack: list[int] = []
    for match in _BRACE_RE.finditer(masked):
        if match.group() == "{":
            stack.append(match.start())
        elif stack:
            closing[stack.pop()] = match.start()
    return closing


def _skip_attributes(masked: str, pos: int) -> int:
    while True:
        while pos < len(masked) and masked[pos].isspace():
            pos += 1
        match = _ATTR_START_RE.match(masked, pos)
        if match is None:
            return pos
        depth = 1
        pos = match.end()
        while pos < len(masked) and depth:
            depth += {"[": 1, "]": -1}.get(masked[pos], 0)
            pos += 1


def _item_end(masked: str, braces: dict[int, int], pos: int) -> int:
    depth = 0
    for match in _SIGNATURE_TOKEN_RE.finditer(masked, _skip_attributes(masked, pos)):
        char = match.group()
        if char in "([":
            depth += 1
        elif char in ")]":
            depth -= 1
        elif depth <= 0 and char == ";":
            return match.end()
        elif depth <= 0 and char == "{":
            return braces.get(match.start(), len(masked) - 1) + 1
    return len(masked)


def find_test_items(masked: str, braces: dict[int, int]) -> TestItems:
    ranges: list[tuple[int, int]] = []
    whole_file = False
    child_modules: list[str] = []
    for match in _CFG_RE.finditer(masked):
        body = match.group("body")
        if not _TEST_WORD_RE.search(body) or _NOT_TEST_RE.search(body):
            continue
        if match.group("inner"):
            whole_file = True
            continue
        item_start = _skip_attributes(masked, match.end())
        ranges.append((match.start(), _item_end(masked, braces, match.end())))
        declared = _MOD_DECL_RE.match(masked, item_start)
        if declared:
            child_modules.append(declared.group(1))
    for match in _MOD_TESTS_RE.finditer(masked):
        brace = match.end() - 1
        ranges.append((match.start(), braces.get(brace, len(masked) - 1) + 1))
    return TestItems(merge_ranges(ranges), whole_file, child_modules)


def merge_ranges(ranges: list[tuple[int, int]]) -> list[tuple[int, int]]:
    merged: list[tuple[int, int]] = []
    for start, end in sorted(ranges):
        if merged and start <= merged[-1][1]:
            merged[-1] = (merged[-1][0], max(merged[-1][1], end))
        else:
            merged.append((start, end))
    return merged


def is_test_path(rel: str) -> bool:
    parts = rel.split("/")[2:]
    name = parts[-1]
    return any(part in ("tests", "benches") for part in parts[:-1]) or name == "tests.rs" or name.endswith("_tests.rs")


class RustFile:
    def __init__(self, root: Path, rel: str) -> None:
        self.rel = rel
        self.crate = rel.split("/")[1]
        self.text = (root / rel).read_text(encoding="utf-8", errors="replace")
        self.masked, self.literals = mask_rust(self.text)
        self.newlines = [match.start() for match in re.finditer("\n", self.text)]
        self.total_lines = self.text.count("\n") + (0 if not self.text or self.text.endswith("\n") else 1)
        self.braces = match_braces(self.masked)
        items = find_test_items(self.masked, self.braces)
        self.test_modules = items.child_modules
        self.test_file = items.whole_file or is_test_path(rel)
        self.test_ranges = items.ranges
        self._range_starts = [start for start, _ in items.ranges]

    def line_of(self, offset: int) -> int:
        return bisect_left(self.newlines, offset) + 1

    def in_test(self, offset: int) -> bool:
        if self.test_file:
            return True
        index = bisect_right(self._range_starts, offset) - 1
        return index >= 0 and offset < self.test_ranges[index][1]

    @cached_property
    def test_lines(self) -> int:
        if self.test_file:
            return self.total_lines
        return sum(self.line_of(max(start, end - 1)) - self.line_of(start) + 1 for start, end in self.test_ranges)

    @cached_property
    def functions(self) -> list[FnSpan]:
        spans: list[FnSpan] = []
        for match in _FN_RE.finditer(self.masked):
            depth = 0
            for token in _SIGNATURE_TOKEN_RE.finditer(self.masked, match.end()):
                char = token.group()
                if char in "([":
                    depth += 1
                elif char in ")]":
                    depth -= 1
                elif depth <= 0 and char == ";":
                    break
                elif depth <= 0 and char == "{":
                    close = self.braces.get(token.start())
                    if close is not None:
                        spans.append(FnSpan(match.group(1), match.start(), token.start(), close))
                    break
        return spans

    def fn_lines(self, span: FnSpan) -> int:
        return self.line_of(span.close) - self.line_of(span.start) + 1


def rust_paths(tracked: list[str]) -> list[str]:
    return [
        rel
        for rel in tracked
        if rel.startswith("crates/") and rel.endswith(".rs") and rel.count("/") >= 2 and "/fuzz/" not in rel
        and not Path(rel).name.startswith("._")
    ]


def _module_files(rel: str, child: str, known: set[str]) -> set[str]:
    directory = rel.rsplit("/", 1)[0]
    stem = Path(rel).stem
    base = directory if stem in ("mod", "lib", "main") else f"{directory}/{stem}"
    found = {path for path in (f"{base}/{child}.rs", f"{base}/{child}/mod.rs") if path in known}
    for path in list(found):
        if path.endswith("/mod.rs"):
            found |= {other for other in known if other.startswith(path[: -len("mod.rs")])}
    return found


class RustTree:
    def __init__(self, root: Path, tracked: list[str]) -> None:
        self.root = root
        self.tracked = tracked
        self.files = [RustFile(root, rel) for rel in rust_paths(tracked)]
        known = {file.rel for file in self.files}
        by_rel = {file.rel: file for file in self.files}
        for file in self.files:
            for child in file.test_modules:
                for path in _module_files(file.rel, child, known):
                    by_rel[path].test_file = True

    @cached_property
    def asserting_names(self) -> dict[str, set[str]]:
        bodies: dict[str, dict[str, set[str]]] = {}
        asserting: dict[str, set[str]] = {}
        for file in self.files:
            crate_bodies = bodies.setdefault(file.crate, {})
            crate_asserting = asserting.setdefault(file.crate, set())
            pieces = [(span.name, file.masked[span.open : span.close]) for span in file.functions]
            for macro in _MACRO_RULES_RE.finditer(file.masked):
                close = file.braces.get(macro.end() - 1)
                if close is not None:
                    pieces.append((macro.group(1), file.masked[macro.end() : close]))
            for name, body in pieces:
                crate_bodies.setdefault(name, set()).update(_CALLEE_RE.findall(body))
                if _ASSERT_RE.search(body):
                    crate_asserting.add(name)
        for crate, names in asserting.items():
            changed = True
            while changed:
                changed = False
                for name, called in bodies[crate].items():
                    if name not in names and called & names:
                        names.add(name)
                        changed = True
        return asserting

    @cached_property
    def format_names(self) -> frozenset[str]:
        names: set[str] = set()
        for rel in FORMAT_LIST_FILES:
            path = self.root / rel
            if path.is_file():
                names.update(line.strip() for line in path.read_text(encoding="utf-8").splitlines() if line.strip())
        path = self.root / NATIVE_FORMATS_FILE
        if path.is_file():
            for array in Source(__file__, path).finditer(_FORMAT_ARRAY_RE):
                names.update(re.findall(r'"([^"]+)"', array.group("body")))
        return frozenset(names)


def _single_call(expr: str) -> bool:
    match = re.match(r"[\w:.]+!?\s*\(", expr)
    if match is None:
        return False
    depth = 1
    for index in range(match.end(), len(expr)):
        depth += {"(": 1, ")": -1}.get(expr[index], 0)
        if depth == 0:
            return expr[index + 1 :].strip() in ("", "?")
    return False


def _arm_expressions(masked: str, braces: dict[int, int], start: int, end: int) -> list[str]:
    arms: list[str] = []
    pos = start
    while True:
        arrow = masked.find("=>", pos, end)
        if arrow < 0:
            return arms
        first = arrow + 2
        while first < end and masked[first].isspace():
            first += 1
        if first < end and masked[first] == "{":
            expr_end = braces.get(first, end - 1) + 1
            pos = expr_end
        else:
            depth = 0
            expr_end = end
            for token in _CALL_OR_BRACE_RE.finditer(masked, first, end):
                char = token.group()
                if char in "([{":
                    depth += 1
                elif char in ")]}":
                    depth -= 1
                elif depth == 0:
                    expr_end = token.start()
                    break
            pos = expr_end + 1
        arms.append(masked[first:expr_end].strip())


def _arm_is_flat(expr: str) -> bool:
    if expr.count("\n") + 1 <= FLAT_ARM_MAX_LINES:
        return True
    inner = expr[1:-1].strip() if expr.startswith("{") and expr.endswith("}") else expr
    return _single_call(inner)


def is_flat_match(file: RustFile, span: FnSpan) -> bool:
    masked = file.masked
    first = span.open + 1
    while masked[first].isspace():
        first += 1
    if not re.match(r"match\b", masked[first : span.close]):
        return False
    brace = masked.find("{", first, span.close)
    close = file.braces.get(brace)
    if brace < 0 or close is None or masked[close + 1 : span.close].strip():
        return False
    arms = _arm_expressions(masked, file.braces, brace + 1, close)
    return bool(arms) and all(_arm_is_flat(arm) for arm in arms)


def rule_file_lines(tree: RustTree) -> list[Hit]:
    hits: list[Hit] = []
    for file in tree.files:
        if file.test_file or "/data/" in file.rel or "@generated" in file.text.split("\n", 1)[0]:
            continue
        lines = file.total_lines - file.test_lines
        if lines > FILE_LINES_LIMIT:
            hits.append((file.crate, f"{file.rel}:1: {lines} non-test lines, limit {FILE_LINES_LIMIT}"))
    return hits


def rule_test_file_lines(tree: RustTree) -> list[Hit]:
    return [
        (file.crate, f"{file.rel}:1: {file.test_lines} test lines, limit {TEST_FILE_LINES_LIMIT}")
        for file in tree.files
        if file.test_lines > TEST_FILE_LINES_LIMIT
    ]


def _long_functions(tree: RustTree, *, flat: bool) -> list[Hit]:
    hits: list[Hit] = []
    for file in tree.files:
        for span in file.functions:
            if file.in_test(span.start):
                continue
            lines = file.fn_lines(span)
            if lines > FN_LINES_LIMIT and is_flat_match(file, span) == flat:
                hits.append((file.crate, f"{file.rel}:{file.line_of(span.start)}: fn {span.name} has {lines} lines, limit {FN_LINES_LIMIT}"))
    return hits


def rule_fn_lines(tree: RustTree) -> list[Hit]:
    return _long_functions(tree, flat=False)


def rule_flat_match(tree: RustTree) -> list[Hit]:
    return _long_functions(tree, flat=True)


def rule_allow_reason(tree: RustTree) -> list[Hit]:
    return [
        (file.crate, f"{file.rel}:{file.line_of(match.start())}: allow attribute with no reason")
        for file in tree.files
        for match in _ALLOW_RE.finditer(file.masked)
        if not _REASON_RE.search(match.group("body")) and not file.in_test(match.start())
    ]


def rule_ignore_reason(tree: RustTree) -> list[Hit]:
    return [
        (file.crate, f"{file.rel}:{file.line_of(match.start())}: ignore attribute with no reason")
        for file in tree.files
        for match in _IGNORE_RE.finditer(file.masked)
    ]


def _shape_tokens(file: RustFile, start: int, end: int) -> list[tuple[str, bool]]:
    """Returns each token of `file` from `start` to `end`, and whether the token is a literal."""
    literal_ends = {literal.start: literal.end for literal in file.literals if start <= literal.start < end}
    tokens: list[tuple[str, bool]] = []
    pos = start
    while pos < end:
        if pos in literal_ends:
            tokens.append((file.text[pos : literal_ends[pos]], True))
            pos = literal_ends[pos]
        elif file.masked[pos].isspace():
            char = _CHAR_LITERAL_RE.match(file.text, pos) if file.text[pos] in "'b" else None
            if char is None:
                pos += 1
            else:
                tokens.append((char.group(), True))
                pos = char.end()
        else:
            token = _SHAPE_TOKEN_RE.match(file.masked, pos)
            assert token is not None
            tokens.append((token.group(), token.group()[0].isdigit()))
            pos = token.end()
    return tokens


def _shape_key(file: RustFile, span: FnSpan) -> tuple[str, ...] | None:
    """Returns the body tokens with each local name as `ID`, so two bodies match when only their local names differ."""
    if file.line_of(span.close) - file.line_of(span.open) + 1 < SHAPE_MIN_BODY_LINES:
        return None
    tokens = _shape_tokens(file, span.open, span.close + 1)
    if len(tokens) < SHAPE_MIN_TOKENS:
        return None
    key: list[str] = []
    for index, (token, literal) in enumerate(tokens):
        before = tokens[index - 1][0] if index else ""
        after = tokens[index + 1][0] if index + 1 < len(tokens) else ""
        local = (
            not literal
            and (token[0].islower() or token[0] == "_")
            and token not in _RUST_KEYWORDS
            and before not in (".", "::")
            and after not in ("::", "(", "!")
        )
        key.append("ID" if local else token)
    return tuple(key)


def _helper_copy_allow(root: Path) -> dict[tuple[str, str], str]:
    """Returns the reason of each allowed copy, by path and name, from `allow.helper-copy` of the baseline."""
    path = root / HELPER_COPY_ALLOW_FILE
    if not path.is_file():
        return {}
    entries = json.loads(path.read_text(encoding="utf-8")).get("allow", {}).get("helper-copy", [])
    return {(entry["path"], entry["name"]): entry.get("reason", "").strip() for entry in entries}


def rule_helper_copy(tree: RustTree) -> list[Hit]:
    by_name: dict[tuple[str, str], list[tuple[str, str, str, str]]] = {}
    by_shape: dict[tuple[str, ...], list[tuple[str, str, str, str]]] = {}
    for file in tree.files:
        if file.test_file:
            continue
        for match in _BOX_ERROR_RE.finditer(file.masked):
            if not file.in_test(match.start()):
                line = file.line_of(match.start())
                by_name.setdefault(("box-error", "BoxError"), []).append((file.crate, file.rel, "BoxError", f"{line}: BoxError"))
        for span in file.functions:
            if file.in_test(span.start):
                continue
            where = (file.crate, file.rel, span.name, f"{file.line_of(span.start)}: fn {span.name}")
            family = next((name for name, pattern in _HELPER_FAMILIES if pattern.search(span.name)), None)
            if family is None and _ESCAPE_NAME_RE.search(span.name) and _MARKUP_ENTITY_RE.search(file.text[span.open : span.close]):
                family = "markup-escape"
            if family:
                by_name.setdefault((family, span.name), []).append(where)
            key = _shape_key(file, span)
            if key is not None:
                by_shape.setdefault(key, []).append(where)
    allow = _helper_copy_allow(tree.root)
    matched: set[tuple[str, str]] = set()
    found: dict[tuple[str, str], str] = {}
    for kind, groups in (("same name", by_name.values()), ("same body shape", by_shape.values())):
        for group in groups:
            if len({crate for crate, _, _, _ in group}) < 2:
                continue
            kept = []
            for member in group:
                if (member[1], member[2]) in allow:
                    matched.add((member[1], member[2]))
                else:
                    kept.append(member)
            if len({crate for crate, _, _, _ in kept}) > 1:
                for crate, rel, _, detail in kept:
                    found.setdefault((crate, f"{rel}:{detail} ({kind})"), "")
    for (rel, name), reason in sorted(allow.items()):
        entry = f"{HELPER_COPY_ALLOW_FILE}: helper-copy allow entry {rel} {name}"
        if not reason:
            found.setdefault((REPO_CRATE, f"{entry} has no reason"), "")
        if (rel, name) not in matched:
            found.setdefault((REPO_CRATE, f"{entry} matches no copy"), "")
    return sorted(found)


def rule_test_assert(tree: RustTree) -> list[Hit]:
    hits: list[Hit] = []
    for file in tree.files:
        by_start = {span.start: span for span in file.functions}
        asserting = tree.asserting_names.get(file.crate, set())
        for attr in _TEST_ATTR_RE.finditer(file.masked):
            declared = _FN_RE.search(file.masked, attr.end())
            if declared is None or not _BETWEEN_ATTRS_RE.fullmatch(file.masked, attr.end(), declared.start()):
                continue
            span = by_start.get(declared.start())
            if span is None:
                continue
            body = file.masked[span.open : span.close]
            attributes = file.masked[attr.start() : declared.start()]
            if "should_panic" in attributes or _ASSERT_RE.search(body) or asserting & set(_CALLEE_RE.findall(body)):
                continue
            hits.append((file.crate, f"{file.rel}:{file.line_of(span.start)}: test {span.name} has no assertion"))
    return hits


def rule_format_string(tree: RustTree) -> list[Hit]:
    names = tree.format_names
    hits: list[Hit] = []
    for file in tree.files:
        if file.test_file:
            continue
        for literal in file.literals:
            if literal.value not in names or file.in_test(literal.start):
                continue
            before = file.masked[max(0, literal.start - 4) : literal.start].rstrip()
            if before.endswith(("==", "!=")) or _FORMAT_FOLLOW_RE.match(file.masked, literal.end):
                hits.append((file.crate, f'{file.rel}:{file.line_of(literal.start)}: format name "{literal.value}" compared as a string'))
    return hits


def rule_host_call(tree: RustTree) -> list[Hit]:
    hits: list[Hit] = []
    for file in tree.files:
        if file.crate in HOST_EXEMPT_CRATES or file.test_file or file.rel.endswith("/build.rs") or "/examples/" in file.rel:
            continue
        if any(file.rel.startswith(prefix) for prefix in HOST_CALL_ALLOW):
            continue
        lines = {file.line_of(match.start()) for match in _HOST_CALL_RE.finditer(file.masked) if not file.in_test(match.start())}
        hits.extend((file.crate, f"{file.rel}:{line}: direct std host call in a crate of layers 0 to 2") for line in sorted(lines))
    return hits


def parse_machete(output: str) -> list[Hit]:
    hits: list[Hit] = []
    crate = REPO_CRATE
    for line in output.splitlines():
        if " -- " in line and not line.startswith("\t"):
            crate = line.split(" -- ", 1)[0].strip()
        elif line.startswith("\t") and line.strip():
            hits.append((crate, f"crates/{crate}/Cargo.toml:1: unused dependency {line.strip()}"))
    return hits


def _crate_dependency_keys(manifest: dict) -> list[str]:
    tables = [manifest.get("dependencies", {}), manifest.get("build-dependencies", {})]
    for target in manifest.get("target", {}).values():
        tables += [target.get("dependencies", {}), target.get("build-dependencies", {})]
    return [key for table in tables for key in table]


def rule_unused_dep(tree: RustTree) -> list[Hit]:
    machete = shutil.which("cargo-machete")
    if machete:
        proc = subprocess.run([machete, str(tree.root)], capture_output=True, text=True, check=False)
        return parse_machete(proc.stdout)
    corpus: dict[str, list[str]] = {}
    for file in tree.files:
        corpus.setdefault(file.crate, []).append(file.masked)
    hits: list[Hit] = []
    for manifest_path in sorted((tree.root / "crates").glob("*/Cargo.toml")):
        crate = manifest_path.parent.name
        manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
        features = json.dumps(manifest.get("features", {}))
        code = "\n".join(corpus.get(crate, []))
        for key in _crate_dependency_keys(manifest):
            in_features = f"dep:{key}" in features or f'"{key}/' in features or f'"{key}?/' in features
            if not in_features and not re.search(rf"\b{re.escape(key.replace('-', '_'))}\b", code):
                hits.append((crate, f"crates/{crate}/Cargo.toml:1: unused dependency {key}"))
    return hits


def rule_layer_link(tree: RustTree) -> list[Hit] | None:
    script = tree.root / LAYER_CHECK_SCRIPT
    if not script.is_file():
        return None
    proc = subprocess.run([sys.executable, str(script)], cwd=tree.root, capture_output=True, text=True, check=False)
    if proc.returncode == 0:
        return []
    if proc.returncode == EXIT_TOOL_MISSING:
        raise ToolMissing(proc.stderr.strip() or f"{LAYER_CHECK_SCRIPT} exited with {EXIT_TOOL_MISSING}")
    lines = [line for line in (proc.stdout + proc.stderr).splitlines() if line.strip()]
    return [(REPO_CRATE, line) for line in lines] or [(REPO_CRATE, f"{LAYER_CHECK_SCRIPT} failed")]


def _is_tool_script(rel: str, executable: bool) -> bool:
    parts = rel.split("/")
    if parts[0] == "crates":
        if len(parts) < 4 or parts[2] != "tools":
            return False
        inside = parts[3:]
    elif parts[0] == "tools":
        inside = parts[1:]
    else:
        return False
    name = inside[-1]
    if any(part in TOOL_DATA_DIRS or part == "tests" for part in inside[:-1]) or name.startswith(("._", "test_")):
        return False
    if name in ("__init__.py", "conftest.py") or name.endswith("_test.py"):
        return False
    return Path(name).suffix in TOOL_SCRIPT_SUFFIXES or (executable and "." not in name)


def rule_tool_reader(tree: RustTree) -> list[Hit]:
    root = tree.root
    candidates: list[str] = []
    index: dict[str, set[str]] = {}
    for rel in tree.tracked:
        path = root / rel
        if not path.is_file():
            continue
        if _is_tool_script(rel, os.access(path, os.X_OK)):
            candidates.append(rel)
        if path.suffix not in READER_SUFFIXES or path.name.startswith("._") or path.stat().st_size > READER_MAX_BYTES:
            continue
        for word in set(_WORD_RE.findall(path.read_text(encoding="utf-8", errors="replace"))):
            index.setdefault(word, set()).add(rel)
            index.setdefault(word.rsplit("/", 1)[-1], set()).add(rel)
    hits: list[Hit] = []
    for rel in candidates:
        name = rel.rsplit("/", 1)[-1]
        readers = index.get(name, set()) | index.get(rel, set())
        if name.endswith(".py") and len(name) > 6:
            readers |= {other for other in index.get(name[:-3], set()) if other.endswith(".py")}
        if not readers - {rel}:
            crate = rel.split("/")[1] if rel.startswith("crates/") else REPO_CRATE
            hits.append((crate, f"{rel}:1: no test, script, README or workflow names this tool"))
    return hits


RULE_FUNCTIONS = {
    "file-lines": rule_file_lines,
    "test-file-lines": rule_test_file_lines,
    "fn-lines": rule_fn_lines,
    "flat-match": rule_flat_match,
    "allow-reason": rule_allow_reason,
    "ignore-reason": rule_ignore_reason,
    "helper-copy": rule_helper_copy,
    "test-assert": rule_test_assert,
    "format-string": rule_format_string,
    "tool-reader": rule_tool_reader,
    "layer-link": rule_layer_link,
    "unused-dep": rule_unused_dep,
    "host-call": rule_host_call,
}


def collect_findings(root: Path, rules: list[str], tracked: list[str]) -> Findings:
    tree = RustTree(root, tracked)
    return {rule: run_rule(rule, RULE_FUNCTIONS[rule], tree) for rule in RUST_RULES if rule in rules}


def count_by_crate(hits: list[Hit]) -> Counter[str]:
    return Counter(crate for crate, _ in hits)


def format_counts(findings: Findings, crates: list[str] | None) -> list[str]:
    lines: list[str] = []
    total = 0
    for rule, hits in findings.items():
        if hits is None:
            lines.append(f"{rule} * not-wired")
            continue
        counts = count_by_crate(hits)
        shown = sorted(crates) if crates else sorted(counts)
        subtotal = 0
        for crate in shown:
            lines.append(f"{rule} {crate} {counts.get(crate, 0)}")
            subtotal += counts.get(crate, 0)
        lines.append(f"{rule} * {subtotal}")
        total += subtotal
    lines.append(f"total {total}")
    return lines


def filter_crates(findings: Findings, crates: list[str] | None) -> Findings:
    if not crates:
        return findings
    return {
        rule: None if hits is None else [hit for hit in hits if hit[0] in crates] for rule, hits in findings.items()
    }


def evaluate_counts(findings: Findings, baseline_data: dict, baseline_label: str) -> tuple[list[str], int]:
    errors: list[str] = []
    lowerable = 0
    configured: dict[str, dict[str, int]] = baseline_data.get("counts", {})
    for rule, hits in findings.items():
        if hits is None:
            continue
        limits = configured.get(rule, {})
        actual = count_by_crate(hits)
        for crate in sorted(set(actual) | set(limits)):
            found, allowed = actual.get(crate, 0), limits.get(crate, 0)
            if found > allowed:
                errors.append(f"[{rule}] {baseline_label}:1: count for '{crate}' is {found}, baseline is {allowed}")
                errors.extend(f"[{rule}] {text}" for owner, text in hits if owner == crate)
            elif found < allowed:
                lowerable += 1
    return errors, lowerable
