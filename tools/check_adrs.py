#!/usr/bin/env python3
"""Check the index, the links, the status, the sections, the locator vectors and the dated snapshots of the decision records in docs/adr/."""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RECORD_NAME = re.compile(r"^\d{4}-[a-z0-9-]+\.md$")
OTHER_FILES = ("README.md", "review-sheet.md")
DESTINATION = r"(?:<([^>\n]*)>|([^\s)>]+))"
INLINE_LINK = re.compile(r"\]\(\s*" + DESTINATION + r"""(?:\s+(?:"[^"]*"|'[^']*'|\([^)]*\)))?\s*\)""")
LINK_DEFINITION = re.compile(r"^ {0,3}\[[^\]]+\]:\s*" + DESTINATION, re.MULTILINE)
INDEX_HEADER = "| Record | Question that it answers |"
STATUS = re.compile(r"^Status\. (\w+)\.")
STATUS_VALUES = ("Proposed", "Accepted")
REQUIRED_SECTIONS = ("## Context", "## Decision", "## Reasons", "## Rejected options")
STORAGE_RECORD = "0008-storage-modes.md"
STORAGE_MODES = ("WholeDocument", "WindowedStream", "EditOverlay")
LOCATOR_RECORD = "0002-locators.md"
VECTOR_HEADER = "| Input | Path | Part | Error |"
CONTROL = re.compile(r"[\x00-\x1f\x7f]")
SNAPSHOT = "origin/main"
DATE = re.compile(r"\b\d{4}-\d{2}-\d{2}\b")


def link_targets(text: str) -> set[str]:
    matches = INLINE_LINK.findall(text) + LINK_DEFINITION.findall(text)
    return {target for target in ((angle or bare).partition("#")[0] for angle, bare in matches) if target}


def local_links(text: str) -> set[str]:
    return {target for target in link_targets(text) if "/" not in target and ":" not in target}


def table_rows(lines: list[str], header: str) -> list[list[str]] | None:
    stripped = [line.strip() for line in lines]
    if header not in stripped:
        return None
    rows = []
    for line in stripped[stripped.index(header) + 2 :]:
        if not line.startswith("|"):
            break
        rows.append([cell.strip() for cell in line.strip("|").split("|")])
    return rows


def status_error(name: str, lines: list[str]) -> str | None:
    if not lines or not lines[0].startswith("# "):
        return f"{name}: the first line is not a title"
    under_title = next((line for line in lines[1:] if line.strip()), "")
    match = STATUS.match(under_title)
    if match is None:
        return f"{name}: no 'Status.' line under the title"
    if match.group(1) not in STATUS_VALUES:
        return f"{name}: status {match.group(1)!r} is not one of {', '.join(STATUS_VALUES)}"
    return None


def vector_errors(lines: list[str]) -> list[str]:
    rows = table_rows(lines, VECTOR_HEADER)
    if rows is None:
        return [f"{LOCATOR_RECORD}: no table with the header {VECTOR_HEADER!r}"]
    errors = []
    seen = set()
    for row in rows:
        if len(row) != 4:
            errors.append(f"{LOCATOR_RECORD}: vector row {row!r} has {len(row)} cells, not 4")
            continue
        given, path, part, error = row
        if given in seen:
            errors.append(f"{LOCATOR_RECORD}: vector {given} is in the table more than once")
        seen.add(given)
        if CONTROL.search(given + path):
            errors.append(f"{LOCATOR_RECORD}: vector {given.strip('`')!r} holds a raw control character. Write it as \\uXXXX")
        if "#" not in given:
            if (path, part, error) != (given, "", ""):
                errors.append(f"{LOCATOR_RECORD}: vector {given} has no `#`, so its path is the input, with no part and no error")
        elif not ((path and part and not error) or (error and not path and not part)):
            errors.append(f"{LOCATOR_RECORD}: vector {given} must have a path and a part, or an error, not both")
    return errors


def snapshot_errors(name: str, lines: list[str]) -> list[str]:
    return [
        f"{name}:{number}: names {SNAPSHOT} with no date. Give the date of the snapshot, as in 'on `{SNAPSHOT}` on 2026-12-10'"
        for number, line in enumerate(lines, 1)
        if SNAPSHOT in line and not DATE.search(line)
    ]


def check(folder: Path) -> list[str]:
    index = folder / "README.md"
    if not index.is_file():
        return [f"{index}: missing"]
    index_lines = index.read_text(encoding="utf-8").splitlines()
    errors = [
        f"{path.name} names {target}, which does not exist"
        for path in sorted(folder.glob("*.md"))
        for target in sorted(link_targets(path.read_text(encoding="utf-8")))
        if ":" not in target and not (folder / target).exists()
    ]
    rows = table_rows(index_lines, INDEX_HEADER)
    if rows is None:
        errors.append(f"README.md: no table with the header {INDEX_HEADER!r}")
        rows = []
    indexed = local_links("\n".join("|".join(row) for row in rows))
    errors += [
        f"{path.name}: not a record name, README.md or review-sheet.md"
        for path in sorted(folder.iterdir())
        if path.name not in OTHER_FILES and not RECORD_NAME.match(path.name)
    ]
    records = sorted(path for path in folder.iterdir() if RECORD_NAME.match(path.name))
    errors += [f"{path.name}: not in README.md" for path in records if path.name not in indexed]
    for path in records:
        lines = path.read_text(encoding="utf-8").splitlines()
        errors += [f"{path.name}: no {section!r} section" for section in REQUIRED_SECTIONS if section not in lines]
        status = status_error(path.name, lines)
        if status:
            errors.append(status)
        errors += snapshot_errors(path.name, lines)
    storage = folder / STORAGE_RECORD
    if not storage.is_file():
        errors.append(f"{STORAGE_RECORD}: missing")
    else:
        lines = set(storage.read_text(encoding="utf-8").splitlines())
        errors += [f"{STORAGE_RECORD}: no section for {mode}" for mode in STORAGE_MODES if f"### {mode}" not in lines]
    locators = folder / LOCATOR_RECORD
    if not locators.is_file():
        errors.append(f"{LOCATOR_RECORD}: missing")
    else:
        errors += vector_errors(locators.read_text(encoding="utf-8").splitlines())
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=ROOT, help="the repository root that holds docs/adr/")
    args = parser.parse_args(argv)
    folder = args.root / "docs/adr"
    errors = check(folder)
    for error in errors:
        print(f"check_adrs: {error}", file=sys.stderr)
    if errors:
        return 1
    count = sum(1 for path in folder.iterdir() if RECORD_NAME.match(path.name))
    print(f"check_adrs: {count} records are in the index and have a known status, each required section and dated snapshots")
    return 0


if __name__ == "__main__":
    sys.exit(main())
