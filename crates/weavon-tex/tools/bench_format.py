#!/usr/bin/env python3
"""Measures the time that a format saves for a LaTeX document.

    tools/bench_format.py [ROUNDS]

Each round starts the example `tex` two times: first with `latex.ltx` and a
short document, and then with a saved format and the same document. So a change
of the load of the machine has the same effect on both. The pages of both have
to be equal in each round. The output has the median and the range of the time
of the clock and of the processor for each process. They also have the time that
the engine needs to start, with the kernel or with the format, and the time of
the document.

The program `kpsewhich` has to be in the PATH, and the example `tex` has to be
a release build. Set `WEAVON_TEX_EXAMPLE` to its path.
"""

import os
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from latex import find, run_own

UNITS = {"s": 1_000, "ms": 1, "µs": 0.001}
DOCUMENT = r"""\documentclass{article}
\begin{document}
\section{One}The text has a formula $x^2$, and the page has a number.
\end{document}
"""


def run(folder, trees, *arguments):
    pages = Path(folder, "pages.txt")
    command = [os.environ["WEAVON_TEX_EXAMPLE"], "--quiet", *trees, "--pages", pages, *arguments]
    start = time.perf_counter()
    child = subprocess.Popen(command, cwd=folder, stderr=subprocess.PIPE, text=True)
    lines = child.stderr.read().splitlines()
    _, status, usage = os.wait4(child.pid, 0)
    clock = time.perf_counter() - start
    child.returncode = os.waitstatus_to_exitcode(status)
    if child.returncode or not lines[-1].endswith("complete"):
        sys.exit("\n".join(lines))
    text = pages.read_text()
    assert "page [" in text
    return text, lines, 1_000 * clock, 1_000 * (usage.ru_utime + usage.ru_stime)


def time_in(line):
    number, unit = re.search(r"([\d.]+)(ms|µs|s),", line).groups()
    return float(number) * UNITS[unit]


def show(name, values):
    print(
        f"{name:40} {statistics.median(values):9.1f} ms, "
        f"{min(values):.1f} to {max(values):.1f} ms"
    )


def main():
    rounds = int(sys.argv[1]) if len(sys.argv) > 1 else 7
    kernel = find("latex.ltx")
    dist = kernel.parents[3]
    folders = [dist.parent / "texmf-var" / "tex", dist / "tex", dist / "fonts" / "tfm"]
    trees = [option for folder in folders for option in ("--texmf", folder)]
    times = {}
    with tempfile.TemporaryDirectory() as folder:
        document, saved = Path(folder, "document.tex"), Path(folder, "latex.format")
        document.write_text(DOCUMENT)
        print(run_own(folder, "--dump", saved, kernel)[-1])
        for _ in range(rounds):
            pages = []
            for name, start in (("kernel", [kernel]), ("format", ["--load", saved])):
                text, lines, clock, processor = run(folder, trees, *start, document)
                pages.append(text)
                for part, value in (
                    ("start, in the engine", time_in(lines[0])),
                    ("document, in the engine", time_in(lines[1])),
                    ("processor, process", processor),
                    ("clock, process", clock),
                ):
                    times.setdefault(f"{name}, {part}", []).append(value)
            assert pages[0] == pages[1], "the pages are different"
    print(f"{rounds} rounds, the median and the range")
    for name, values in times.items():
        show(name, values)


if __name__ == "__main__":
    main()
