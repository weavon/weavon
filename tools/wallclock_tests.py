#!/usr/bin/env python3
"""Find the Rust tests whose verdict depends on a wall-clock time.

A test like `assert!(started.elapsed() < Duration::from_secs(2))` passes on a
quiet machine and fails on a loaded one. The default gate must give the same
verdict on each machine, so a test asserts on a deterministic measure (steps,
a count, the output) instead. A real time limit stays only inside the block
`if std::env::var_os("WEAVON_TIMING").is_some() { ... }`. The `timing` profile
of scripts/gate.py sets the variable and runs the tests one at a time.

The scan:
1. Blank out comments and string contents in each `.rs` file under
   crates/*/src, crates/*/tests and crates/*/benches.
2. A function is time-asserting when an assertion (`assert!`, `assert_eq!`,
   `assert_ne!`, `debug_assert!`, or `panic!` in an `if`) reads a measured
   time: `.elapsed()`, `Instant::now`, `SystemTime::now`, or a local variable
   bound from one of them or from a function that returns a measured time.
   An `if` on a measured time that pushes to a list counts too, when an
   assertion reads the list or the function returns it.
3. A function is also time-asserting when it calls a time-asserting helper of
   the same file (for example `assert_within(elapsed, limit)`).
4. Each `#[test]` function that is time-asserting is a finding. An assertion
   inside the WEAVON_TIMING block does not count, and neither does a lower
   bound such as `started.elapsed() >= Duration::from_millis(900)`.
5. Each assertion inside the WEAVON_TIMING block must compare a measured time.
   Any other assertion in the block is a finding.

Usage: wallclock_tests.py [--root DIR] [--list] [--guards]
Exit code: 0 when no test outside the timing profile asserts on a time and
each guarded assertion compares a measured time, else 1.
"""

from __future__ import annotations

import argparse
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Literal

ROOT = Path(__file__).resolve().parent.parent

TOKEN = re.compile(
    r'''\bb?r(?P<h>#{0,255})"[\s\S]*?"(?P=h)|"(?:\\[\s\S]|[^"\\])*"|(?:\bb)?'(?:\\.|[^'\\\n])'|//[^\n]*|/\*'''
)
BLOCK = re.compile(r"/\*|\*/")
FN = re.compile(r"\bfn\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*(?:<[^>{;]*>)?\s*\(")
ASSERT = re.compile(r"\b(?:debug_)?assert(?:_eq|_ne)?!\s*[\(\[{]")
# A measured time: a clock read. A constant such as `Duration::from_secs(30)`
# compared with a configured value is not a measured time.
MEASURED = re.compile(
    r"\.elapsed\s*\(|\bInstant\s*::\s*now\b|\bSystemTime\s*::\s*now\b|\bCLOCK_[A-Z_]+\s*\.\s*now\b"
)
TIMING_ENV = "WEAVON_TIMING"
# The only accepted form of a real time limit: an assertion inside this block.
# The default gate does not set the variable; the `timing` profile sets it.
LOWER_BOUND = re.compile(r"\(\s*[A-Za-z_]\w*\s*\.elapsed\(\)\s*>=\s*(?:std::time::)?Duration::from_\w+\([\d_]+\)\s*,?[^<>]*\)")
GUARD_CONDITION = r'std::env::var_os\(\s*"WEAVON_TIMING"\s*\)\s*\.is_some\(\)'
TIMING_GUARD = re.compile(rf"\bif\s+{GUARD_CONDITION}\s*(?:&&[^{{]*)?\{{")


def strip_comments_and_strings(source: str) -> str:
    """Keeps the layout and the line numbers; comment and string bodies become spaces."""
    out: list[str] = []
    start = 0
    while token := TOKEN.search(source, start):
        out.append(source[start:token.start()])
        text = token.group()
        end = token.end()
        if text == "/*":
            depth = 1
            for mark in BLOCK.finditer(source, end):
                depth += 1 if mark.group() == "/*" else -1
                if depth == 0:
                    end = mark.end()
                    break
            else:
                end = len(source)
            text = source[token.start():end]
        if text.startswith("/"):
            out.append(re.sub(r"[^\n]", " ", text))
        elif text == f'"{TIMING_ENV}"':
            out.append(text)
        else:
            # A string or a character keeps its length, so offsets stay valid.
            out.append('"' + re.sub(r"[^\n]", " ", text[1:-1]) + '"')
        start = end
    out.append(source[start:])
    return "".join(out)


