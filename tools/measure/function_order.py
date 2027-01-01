#!/usr/bin/env python3
"""Records `function_order.txt`, which puts the functions of a conversion next to each other in the program.

    CARGO_PROFILE_DIST_STRIP=false python3 -B tools/measure/dist_build.py build --target aarch64-apple-darwin
    python3 -B tools/measure/function_order.py PROGRAM

samply samples PROGRAM, a `dist` program with symbols, while it converts an
empty document and each input of the speed suite. The functions of the empty
document are first, because each conversion runs them. `lazy_link.py` reads the
list and skips a name that the program does not have, so an old list only makes
the program slower.

Cargo does not link again when only the list changes. Run
`touch crates/weavon-cli/src/main.rs` before the next build.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import tempfile
from bisect import bisect_right
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/bench"))

import lazy_link  # noqa: E402
import speed_profile  # noqa: E402
import suite  # noqa: E402

RATE = 8000
START_RUNS, CONVERSION_RUNS = 4000, 200
MODES = (["--compat=pandoc"], [])


def function_samples(profile: dict, program: str, starts: list[int]) -> Counter[int]:
    """The number of samples with each function of `program` on the stack. `starts` are its sorted function addresses."""
    counts: Counter[int] = Counter()
    for thread in profile["threads"]:
        frames, functions, libraries = thread["frameTable"], thread["funcTable"], thread["resourceTable"]["lib"]
        owners = []
        for function, address in zip(frames["func"], frames["address"]):
            resource = functions["resource"][function]
            inside = resource >= 0 and address >= 0 and profile["libs"][libraries[resource]]["debugName"] == program
            owners.append(starts[bisect_right(starts, lazy_link.TEXT_START + address) - 1] if inside else None)
        stacks = thread["stackTable"]
        for stack in thread["samples"]["stack"]:
            on_stack = set()
            while stack is not None:
                on_stack.add(owners[stacks["frame"][stack]])
                stack = stacks["prefix"][stack]
            counts.update(on_stack - {None})
    return counts


def record(samply: str, program: Path) -> list[str]:
    symbols = lazy_link.code_symbols(program)
    starts = list(symbols)
    conversions = [("-f", "markdown", "-t", "html", "/dev/null")]
    conversions += [(*workload["args"], str(ROOT / workload["input"])) for workload in suite.CONVERSION_WORKLOADS]
    order: dict[int, None] = {}
    with tempfile.TemporaryDirectory(prefix="weavon-order-") as folder:
        profile, output = Path(folder) / "profile.json.gz", str(Path(folder) / "output")
        for conversion in conversions:
            runs = CONVERSION_RUNS if order else START_RUNS
            counts: Counter[int] = Counter()
            for mode in MODES:
                command = [str(program), *mode, *conversion, "-o", output]
                subprocess.run(
                    speed_profile.samply_argv(Path(samply), profile, RATE, runs, command),
                    check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                )
                counts += function_samples(speed_profile.load_json(profile), program.name, starts)
            order |= dict.fromkeys(function for function, _ in counts.most_common() if function not in order)
    names = (symbols[function][0] for function in order)
    return list(dict.fromkeys(lazy_link.stable_name(name) for name in names if not name.startswith("_OUTLINED_")))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("program", type=Path, help="a dist program with symbols")
    parser.add_argument("--samply", default="samply", help="the samply program")
    args = parser.parse_args()
    names = record(args.samply, args.program.resolve())
    lazy_link.ORDER.write_text("".join(f"{name}\n" for name in names), encoding="utf-8")
    print(f"{lazy_link.ORDER.relative_to(ROOT)}: {len(names)} functions")
    return 0


if __name__ == "__main__":
    sys.exit(main())
