#!/usr/bin/env python3
"""Compares the pages of LaTeX documents with the DVI output of `latex`.

    tools/latex.py FILE.tex...

The program `kpsewhich` of a TeX Live installation has to be in the PATH, and
the example `tex` has to be a release build. Set `WEAVON_TEX_EXAMPLE` to its
path. It loads a format that this tool makes one time from `latex.ini`, as TeX
Live does. Both programs run one time in a copy of the folder of the document.
`WEAVON_TEX_STUBS` can name a folder with a stand-in for each package that the
installation does not have. `WEAVON_TEX_SHIMS` can name a folder with packages
that only the example uses, so a shim runs against the original package. Both
programs read the packages and the fonts of the tree that `TEXMFHOME` names.
`WEAVON_TEX_RESULTS` can name a folder for the positions and the problems.

In a document with CJK characters, the tool compares only the horizontal
positions. The shim `CJK.sty` gives one height to all these characters. In a
document with the fonts of xypic, the tool compares only the characters of the
other fonts, in each order and with a tolerance. The shim `xy.sty` draws lines
in place of the characters and the rules of xypic.

The tool also compares the problems of both runs. A problem has the name of a
file and a line. Both runs have the same date and time.
"""

import math
import operator
import os
import re
import shutil
import subprocess
import sys
import tempfile
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from dvi import pages

# The lines of xypic have a width of 0.4pt.
THIN = 26_214
TOLERANCE = 6_554
# A problem of `latex -file-line-error`, which writes the folder of each file.
PROBLEM = re.compile(r"(?m)^\.?/(?:.*/)?([^/:\n]+?)(?:\.tex)?:(\d+): ")
# A problem of the example. `latex` leaves the specials to a driver, and it gives
# only a note about a group with no end.
OWN_PROBLEM = re.compile(
    r"(?m)^(?:.*/)?([^/:\n]+?)(?:\.tex)?:(\d+): (?!Incorrect .special|The input ended in a group)"
)
SAME_TIME = {"SOURCE_DATE_EPOCH": "1700000000", "FORCE_SOURCE_DATE": "1"}


def find(name):
    done = subprocess.run(["kpsewhich", name], capture_output=True, text=True, check=False)
    return Path(done.stdout.strip())


def folder_of(variable):
    folder = os.environ.get(variable)
    return [folder] if folder else []


def run_own(folder, *arguments):
    dist = find("latex.ltx").parents[3]
    own = [*folder_of("WEAVON_TEX_SHIMS"), *folder_of("WEAVON_TEX_STUBS")]
    roots = [*folder_of("TEXMFHOME"), dist]
    kinds = [Path(root, kind) for root in roots for kind in ("tex", "fonts/tfm")]
    trees = [*own, dist.parent / "texmf-var" / "tex", *kinds]
    options = [option for tree in trees for option in ("--texmf", tree)]
    done = subprocess.run(
        [os.environ["WEAVON_TEX_EXAMPLE"], "--quiet", *options, *arguments],
        cwd=folder,
        env=os.environ | SAME_TIME,
        capture_output=True,
        text=True,
        errors="replace",
        check=False,
    )
    return done.stderr.splitlines()


def own_pages(source, folder, kernel):
    result = Path(folder, "own.txt")
    lines = run_own(source.parent, "--load", kernel, "--pages", result, source)
    return result.read_text(encoding="latin-1"), "\n".join(lines[1:])


def latex_pages(source, _folder, _kernel):
    inputs = ":".join([".", *folder_of("WEAVON_TEX_STUBS"), ""])
    done = subprocess.run(
        ["latex", "-interaction=nonstopmode", "-file-line-error", source.name],
        cwd=source.parent,
        env=os.environ | SAME_TIME | {"TEXINPUTS": inputs, "max_print_line": "10000"},
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=False,
    )
    log = done.stdout.decode("latin-1")
    result = source.with_suffix(".dvi")
    if not result.exists():
        return "", log
    text = "".join(pages(result.read_bytes(), lambda name: find(f"{name}.tfm").read_bytes()))
    return text, log


def characters(text):
    places = defaultdict(list)
    for line in text.splitlines():
        words = line.split()
        if words[1] == "rule":
            if min(int(words[3]), int(words[4])) > THIN:
                places["rule", *words[3:]].append((int(words[2]), int(words[0])))
        elif words[1] != "special" and not words[1].startswith("xy"):
            for character in words[3:]:
                code, x = character.split("@")
                places[words[1], words[2], code].append((int(x), int(words[0])))
    return places


def is_near(theirs, own):
    theirs, own = (characters(text.partition("\n")[2]) for text in (theirs, own))
    if theirs.keys() != own.keys():
        return False
    for name, places in theirs.items():
        others = own[name]
        if len(places) != len(others):
            return False
        for place in places:
            nearest = min(others, key=lambda other: math.dist(place, other))
            if math.dist(place, nearest) > TOLERANCE:
                return False
            others.remove(nearest)
    return True


def page_list(text):
    if " unicode " in text:
        text = re.sub(r"(?m)^-?\d+ (?:(rule \S+ \S+) \S+)?", r"\1", text)
    return text.split("page [")[1:]


def compare(source, kernel):
    texts = []
    for run in (latex_pages, own_pages):
        with tempfile.TemporaryDirectory() as folder:
            shutil.copytree(source.parent, folder, dirs_exist_ok=True)
            texts.append(run(Path(folder, source.name), folder, kernel))
    (theirs, log), (own, problems) = texts
    places, own_places = PROBLEM.findall(log), OWN_PROBLEM.findall(problems)
    is_equal = is_near if re.search(r"(?m)^-?\d+ xy", theirs) else operator.eq
    pairs = list(zip(page_list(theirs), page_list(own)))
    same = sum(is_equal(page, other) for page, other in pairs)
    is_same = same == len(page_list(theirs)) == len(page_list(own))
    print(
        f"{source.parent.name}/{source.name}: {'same' if is_same else 'different'}, "
        f"{same} of {len(page_list(theirs))} pages same, {len(page_list(own))} own pages, "
        f"{'the same' if places == own_places else 'different'} problems, "
        f"{len(places)} and {len(own_places)}, "
        f"{problems.splitlines()[-1].split(': ')[-1] if problems else ''}",
        flush=True,
    )
    out = os.environ.get("WEAVON_TEX_RESULTS")
    if out:
        for kind, text in (("latex", theirs), ("own", own), ("log", log), ("problems", problems)):
            name = f"{source.parent.name}-{source.stem}.{kind}"
            Path(out, name).write_text(text, encoding="latin-1", errors="replace")
    return is_same


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    sources = [Path(name).resolve() for name in sys.argv[1:]]
    with tempfile.TemporaryDirectory() as made, ThreadPoolExecutor(6) as pool:
        kernel_format = Path(made, "latex.format")
        run_own(made, "--dump", kernel_format, find("latex.ini"))
        results = list(pool.map(lambda source: compare(source, kernel_format), sources))
    print(f"{sum(results)} of {len(results)} documents are the same")
    sys.exit(0 if all(results) else 1)
