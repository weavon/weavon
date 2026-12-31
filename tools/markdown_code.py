"""Shared CommonMark/GFM code-range scanner for Markdown hygiene and fact checks."""

from __future__ import annotations

import re
from dataclasses import dataclass

_OPEN_FENCE_RE = re.compile(r"^ {0,3}(`{3,}|~{3,})")
_CLOSE_FENCE_RE = re.compile(r"^ {0,3}(`{3,}|~{3,})[ \t]*$")
_ATX_HEADING_RE = re.compile(r"^ {0,3}#{1,6}(?:[ \t]|$)")
_THEMATIC_BREAK_RE = re.compile(r"^ {0,3}(?:(?:\*[ \t]*){3,}|(?:-[ \t]*){3,}|(?:_[ \t]*){3,})$")
_LIST_ITEM_RE = re.compile(r"^ {0,3}(?:[-*+]|\d{1,9}[.)])(?:[ \t]|$)")
_TABLE_ROW_RE = re.compile(r"^ {0,3}\|")


@dataclass(frozen=True)
class CodeRange:
    kind: str
    start: int
    end: int


def _strip_blockquotes(line: str, max_depth: int | None = None) -> tuple[int, int]:
    i = 0
    n = len(line)
    depth = 0
    while max_depth is None or depth < max_depth:
        spaces = 0
        j = i
        while j < n and line[j] == " " and spaces < 3:
            j += 1
            spaces += 1
        if j < n and line[j] == ">":
            j += 1
            if j < n and line[j] in (" ", "\t"):
                j += 1
            i = j
            depth += 1
        else:
            break
    return depth, i


def _is_escaped_tick(text: str, pos: int) -> bool:
    backslashes = 0
    i = pos - 1
    while i >= 0 and text[i] == "\\":
        backslashes += 1
        i -= 1
    return (backslashes % 2) == 1


def inline_code_spans(text: str) -> list[tuple[int, int]]:
    """Return `(start, end)` character offsets of every CommonMark inline code span in `text`."""
    spans: list[tuple[int, int]] = []
    i = 0
    n = len(text)
    while i < n:
        if text[i] != "`":
            i += 1
            continue
        if _is_escaped_tick(text, i):
            i += 1
            continue
        j = i
        while j < n and text[j] == "`":
            j += 1
        ticks = j - i
        k = j
        closed: tuple[int, int] | None = None
        while k < n:
            if text[k] == "`":
                k2 = k
                while k2 < n and text[k2] == "`":
                    k2 += 1
                if k2 - k == ticks:
                    closed = (i, k2)
                    break
                k = k2
            else:
                k += 1
        if closed is not None:
            spans.append(closed)
            i = closed[1]
        else:
            i = j
    return spans


def _map_virtual_offset(
    vpos: int,
    seg_map: list[tuple[int, int, int]],
    *,
    is_end: bool = False,
) -> int:
    for v_start, v_end, orig_start in seg_map:
        if is_end:
            if v_start < vpos <= v_end:
                return orig_start + (vpos - v_start)
        else:
            if v_start <= vpos < v_end:
                return orig_start + (vpos - v_start)
    last_v_start, _, last_orig_start = seg_map[-1]
    return last_orig_start + (vpos - last_v_start)


def scan_markdown_code(text: str) -> tuple[list[CodeRange], set[int]]:
    """Return `(code_ranges, fence_lines)` covering fenced blocks and inline code spans in `text`."""
    ranges: list[CodeRange] = []
    fence_lines: set[int] = set()

    in_fence = False
    fence_depth = 0
    fence_char = ""
    fence_len = 0

    para_segments: list[tuple[int, int]] = []
    para_bq_depth = -1

    def flush_paragraph() -> None:
        nonlocal para_bq_depth
        if not para_segments:
            return
        parts: list[str] = []
        seg_map: list[tuple[int, int, int]] = []
        v_cursor = 0
        for idx, (orig_start, orig_end) in enumerate(para_segments):
            if idx > 0:
                parts.append("\n")
                v_cursor += 1
            chunk = text[orig_start:orig_end]
            parts.append(chunk)
            seg_map.append((v_cursor, v_cursor + len(chunk), orig_start))
            v_cursor += len(chunk)
        virtual = "".join(parts)
        if "`" in virtual:
            for v_start, v_end in inline_code_spans(virtual):
                orig_start = _map_virtual_offset(v_start, seg_map, is_end=False)
                orig_end = _map_virtual_offset(v_end, seg_map, is_end=True)
                ranges.append(CodeRange("span", orig_start, orig_end))
        para_segments.clear()
        para_bq_depth = -1

    pos = 0
    for lineno, raw_line in enumerate(text.splitlines(keepends=True), 1):
        line_start = pos
        pos += len(raw_line)
        body = raw_line.rstrip("\r\n")
        body_end = line_start + len(body)

        if in_fence:
            bq_depth, offset = _strip_blockquotes(body, max_depth=fence_depth)
            if bq_depth < fence_depth:
                in_fence = False
            else:
                fence_lines.add(lineno)
                inner = body[offset:]
                close_match = _CLOSE_FENCE_RE.match(inner)
                if (
                    close_match
                    and close_match.group(1)[0] == fence_char
                    and len(close_match.group(1)) >= fence_len
                ):
                    in_fence = False
                else:
                    ranges.append(CodeRange("fence", line_start + offset, body_end))
                continue

        bq_depth, offset = _strip_blockquotes(body)
        inner = body[offset:]

        open_match = _OPEN_FENCE_RE.match(inner)
        if open_match:
            tok = open_match.group(1)
            if tok[0] == "~" or "`" not in inner[open_match.end() :]:
                flush_paragraph()
                in_fence = True
                fence_depth = bq_depth
                fence_char = tok[0]
                fence_len = len(tok)
                fence_lines.add(lineno)
                continue

        if not inner.strip() or _THEMATIC_BREAK_RE.match(inner):
            flush_paragraph()
            continue

        if _ATX_HEADING_RE.match(inner) or _TABLE_ROW_RE.match(inner):
            flush_paragraph()
            para_segments.append((line_start + offset, body_end))
            para_bq_depth = bq_depth
            flush_paragraph()
            continue

        if _LIST_ITEM_RE.match(inner):
            flush_paragraph()
            para_segments.append((line_start + offset, body_end))
            para_bq_depth = bq_depth
            continue

        if para_segments and bq_depth > para_bq_depth:
            flush_paragraph()
        if not para_segments:
            para_bq_depth = bq_depth
        para_segments.append((line_start + offset, body_end))

    flush_paragraph()
    return ranges, fence_lines