def matching(text: str, open_index: int) -> int:
    pairs = {"(": ")", "[": "]", "{": "}"}
    stack = [pairs[text[open_index]]]
    for index in range(open_index + 1, len(text)):
        char = text[index]
        if char in pairs:
            stack.append(pairs[char])
        elif stack and char == stack[-1]:
            stack.pop()
            if not stack:
                return index
    return len(text) - 1


@dataclass
class Function:
    name: str
    line: int
    params: str
    body: str
    attributes: str
    is_test: bool


def functions(code: str) -> list[Function]:
    found: list[Function] = []
    for match in FN.finditer(code):
        brace = code.find("{", match.end())
        semicolon = code.find(";", match.end())
        if brace < 0 or (0 <= semicolon < brace):
            continue
        end = matching(code, brace)
        # The attributes are the text between the previous item and this function.
        window = code[max(0, match.start() - 600): match.start()]
        attributes = window[max(window.rfind("}"), window.rfind(";"), window.rfind("{")) + 1:]
        is_test = re.search(r"#\[(?:tokio::)?test\b", attributes) is not None
        params = code[match.end() - 1: matching(code, match.end() - 1) + 1]
        found.append(Function(match.group("name"), code.count("\n", 0, match.start()) + 1,
                              params, code[brace:end + 1], attributes, is_test))
    return found


def time_reader(time_names: set[str]) -> re.Pattern[str]:
    words = MEASURED.pattern
    if time_names:
        words += "|" + "|".join(rf"\b{re.escape(name)}\b" for name in sorted(time_names))
    return re.compile(words)


def top_level_parts(text: str, separator: re.Pattern[str]) -> list[str]:
    parts: list[str] = []
    depth = 0
    start = 0
    index = 0
    while index < len(text):
        char = text[index]
        if char in "([{":
            depth += 1
        elif char in ")]}":
            depth -= 1
        elif depth == 0 and (match := separator.match(text, index)):
            parts.append(text[start:index])
            start = index = match.end()
            continue
        index += 1
    parts.append(text[start:])
    return parts


COMMA = re.compile(r",")
LOGIC = re.compile(r"&&|\|\|")
COMPARISON = re.compile(r"(?<![-=<>:])[<>]=?(?![<>])")


def compares_a_time(macro: str, args: str, reads_time: re.Pattern[str]) -> bool:
    if "_eq" in macro or "_ne" in macro:
        return False
    condition = top_level_parts(args[1:-1], COMMA)[0]
    return any(
        COMPARISON.search(clause) and reads_time.search(blank_bracket_contents(clause))
        for clause in top_level_parts(condition, LOGIC)
    )


def blank_bracket_contents(text: str) -> str:
    out: list[str] = []
    depth = 0
    for char in text:
        if char in ")]}":
            depth -= 1
        out.append(char if depth == 0 or char in "()[]{}" else " ")
        if char in "([{":
            depth += 1
    return "".join(out)


def guarded_spans(body: str) -> list[tuple[int, int]]:
    return [(m.end() - 1, matching(body, m.end() - 1)) for m in TIMING_GUARD.finditer(body)]


def asserted_names(body: str, guarded: list[tuple[int, int]]) -> set[str]:
    names: set[str] = set()
    for match in ASSERT.finditer(body):
        if not any(start < match.start() < end for start, end in guarded):
            args = body[match.end() - 1: matching(body, match.end() - 1) + 1]
            names.update(re.findall(r"[A-Za-z_]\w*", top_level_parts(args[1:-1], COMMA)[0]))
    return names


