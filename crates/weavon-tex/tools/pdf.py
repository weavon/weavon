#!/usr/bin/env python3
"""Compares the display pages of LaTeX documents with the PDF output of `pdflatex`.

    pdf.py OWN.txt REFERENCE.pdf [OWN.txt REFERENCE.pdf ...]

`OWN.txt` is the file of `--display` of `examples/tex.rs` for a run in the PDF
mode, and `pdflatex` made `REFERENCE.pdf` from the same files. The tool reads the
places of the glyphs, the rules, the images, the links and the destinations from
the content streams of the PDF file. It prints one line for each document and
the first difference of each kind. The exit code is 1 when a page differs.

A size in a PDF file of pdfTeX has three decimal digits of 1/72 inch, and the
distances in a line add up. So a place agrees when the distance is at most 0.05
of 1/72 inch. `virtual_font.py` replaces the characters of virtual fonts, and
the tool finds their files with `kpsewhich`.
"""

import re
import sys
from pathlib import Path

import virtual_font
from pdf_file import Painter, Pdf, Ref, box, product

TOLERANCE = 0.05
SCALED = 72 / 72.27 / 65536
def rectangle(x1, y1, x2, y2):
    return min(x1, x2), min(y1, y2), max(x1, x2), max(y1, y2)


def reference_pages(path):
    pdf = Pdf(Path(path).read_bytes())
    for page in pdf.pages():
        painter = Painter(pdf)
        contents = page.get("/Contents")
        if contents is not None:
            parts = [contents] if isinstance(contents, Ref) else contents
            for part in parts:
                painter.paint(pdf.stream(part)[1], page["/Resources"], (1, 0, 0, 1, 0, 0))
        links = [pdf.get(link) for link in pdf.get(page.get("/Annots")) or []]
        yield {
            "size": tuple(pdf.get(page["/MediaBox"])[2:]),
            **{kind: painter.places(kind) for kind in ("glyphs", "rules", "images")},
            "links": [rectangle(*pdf.get(link["/Rect"])) for link in links],
        }


def own_pages(path):
    """Reads the display pages. A place gets the coordinates of a PDF page."""
    text = Path(path).read_text(encoding="utf-8", errors="replace")
    for page in re.split(r"(?m)^(?=page \[)", text)[1:]:
        lines = page.splitlines()
        scale = SCALED * int(lines[0].split()[-1]) / 1000
        paper = next(line.split() for line in lines if line.startswith("paper "))
        width, height = (int(size) * SCALED for size in paper[1:])
        yield {
            "size": (width, height),
            **own_parts(lines[1:], (scale, 0, 0, -scale, 72, height - 72)),
        }


def own_parts(lines, ctm):
    parts = {"glyphs": [], "rules": [], "images": [], "links": []}
    saved = []
    for line in lines:
        words = line.split(" ")
        if line == "save" or len(words) == 4 and words[1] == "form":
            saved.append(ctm)
            if len(words) == 4:
                ctm = product(ctm, (1, 0, 0, 1, int(words[2]), int(words[0])))
        elif line in ("restore", "}"):
            ctm = saved.pop()
        elif words[0] == "transform":
            ctm = product(ctm, [float(value) for value in line[11:-1].split(", ")])
        elif words[0] == "link":
            for area in re.findall(r" (-?\d+),(-?\d+),(\d+),(\d+)(?= |$)", line):
                y, x, width, height = map(int, area)
                parts["links"].append(box(ctm, x, y, width, -height))
        elif not re.fullmatch(r"-?\d+", words[0]):
            continue
        elif len(words) > 2 and words[1] in ("rule", "image"):
            y, x, width, height = int(words[0]), *map(int, words[2:5])
            parts[f"{words[1]}s"].append(box(ctm, x, y, width, -height))
        elif len(words) > 3 and words[2].endswith(":"):
            y, size = int(words[0]), int(words[2][:-1])
            for glyph in words[3:]:
                code, x = glyph.split("@")
                code, x = int(code, 16 if words[1] == "unicode" else 10), int(x)
                glyphs, rules = virtual_font.parts(words[1], size, code)
                place = product(ctm, (1, 0, 0, 1, x, y))
                parts["glyphs"] += [product(place, (1, 0, 0, 1, *at))[4:] for at in glyphs]
                parts["rules"] += [box(place, *at, wide, -high) for *at, wide, high in rules]
    return parts


def missing(wanted, given, tolerance):
    """The items of `wanted` that have no equal item in `given`."""
    cells = {}
    for item in given:
        cells.setdefault((round(item[0]), round(item[1])), []).append(item)
    out = []
    for item in wanted:
        column, row = round(item[0]), round(item[1])
        near = [
            other
            for x in (column - 1, column, column + 1)
            for y in (row - 1, row, row + 1)
            for other in cells.get((x, y), ())
        ]
        if not any(
            all(abs(a - b) <= tolerance for a, b in zip(item, other, strict=True))
            for other in near
        ):
            out.append(item)
    return out


def compare(own_path, reference_path):
    own, reference = list(own_pages(own_path)), list(reference_pages(reference_path))
    same, first = 0, None
    counts = dict.fromkeys(("glyphs", "rules", "images", "links"), 0)
    lost = dict.fromkeys(counts, 0)
    for number, (mine, theirs) in enumerate(zip(own, reference, strict=False), 1):
        is_same = all(
            abs(a - b) <= TOLERANCE for a, b in zip(mine["size"], theirs["size"], strict=True)
        )
        for kind in counts:
            counts[kind] += len(theirs[kind])
            absent = missing(theirs[kind], mine[kind], TOLERANCE)
            extra = missing(mine[kind], theirs[kind], TOLERANCE)
            lost[kind] += len(absent) + len(extra)
            if absent or extra:
                is_same = False
                first = first or (
                    f"page {number} {kind}: {len(absent)} absent {absent[:1]}, "
                    f"{len(extra)} extra {extra[:1]}"
                )
        same += is_same
    parts = ", ".join(f"{lost[kind]}/{counts[kind]} {kind}" for kind in counts)
    print(
        f"{own_path}: {same} of {len(reference)} pages same, {len(own)} own pages, "
        f"different {parts}{'. ' + first if first else ''}",
        flush=True,
    )
    return same == len(reference) == len(own)


def main():
    paths = sys.argv[1:]
    results = [compare(*pair) for pair in zip(paths[::2], paths[1::2], strict=True)]
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
