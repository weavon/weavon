"""Find checks that the working tree makes weaker than a base revision.

A check gets weaker when a change adds an ignore mark, a skip condition, an
exclusion entry, or raises a baseline number. Each such addition must carry
a register id (`LIM-<n>`) or an issue id (`I-<AREA>-<n>`, `issue #<n>`,
`issues/<n>`) in the same line or entry. Without an id, the weaker check has
no record, and this check fails.

Marks compare by their first line, per file and kind. A mark line that the
base does not have must carry an id, unless it takes the place of a removed
mark that had no id (a new reason text). A mark that loses its id fails.

An ignore mark whose reason needs the oracle or the Pandoc test folder
(`NEEDS_ORACLE_REASON`) needs no id. The weekly ignored-tests job runs it.
"""

from __future__ import annotations

import importlib.util
import json
import re
import subprocess
import sys
from collections import Counter
from dataclasses import dataclass
from pathlib import Path
from typing import Callable

import tool_missing

_SUITE = importlib.util.spec_from_file_location("testsuite", Path(__file__).resolve().parent / "pandoc-testsuite" / "suite.py")
testsuite = importlib.util.module_from_spec(_SUITE)
sys.modules[_SUITE.name] = testsuite
_SUITE.loader.exec_module(testsuite)

ID_RE = re.compile(r"\bLIM-\d+\b|\bI-[A-Z][A-Z0-9]*-\d+\b|\bissues?/\d+\b|\b[Ii]ssue #\d+\b")
ENTRY_LINES = 4
NEEDS_ORACLE_REASON = re.compile(
    r'\bignore\s*=\s*"(?:requires|needs|uses)\b[^"]*(?:\b(?:oracle|pandoc)\b|WEAVON_ORACLE_PANDOC|WEAVON_PANDOC_SRC)',
    re.IGNORECASE,
)
ORACLE_IGNORE_MARK_COUNT = 114


@dataclass(frozen=True)
class MarkKind:
    """A kind of line that turns a check off, found with `git grep -P`."""

    name: str
    pathspec: str
    pattern: str
    # Empty, or a pattern that the entry of the match (the line and the next
    # ENTRY_LINES - 1 lines) must also match.
    confirm: str = ""


IGNORE = MarkKind("ignore", "*.rs", r"#\[\s*ignore\b|cfg_attr\(.*\bignore\b")
MARK_KINDS = (
    IGNORE,
    MarkKind("skip", "*.rs", r"\bif\s+!?\s*cfg!\(", confirm=r"^[^{]*\{\s*(continue\b|return\s*;|return\s+Ok\(\(\)\))"),
    MarkKind("skip", "*.py", r"@unittest\.skip|\bskipTest\(|pytest\.mark\.skip|\bpytest\.skip\("),
    MarkKind("skip", ".github/workflows/*.yml", r"continue-on-error:\s*true|\|\|\s*true\b|^\s*if:\s*false\b"),
)


@dataclass(frozen=True)
class Number:
    """A baseline number. A higher value is a weaker check."""

    key: str
    value: int
    entry: str


@dataclass(frozen=True)
class NumberFile:
    """A file of baseline numbers. A file that the base does not have is a new gate."""

    path: str
    read: Callable[[str], list[Number]]
    new_key_is_weaker: bool


def size_ledger_numbers(text: str) -> list[Number]:
    found: list[Number] = []
    inside = False
    for line in text.splitlines():
        if line.startswith("TARGET_BASELINES"):
            inside = True
            continue
        if inside and line.startswith("}"):
            break
        match = re.match(r'\s*"([^"]+)":\s*([\d_]+),', line) if inside else None
        if match:
            found.append(Number(match.group(1), int(match.group(2).replace("_", "")), line))
    return found


def hygiene_baseline_numbers(text: str) -> list[Number]:
    found: list[Number] = []
    for check, groups in json.loads(text).get("checks", {}).items():
        for group, spec in groups.items():
            found.append(Number(f"{check}:{group}", int(spec.get("count", 0)), json.dumps(spec)))
    return found


def exclusion_numbers(text: str) -> list[Number]:
    return [Number(testsuite.stored_id(item["id"]), 1, json.dumps(item)) for item in json.loads(text).get("exclusions", [])]


NUMBER_FILES = (
    NumberFile("tools/measure/size_ledger.py", size_ledger_numbers, False),
    NumberFile("tools/repo-hygiene-baseline.json", hygiene_baseline_numbers, True),
    NumberFile("tools/pandoc-testsuite/exclusions.json", exclusion_numbers, True),
)


def git(root: Path, *argv: str) -> subprocess.CompletedProcess:
    return tool_missing.run(["git", *argv], cwd=root, capture_output=True, text=True)


def resolve_base(root: Path, against: str) -> str:
    """The merge base with `against`. When HEAD is that merge base and the working
    tree is clean (a push to `against` itself), the first parent of HEAD."""
    head = git(root, "rev-parse", "HEAD")
    merge = git(root, "merge-base", "HEAD", against)
    if head.returncode != 0 or merge.returncode != 0:
        raise ValueError(f"cannot find the merge base of HEAD and {against}: {merge.stderr.strip()}")
    if merge.stdout.strip() != head.stdout.strip() or git(root, "status", "--porcelain").stdout.strip():
        return merge.stdout.strip()
    parent = git(root, "rev-parse", "HEAD^")
    if parent.returncode != 0:
        raise ValueError(f"HEAD is {against} and has no parent to compare with: {parent.stderr.strip()}")
    return parent.stdout.strip()