def asserts_on_time(body: str, reads_time: re.Pattern[str], timed_calls: set[str]) -> bool:
    guarded = guarded_spans(body)
    for match in ASSERT.finditer(body):
        if any(start < match.start() < end for start, end in guarded):
            continue
        args = body[match.end() - 1: matching(body, match.end() - 1) + 1]
        # A lower bound after a real wait (`elapsed() >= limit`) holds on a
        # loaded machine too: a busy machine only makes the wait longer.
        if LOWER_BOUND.fullmatch(args):
            continue
        if compares_a_time(match.group(), args, reads_time):
            return True
    for match in re.finditer(r"\bif\s+([^{]+)\{", body):
        if re.match(GUARD_CONDITION, match.group(1)) or any(start < match.start() < end for start, end in guarded):
            continue
        block = body[match.end() - 1: matching(body, match.end() - 1) + 1]
        if not reads_time.search(match.group(1)):
            continue
        if re.search(r"\bpanic!\s*\(", block):
            return True
        # The block records the slow case in a list that an assertion reads,
        # or in the list that a helper returns to its caller.
        checked = asserted_names(body, guarded) | set(re.findall(r"([A-Za-z_]\w*)\s*\}\s*$", body))
        if any(push in checked for push in re.findall(r"\b([A-Za-z_]\w*)\s*\.\s*push\s*\(", block)):
            return True
    # A call of a time-asserting helper (a free function, not a method).
    return any(re.search(rf"(?<![.\w]){re.escape(name)}\s*\(", body) for name in timed_calls)


@dataclass(frozen=True)
class Finding:
    path: str
    line: int
    name: str
    kind: Literal["time", "guard"] = "time"


@dataclass(frozen=True)
class GuardedAssert:
    path: str
    line: int
    name: str
    condition: str
    compares_time: bool


SEMICOLON = re.compile(r";")
LET = re.compile(r"\blet\s+(?:mut\s+)?(?P<pattern>\([^=]*?\)|[A-Za-z_]\w*)\s*(?::[^=]+)?=(?!=)")
BEST_OF = re.compile(r"\.\s*(?:min|max)\s*\(")
TYPE_BRACKETS = str.maketrans("<>", "()")
REASSIGNMENT = re.compile(r"(?<=[;{}])\s*(?P<pattern>[A-Za-z_]\w*)\s*=(?![=>])")


def timed_returns(code: str, funcs: list[Function]) -> dict[str, int | None]:
    found: dict[str, int | None] = {}
    for f in funcs:
        start = code.find(f.params)
        returns = code[start + len(f.params): code.find(f.body, start)]
        if not MEASURED.search(f.body) or "Duration" not in returns:
            continue
        kind = returns.split("->", 1)[-1].strip()
        if kind.startswith("("):
            items = top_level_parts(kind[1:kind.rfind(")")].translate(TYPE_BRACKETS), COMMA)
            found[f.name] = next((i for i, item in enumerate(items) if "Duration" in item), None)
        else:
            found[f.name] = None
    return found


def measured_names(f: Function, returns: dict[str, int | None]) -> set[str]:
    calls = dict(returns)
    names: set[str] = set()
    if not f.is_test:
        for p in re.finditer(r"([A-Za-z_]\w*)\s*:\s*(?:std::time::)?(?:Duration|Instant)\b", f.params):
            names.add(p.group(1))
        for p in re.finditer(r"([A-Za-z_]\w*)\s*:\s*(?:impl\s+|&\s*dyn\s+)?Fn(?:Mut|Once)?\s*\([^)]*\)\s*->\s*(?:std::time::)?Duration\b", f.params):
            calls[p.group(1)] = None
    bindings = [
        (m.group("pattern"), top_level_parts(f.body[m.end():], SEMICOLON)[0].strip())
        for m in (*LET.finditer(f.body), *REASSIGNMENT.finditer(f.body))
    ]

    def direct(value: str) -> bool:
        if re.match(r"(?:move\s+)?\|", value):
            value = value[value.index("|", value.index("|") + 1) + 1:]
            return bool(time_reader(names).search(value)) or any(
                re.search(rf"(?<![.\w]){re.escape(name)}\s*\(", value) for name in calls)
        top = blank_bracket_contents(value)
        if BEST_OF.search(top):
            top = value
        return bool(time_reader(names).search(top)) or any(
            re.search(rf"(?<![.\w]){re.escape(name)}\s*\(", top) and calls[name] is None for name in calls)

    for _ in range(3):
        for pattern, value in bindings:
            if pattern.startswith("("):
                items = [item.strip().removeprefix("mut ").strip() for item in top_level_parts(pattern[1:-1], COMMA)]
                if value.startswith("(") and matching(value, 0) == len(value) - 1:
                    for item, part in zip(items, top_level_parts(value[1:-1], COMMA)):
                        if direct(part.strip()):
                            names.add(item)
                    continue
                call = re.match(r"([A-Za-z_]\w*)\s*\(", value)
                if call and calls.get(call.group(1), None) is not None and calls[call.group(1)] < len(items):
                    names.add(items[calls[call.group(1)]])
            elif direct(value):
                if re.match(r"(?:move\s+)?\|", value):
                    calls[pattern] = None
                else:
                    names.add(pattern)
    return {name for name in names if name != "_"}


