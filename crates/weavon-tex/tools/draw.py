#!/usr/bin/env python3
"""Compares the drawings of TikZ pictures with the output of `pdflatex`.

    tools/draw.py FILE.tex...

Each file is a LaTeX document with one page. Each program runs two times,
because a picture can use a position from the first run. The example `tex`
writes the page as SVG with the driver `packs/latex/pgfsys-weavon.def`.
`pdflatex` uses its own driver, and `pdftocairo` changes its page to SVG. The
same programs make an image of each page, and the result is the part of the
image that is different.

The programs `kpsewhich`, `pdflatex`, `pdftocairo`, `rsvg-convert` and
`pdftoppm` have to be in the PATH, and the example `tex` has to be a release
build. Set `WEAVON_TEX_EXAMPLE` to its path. `WEAVON_TEX_RESULTS` can name a
folder for the images.
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from latex import find, run_own
from type1 import Font

PACKS = Path(__file__).resolve().parents[3] / "packs" / "latex"
# A difference of one color channel below this number comes from the rounding
# of an edge. The largest number of a channel is 255.
CLEAR = 96
ALLOWED = 0.001
# PGF does not define where the first tile of a pattern is. So the images of
# this document only have to have the same amount of each color.
PATTERNS = "patterns"
ALLOWED_AMOUNT = 0.02


def with_outlines(svg):
    """Adds the outline of each glyph that the page uses."""
    fonts, outlines = {}, []
    for name, code in sorted(set(re.findall(r'"#(\S+)-(\d+)"', svg))):
        if name not in fonts:
            fonts[name] = Font(find(f"{name}.pfb").read_bytes())
        path = fonts[name].path(int(code))
        outlines.append(f'<path id="{name}-{code}" d="{path}"/>')
    start = svg.index("\n") + 1
    return svg[:start] + "<defs>" + "\n".join(outlines) + "</defs>\n" + svg[start:]


def own_pdf(source, kernel):
    result = source.with_suffix(".svg")
    text = "\\def\\pgfsysdriver{pgfsys-weavon.def}\n"
    source.write_text(text + source.read_text())
    options = ("--texmf", PACKS, "--load", kernel, "--svg", result, "--written", source.parent)
    run_own(source.parent, *options, source)
    lines = run_own(source.parent, *options, source)
    for line in lines[1:]:
        if "complete" not in line:
            print(f"{source.name}: {line}")
    result.write_text(with_outlines(result.read_text()))
    target = source.with_suffix(".pdf")
    subprocess.run(["rsvg-convert", "-f", "pdf", "-o", target, result], check=True)
    return target


def latex_pdf(source, _kernel):
    for _ in range(2):
        done = subprocess.run(
            ["pdflatex", "-interaction=nonstopmode", source.name],
            cwd=source.parent,
            capture_output=True,
            check=False,
        )
    if done.returncode:
        print(f"{source.name}: pdflatex: {done.stdout[-400:]}")
    svg, target = source.with_suffix(".svg"), source.with_suffix(".pdf")
    subprocess.run(["pdftocairo", "-svg", target, svg], check=True)
    subprocess.run(["rsvg-convert", "-f", "pdf", "-o", target, svg], check=True)
    return target


def image(pdf):
    """Returns the numbers of the color channels of the first page."""
    done = subprocess.run(
        ["pdftoppm", "-r", "300", "-singlefile", pdf], capture_output=True, check=True
    )
    kind, width, height, _, *_ = done.stdout[:40].split()
    size = int(width) * int(height) * 3
    assert kind == b"P6" and len(done.stdout) > size
    return done.stdout, done.stdout[-size:]


def amounts(numbers):
    return [sum(255 - number for number in numbers[channel::3]) for channel in range(3)]


def compare(source, kernel):
    images = []
    for kind, run in (("latex", latex_pdf), ("own", own_pdf)):
        with tempfile.TemporaryDirectory() as folder:
            copy = Path(folder, source.name)
            shutil.copy(source, copy)
            file, numbers = image(run(copy, kernel))
        images.append(numbers)
        if out := os.environ.get("WEAVON_TEX_RESULTS"):
            Path(out, f"{source.stem}.{kind}.ppm").write_bytes(file)
    theirs, own = images
    if source.stem == PATTERNS:
        pairs = list(zip(amounts(theirs), amounts(own)))
        largest = max(abs(one / two - 1) for one, two in pairs)
        is_same = largest <= ALLOWED_AMOUNT
        result = f"{largest:.4f} of the amount of a color"
    else:
        marked = sum(1 for number in theirs if number != 255) or 1
        different = sum(1 for one, two in zip(theirs, own) if abs(one - two) > CLEAR)
        is_same = len(theirs) == len(own) and different <= ALLOWED * marked
        result = f"{different} of {marked} numbers of the drawing"
    print(f"{source.name}: {'same' if is_same else 'different'}, {result}", flush=True)
    return is_same


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    sources = [Path(name).resolve() for name in sys.argv[1:]]
    with tempfile.TemporaryDirectory() as made, ThreadPoolExecutor(6) as pool:
        kernel_format = Path(made, "latex.format")
        run_own(made, "--dump", kernel_format, find("latex.ltx"))
        results = list(pool.map(lambda source: compare(source, kernel_format), sources))
    print(f"{sum(results)} of {len(results)} drawings are the same")
    sys.exit(0 if all(results) else 1)
