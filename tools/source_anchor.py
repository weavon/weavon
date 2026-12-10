from __future__ import annotations

import re
import sys
from pathlib import Path
from typing import Callable

ROOT = Path(__file__).resolve().parent.parent


class AnchorMissing(ValueError):
    def __init__(self, tool: str, path: Path, anchor: str) -> None:
        try:
            shown = Path(path).resolve().relative_to(ROOT).as_posix()
        except ValueError:
            shown = str(path)
        super().__init__(f"{Path(tool).name}: {shown} has no text {anchor!r}")


class Source:
    def __init__(self, tool: str, path: Path | str, text: str | None = None) -> None:
        self.tool = tool
        self.path = Path(path)
        if text is None:
            if not self.path.is_file():
                raise AnchorMissing(tool, self.path, "(the file)")
            text = self.path.read_text(encoding="utf-8")
        self.text = text

    def index(self, anchor: str, start: int = 0) -> int:
        position = self.text.find(anchor, start)
        if position < 0:
            raise AnchorMissing(self.tool, self.path, anchor)
        return position

    def search(self, pattern: str, flags: int = 0, start: int = 0) -> re.Match:
        match = re.compile(pattern, flags).search(self.text, start)
        if match is None:
            raise AnchorMissing(self.tool, self.path, pattern)
        return match

    def finditer(self, pattern: str, flags: int = 0) -> list[re.Match]:
        matches = list(re.compile(pattern, flags).finditer(self.text))
        if not matches:
            raise AnchorMissing(self.tool, self.path, pattern)
        return matches

    def section(self, begin: str, end: str | None = None) -> Source:
        start = self.index(begin)
        stop = len(self.text) if end is None else self.index(end, start + len(begin))
        return Source(self.tool, self.path, self.text[start:stop])


def guarded(main: Callable[[], None]) -> None:
    try:
        main()
    except AnchorMissing as error:
        sys.exit(str(error))