def grep_marks(root: Path, kind: MarkKind, revision: str | None) -> dict[str, list[tuple[int, str]]]:
    """Mark lines by file, as (line number, entry text); `revision` None is the working tree."""
    argv = ["grep", "-z", "-n", "-I", "-P", f"-A{ENTRY_LINES - 1}", "--no-color"]
    argv += ["-e", kind.pattern, revision] if revision else ["--untracked", "-e", kind.pattern]
    argv += ["--", kind.pathspec]
    proc = git(root, *argv)
    if proc.returncode not in (0, 1):
        raise ValueError(f"git {' '.join(argv)} failed: {proc.stderr.strip()}")
    prefix = f"{revision}:" if revision else ""
    lines: dict[str, dict[int, str]] = {}
    hits: dict[str, list[int]] = {}
    pattern = re.compile(kind.pattern)
    for raw in proc.stdout.splitlines():
        fields = raw.split("\0", 2)
        if len(fields) != 3 or not fields[0].startswith(prefix) or not fields[1].isdigit():
            continue
        path, number, text = fields[0][len(prefix):], int(fields[1]), fields[2]
        lines.setdefault(path, {})[number] = text
        if pattern.search(text):
            hits.setdefault(path, []).append(number)
    marks: dict[str, list[tuple[int, str]]] = {}
    for path, numbers in hits.items():
        for number in numbers:
            entry = "\n".join(lines[path].get(n, "") for n in range(number, number + ENTRY_LINES))
            if kind.confirm and not re.search(kind.confirm, entry):
                continue
            marks.setdefault(path, []).append((number, entry))
    return marks


def read_file(root: Path, path: str, revision: str | None) -> str | None:
    if revision is None:
        file = root / path
        return file.read_text(encoding="utf-8") if file.is_file() else None
    proc = git(root, "show", f"{revision}:{path}")
    return proc.stdout if proc.returncode == 0 else None


def first_line(entry: str) -> str:
    return entry.splitlines()[0].strip()


def weakened_marks(root: Path, base: str) -> list[str]:
    findings: list[str] = []
    for kind in MARK_KINDS:
        before = grep_marks(root, kind, base)
        after = grep_marks(root, kind, None)
        for path, marks in sorted(after.items()):
            new_lines = Counter(first_line(entry) for _, entry in marks)
            unmatched = Counter(first_line(entry) for _, entry in before.get(path, []))
            # An edited bare mark (a new reason text) takes the place of a
            # removed bare mark. A mark with an id that turns bare does not.
            removed_bare = sum(
                1 for _, entry in before.get(path, [])
                if not ID_RE.search(entry) and new_lines[first_line(entry)] == 0
            )
            for number, entry in marks:
                first = first_line(entry)
                if unmatched[first] > 0:
                    unmatched[first] -= 1
                elif ID_RE.search(entry) or (kind is IGNORE and NEEDS_ORACLE_REASON.search(first)):
                    continue
                elif removed_bare > 0:
                    removed_bare -= 1
                else:
                    findings.append(f"{path}:{number}: new {kind.name} mark with no register or issue id: {first[:100]}")
    return findings


def count_oracle_ignore_marks(root: Path) -> int:
    marks = grep_marks(root, IGNORE, None).values()
    return sum(1 for entries in marks for _, entry in entries if NEEDS_ORACLE_REASON.search(first_line(entry)))


def base_key(key: str, before: dict[str, int]) -> str:
    """The key of the base that held `key`: the key itself, or the longest folder group (`CHECK:DIR/`) above it."""
    if key in before:
        return key
    check, _, path = key.partition(":")
    folders = [k for k in before if k.endswith("/") and k.startswith(check + ":") and path.startswith(k[len(check) + 1 :])]
    return max(folders, key=len, default=key)


def weakened_numbers(root: Path, base: str) -> list[str]:
    findings: list[str] = []
    for spec in NUMBER_FILES:
        head_text = read_file(root, spec.path, None)
        if head_text is None:
            continue
        base_text = read_file(root, spec.path, base)
        if base_text is None:
            continue
        before = {n.key: n.value for n in spec.read(base_text)}
        # File groups that split a folder group of the base count together against that group.
        grouped: dict[str, list[Number]] = {}
        for number in spec.read(head_text):
            grouped.setdefault(base_key(number.key, before), []).append(number)
        for key, numbers in grouped.items():
            if key not in before and not spec.new_key_is_weaker:
                continue
            old, value = before.get(key, 0), sum(n.value for n in numbers)
            if value > old and not all(ID_RE.search(n.entry) for n in numbers):
                findings.append(
                    f"{spec.path}:1: '{key}' got weaker ({old} to {value}) "
                    "with no register or issue id in its line or entry"
                )
    return findings


def check_weakened(root: Path, against: str = "origin/main") -> list[str]:
    base = resolve_base(root, against)
    return weakened_marks(root, base) + weakened_numbers(root, base)