def guarded_asserts(source: str, code: str, funcs: list[Function], rel: str) -> list[GuardedAssert]:
    found: list[GuardedAssert] = []
    returns = timed_returns(code, funcs)
    for f in funcs:
        spans = guarded_spans(f.body)
        if not spans:
            continue
        reads_time = time_reader(measured_names(f, returns))
        offset = code.find(f.body)
        for start, end in spans:
            for match in ASSERT.finditer(f.body, start, end):
                close = matching(f.body, match.end() - 1)
                args = f.body[match.end() - 1: close + 1]
                at = offset + match.start()
                text = source[at: offset + close + 1]
                found.append(GuardedAssert(
                    rel, code.count("\n", 0, at) + 1, f.name, " ".join(text.split()),
                    compares_a_time(match.group(), args, reads_time),
                ))
    return found


def scan_file(path: Path, rel: str, guards: list[GuardedAssert] | None = None) -> list[Finding]:
    source = path.read_text(encoding="utf-8", errors="replace")
    code = strip_comments_and_strings(source)
    funcs = functions(code)
    # Functions that return a measured time, for example `fn time(f) -> Duration`.
    returns = timed_returns(code, funcs)
    timed: set[str] = set()
    changed = True
    while changed:
        changed = False
        for f in funcs:
            if f.name in timed:
                continue
            reads_time = time_reader(measured_names(f, returns))
            helpers = {g.name for g in funcs if g.name in timed and not g.is_test} - {f.name}
            if asserts_on_time(f.body, reads_time, helpers):
                timed.add(f.name)
                changed = True
    in_block = guarded_asserts(source, code, funcs, rel)
    if guards is not None:
        guards.extend(in_block)
    return [
        Finding(rel, f.line, f.name)
        for f in funcs
        if f.is_test and f.name in timed
    ] + [Finding(rel, g.line, g.name, "guard") for g in in_block if not g.compares_time]


def scan(root: Path, guards: list[GuardedAssert] | None = None) -> list[Finding]:
    findings: list[Finding] = []
    for folder in sorted(root.glob("crates/*")):
        for sub in ("src", "tests", "benches"):
            for path in sorted((folder / sub).rglob("*.rs")):
                if path.name.startswith("._"):
                    continue
                findings.extend(scan_file(path, path.relative_to(root).as_posix(), guards))
    return findings


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--list", action="store_true", help="print each finding")
    parser.add_argument("--guards", action="store_true", help="print each assertion in a WEAVON_TIMING block")
    args = parser.parse_args(argv)
    guards: list[GuardedAssert] = []
    findings = scan(args.root, guards)
    if args.guards:
        for g in guards:
            print(f"{'time' if g.compares_time else 'NO-TIME'}\t{g.path}:{g.line}\t{g.name}\t{g.condition}")
    if args.list or findings:
        for finding in findings:
            if finding.kind == "guard":
                print(f"{finding.path}:{finding.line}: {finding.name}: the WEAVON_TIMING block holds an assertion that compares no measured time; move it out of the block")
            else:
                print(f"{finding.path}:{finding.line}: {finding.name}")
    timed = [f for f in findings if f.kind == "time"]
    wrong = len(findings) - len(timed)
    files = len({f.path for f in timed})
    print(f"wallclock-tests: {len(timed)} tests in {files} files assert on a wall-clock time; "
          f"{wrong} guarded assertions compare no time", file=sys.stderr)
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
