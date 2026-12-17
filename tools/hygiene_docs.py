"""Find folders that the repository maps leave out.

Rule `repo-map` finds a folder with no row in its map. A row names a folder
when the first cell of a Markdown table row holds the path of the folder, or
a path in the folder, in backticks. `AGENTS.md` maps each top-level folder and
each folder in `plugins/` and `packaging/`. `docs/README.md` maps each folder
in `tools/`.
"""

from __future__ import annotations

import re
from pathlib import Path

MAPS = {
    "AGENTS.md": ("", "plugins/", "packaging/"),
    "docs/README.md": ("tools/",),
}

FIRST_CELL_RE = re.compile(r"^\s*\|([^|]*)\|")
BACKTICK_RE = re.compile(r"`([^`\n]+)`")
UP_PREFIX_RE = re.compile(r"^(?:\.\.?/)+")


def folders(tracked: list[str], prefix: str) -> set[str]:
    return {
        prefix + rest.split("/", 1)[0]
        for rel in tracked
        if rel.startswith(prefix) and "/" in (rest := rel[len(prefix) :])
    }


def row_paths(text: str) -> set[str]:
    return {
        UP_PREFIX_RE.sub("", path).rstrip("/")
        for match in map(FIRST_CELL_RE.match, text.splitlines())
        if match
        for path in BACKTICK_RE.findall(match.group(1))
    }


def check_repo_map(root: Path, tracked: list[str]) -> list[str]:
    findings: list[str] = []
    for map_rel, prefixes in MAPS.items():
        map_path = root / map_rel
        named = row_paths(map_path.read_text(encoding="utf-8")) if map_path.is_file() else set()
        for prefix in prefixes:
            for folder in sorted(folders(tracked, prefix)):
                if not any(path == folder or path.startswith(folder + "/") for path in named):
                    findings.append(f"{map_rel}:1: folder `{folder}/` has no row")
    return findings
