#!/usr/bin/env python3
"""Compares the pages of LaTeX documents with the DVI output of `latex`.

    tools/latex.py FILE.tex...

The program `kpsewhich` of a TeX Live installation has to be in the PATH, and
the example `tex` has to be a release build. Set `WEAVON_TEX_EXAMPLE` to its
path. It loads a format that this tool makes one time from the LaTeX kernel.
Both programs run one time in a copy of the folder of the document.
`WEAVON_TEX_STUBS` can name a folder with a stand-in for each package that the
installation does not have. `WEAVON_TEX_RESULTS` can name a folder for the
positions and the problems.
"""

import os
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from dvi import pages


def find(name):
    done = subprocess.run(["kpsewhich", name], capture_output=True, text=True, check=False)
    return Path(done.stdout.strip())


def stubs():
    folder = os.environ.get("WEAVON_TEX_STUBS")
    return [folder] if folder else []


def run_own(folder, *arguments):
    dist = find("latex.ltx").parents[3]
    trees = [*stubs(), dist.parent / "texmf-var" / "tex", dist / "tex", dist / "fonts" / "tfm"]
    options = [option for tree in trees for option in ("--texmf", tree)]
    done = subprocess.run(
        [os.environ["WEAVON_TEX_EXAMPLE"], "--quiet", *options, *arguments],
        cwd=folder,
        capture_output=True,
        text=True,
        errors="replace",
        check=False,
    )
    return done.stderr.splitlines()


def own_pages(source, folder, kernel):
    result = Path(folder, "own.txt")
    lines = run_own(source.parent, "--load", kernel, "--pages", result, source)
    return result.read_text(encoding="latin-1"), lines[1:]


def latex_pages(source, _folder, _kernel):
    done = subprocess.run(
        ["latex", "-interaction=nonstopmode", source.name],
        cwd=source.parent,
        env=dict(os.environ, TEXINPUTS=":".join([".", *stubs(), ""]), max_print_line="10000"),
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=False,
    )
    log = done.stdout.decode("latin-1").splitlines()
    result = source.with_suffix(".dvi")
    if not result.exists():
        return "", log
    text = "".join(pages(result.read_bytes(), lambda name: find(f"{name}.tfm").read_bytes()))
    return text, [line for line in log if line.startswith("! ")]


def page_list(text):
    return text.split("page [")[1:]


def compare(source, kernel):
    texts = []
    for run in (latex_pages, own_pages):
        with tempfile.TemporaryDirectory() as folder:
            shutil.copytree(source.parent, folder, dirs_exist_ok=True)
            texts.append(run(Path(folder, source.name), folder, kernel))
    (theirs, errors), (own, problems) = texts
    pairs = list(zip(page_list(theirs), page_list(own)))
    same = sum(page == other for page, other in pairs)
    is_same = theirs == own
    print(
        f"{source.parent.name}/{source.name}: {'same' if is_same else 'different'}, "
        f"{same} of {len(page_list(theirs))} pages same, {len(page_list(own))} own pages, "
        f"{len(errors)} errors, {len(problems) - 1} problems, "
        f"{problems[-1].split(': ')[-1] if problems else ''}",
        flush=True,
    )
    out = os.environ.get("WEAVON_TEX_RESULTS")
    if out:
        for kind, text in (("latex", theirs), ("own", own), ("problems", "\n".join(problems))):
            name = f"{source.parent.name}-{source.stem}.{kind}"
            Path(out, name).write_text(text, encoding="latin-1", errors="replace")
    return is_same


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    sources = [Path(name).resolve() for name in sys.argv[1:]]
    with tempfile.TemporaryDirectory() as made, ThreadPoolExecutor(6) as pool:
        kernel_format = Path(made, "latex.format")
        run_own(made, "--dump", kernel_format, find("latex.ltx"))
        results = list(pool.map(lambda source: compare(source, kernel_format), sources))
    print(f"{sum(results)} of {len(results)} documents are the same")
    sys.exit(0 if all(results) else 1)
