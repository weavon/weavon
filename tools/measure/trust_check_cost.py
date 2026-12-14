#!/usr/bin/env python3
"""Measure the cost of the owner check of `weavon trust` on Windows.

Usage: trust_check_cost.py WEAVON [PROGRAMS] [RUNS]

The check of each program reads the owner and the access list of each entry
of its path through one Windows PowerShell session for each run of Weavon.
The tool prints four medians of RUNS runs:

- the start of Windows PowerShell, which limits a design with one start for
  each check;
- `weavon trust` on a project with PROGRAMS programs;
- `weavon trust` on the same project with no program;
- `weavon trust` with no program in an environment with only `PATH` and the
  trust folder.

The difference of the second and third, divided by PROGRAMS, is the cost of
one check. The tool asserts nothing about a time.
"""

from __future__ import annotations

import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def median_seconds(argv: list[str], runs: int, cwd: Path, env: dict[str, str]) -> float:
    times = []
    for _ in range(runs):
        start = time.perf_counter()
        proc = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, text=True)
        times.append(time.perf_counter() - start)
        if proc.returncode != 0:
            raise SystemExit(f"{' '.join(argv)} failed ({proc.returncode}): {proc.stderr.strip()}")
    return statistics.median(times)


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    weavon = str(Path(sys.argv[1]).resolve())
    programs = int(sys.argv[2]) if len(sys.argv) > 2 else 8
    runs = int(sys.argv[3]) if len(sys.argv) > 3 else 5
    powershell = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    with tempfile.TemporaryDirectory(prefix="weavon-trust-cost-") as folder:
        root = Path(folder)
        env = {**os.environ, "LOCALAPPDATA": str(root / "state"), "XDG_STATE_HOME": str(root / "state")}
        cleared = {name: env[name] for name in ("PATH", "LOCALAPPDATA", "XDG_STATE_HOME")}
        projects = {}
        for name, count in (("with", programs), ("without", 0)):
            project = root / name
            (project / "bin").mkdir(parents=True)
            filters = [f"bin/filter{index}.exe" for index in range(count)]
            for path in filters:
                (project / path).write_text("not run\n", encoding="utf-8")
            (project / "weavon.yaml").write_text(f"filters: [{', '.join(filters)}]\nto: plain\n", encoding="utf-8")
            projects[name] = project
        start = median_seconds([str(powershell), "-NoProfile", "-NonInteractive", "-Command", "exit"], runs, root, env)
        with_programs = median_seconds([weavon, "trust"], runs, projects["with"], env)
        without = median_seconds([weavon, "trust"], runs, projects["without"], env)
        without_cleared = median_seconds([weavon, "trust"], runs, projects["without"], cleared)
    print(f"Windows PowerShell start: median {start * 1000:.0f} ms of {runs} runs")
    print(f"weavon trust, {programs} programs: median {with_programs * 1000:.0f} ms")
    print(f"weavon trust, no program: median {without * 1000:.0f} ms")
    print(f"weavon trust, no program, only PATH and the trust folder set: median {without_cleared * 1000:.0f} ms")
    print(f"one check, with one session start for the run: {(with_programs - without) * 1000 / programs:.0f} ms")
    return 0


if __name__ == "__main__":
    sys.exit(main())
