#!/usr/bin/env python3
"""Measures the native PDF writer on a book of about 500 pages.

`make` writes the Markdown source of the book. The same arguments always give
the same bytes. The word list and the text are part of this file, so the book
needs no other source.

`run` converts the book with each program in turn, in blocks that alternate the
programs. It checks that each run of one program gives the same PDF bytes, and
prints the median and the range of the wall time, the processor time, the
instruction count, and the peak memory. The instruction count needs the
`/usr/bin/time -l` command of macOS.

Usage:
    python3 tools/bench/long_pdf.py make --out book.md
    python3 tools/bench/long_pdf.py run --input book.md --weavon BASE --weavon HEAD --runs 7
"""

from __future__ import annotations

import argparse
import bisect
import dataclasses
import hashlib
import json
import os
import pathlib
import random
import re
import statistics
import subprocess
import sys
import tempfile
import time

CHAPTERS = 35
SEED = 500
SOURCE_DATE_EPOCH = "1700000000"

MODES: dict[str, list[str]] = {
    "plain": [],
    "toc": ["--toc"],
    "pdfa-2u": ["--pdf-standard=pdfa-2u"],
    "pdfua-1": ["--pdf-standard=pdfua-1"],
    "no-standard": ["--pdf-standard=none"],
}

SHORT_WORDS = """
the of and a to in is that it for on with as at by from this each one can not or
when then an are be has its two if so no all may more than must
""".split()

STEMS = """
station valve pump water level sensor circuit network channel record window
signal engine turbine reservoir pressure current storage distribution operator
maintenance inspection schedule control temperature measure calibrate connect
transfer collect report explain deliver protect supply support prepare compare
describe determine develop establish examine identify improve indicate install
introduce maintain manage observe operate organise produce provide reduce remove
replace require select separate transport regulate document paragraph section
chapter figure number value method result system process material structure
surface foundation bridge harbour river mountain valley forest village market
library museum railway journey traveller merchant captain engineer teacher
student doctor farmer builder painter writer reader printer language grammar
sentence history science nature season weather morning evening summer winter
silver copper timber concrete limestone granite cotton paper colour shadow
""".split()

SUFFIXES = ("", "", "", "s", "ed", "ing", "er", "ment", "al", "able")


def vocabulary(rng: random.Random) -> list[str]:
    """Returns the words of the book, with the most frequent words first."""
    forms = sorted({stem + suffix for stem in STEMS for suffix in SUFFIXES})
    order = sorted(forms, key=lambda form: (rng.random(), form))
    return SHORT_WORDS + order


class Text:
    """Makes sentences from a word list with a falling frequency."""

    def __init__(self, seed: int) -> None:
        self.rng = random.Random(seed)
        self.words = vocabulary(self.rng)
        total = 0.0
        self.weights = []
        for rank in range(len(self.words)):
            total += 1.0 / (rank + 3)
            self.weights.append(total)

    def between(self, low: int, high: int) -> int:
        return low + int(self.rng.random() * (high - low + 1))

    def word(self) -> str:
        return self.words[bisect.bisect(self.weights, self.rng.random() * self.weights[-1])]

    def phrase(self, count: int) -> str:
        return " ".join(self.word() for _ in range(count))

    def sentence(self) -> str:
        words = [self.word() for _ in range(self.between(7, 22))]
        words[0] = words[0].capitalize()
        chance = self.rng.random()
        place = self.between(1, len(words) - 2)
        if chance < 0.06:
            words[place] = f"**{words[place]}**"
        elif chance < 0.14:
            words[place] = f"*{words[place]}*"
        elif chance < 0.18:
            words[place] = f"`{words[place]}_{self.between(1, 99)}`"
        elif chance < 0.20:
            words[place] = f"[{words[place]}](https://example.com/{words[place]})"
        elif chance < 0.40:
            words[place] += ","
        return " ".join(words) + "."

    def paragraph(self) -> str:
        return " ".join(self.sentence() for _ in range(self.between(3, 9)))


def extra_block(text: Text) -> str:
    """Returns a list, a quotation, a table, or a code block."""
    kind = text.between(0, 4)
    if kind == 0:
        return "\n".join(f"- {text.sentence()}" for _ in range(text.between(3, 6)))
    if kind == 1:
        count = text.between(3, 6)
        return "\n".join(f"{index}. {text.sentence()}" for index in range(1, count + 1))
    if kind == 2:
        return f"> {text.paragraph()}"
    if kind == 3:
        rows = ["| Item | Part | Quantity |", "|:-----|:-----|---------:|"]
        rows += [
            f"| {text.phrase(2)} | {text.word()} | {text.between(1, 999)} |"
            for _ in range(text.between(3, 7))
        ]
        return "\n".join(rows)
    lines = [f"    {text.word()} = {text.word()}({text.between(1, 999)})" for _ in range(5)]
    return "\n".join(lines)


def book(chapters: int = CHAPTERS, seed: int = SEED) -> str:
    """Returns the Markdown source of the book."""
    text = Text(seed)
    parts = ["---\ntitle: The long book\nlang: en\n---"]
    for chapter in range(1, chapters + 1):
        parts.append(f"# Chapter {chapter}: {text.phrase(3)}")
        for section in range(1, 7):
            parts.append(f"## Section {chapter}.{section} {text.phrase(3)}")
            for _ in range(text.between(9, 13)):
                parts.append(text.paragraph())
                if text.rng.random() < 0.12:
                    parts.append(extra_block(text))
    return "\n\n".join(parts) + "\n"


@dataclasses.dataclass(frozen=True)
class Sample:
    """The cost of one conversion."""

    wall_ms: float
    cpu_ms: float
    instructions: int
    peak_kib: int
    digest: str
    size: int


TIME_FIELDS = {
    "instructions": re.compile(r"(\d+)\s+instructions retired"),
    "peak": re.compile(r"(\d+)\s+maximum resident set size"),
    "user": re.compile(r"([\d.]+) user"),
    "sys": re.compile(r"([\d.]+) sys"),
}


def time_report(report: str) -> dict[str, float]:
    """Returns the values of a `/usr/bin/time -l` report."""
    values = {}
    for name, pattern in TIME_FIELDS.items():
        match = pattern.search(report)
        if match is None:
            raise ValueError(f"the time report has no {name}: {report!r}")
        values[name] = float(match.group(1))
    return values


def convert(program: str, source: pathlib.Path, options: list[str], out: pathlib.Path) -> Sample:
    """Converts `source` one time and returns the cost. A failure is an error."""
    environment = {**os.environ, "SOURCE_DATE_EPOCH": SOURCE_DATE_EPOCH}
    command = [program, str(source), "-o", str(out), *options]
    report = out.with_suffix(".time")
    before = os.times()
    start = time.perf_counter()
    subprocess.run(
        ["/usr/bin/time", "-l", "-o", str(report), *command],
        check=True,
        env=environment,
    )
    wall = time.perf_counter() - start
    after = os.times()
    values = time_report(report.read_text())
    data = out.read_bytes()
    if not data.startswith(b"%PDF-") or not data.rstrip().endswith(b"%%EOF"):
        raise ValueError(f"{program} did not write a complete PDF file")
    cpu = (
        after.children_user - before.children_user + after.children_system - before.children_system
    )
    return Sample(
        wall_ms=wall * 1000,
        cpu_ms=cpu * 1000,
        instructions=int(values["instructions"]),
        peak_kib=int(values["peak"]) // 1024,
        digest=hashlib.sha256(data).hexdigest(),
        size=len(data),
    )


def summary(samples: list[Sample]) -> dict[str, object]:
    """Returns the median and the range of each cost of one program."""
    digests = {sample.digest for sample in samples}
    if len(digests) != 1:
        raise ValueError(f"the runs of one program gave {len(digests)} different files")
    result: dict[str, object] = {"runs": len(samples), "sha256": digests.pop()}
    result["bytes"] = samples[0].size
    for field in ("wall_ms", "cpu_ms", "instructions", "peak_kib"):
        values = [getattr(sample, field) for sample in samples]
        result[field] = {
            "median": statistics.median(values),
            "min": min(values),
            "max": max(values),
        }
    return result


def measure(programs: list[str], source: pathlib.Path, mode: str, runs: int) -> dict[str, object]:
    """Runs each program `runs` times, one after the other in each block."""
    samples: dict[str, list[Sample]] = {program: [] for program in programs}
    with tempfile.TemporaryDirectory() as folder:
        out = pathlib.Path(folder) / "book.pdf"
        for block in range(runs):
            order = programs if block % 2 == 0 else programs[::-1]
            for program in order:
                samples[program].append(convert(program, source, MODES[mode], out))
    return {program: summary(values) for program, values in samples.items()}


def print_table(mode: str, results: dict[str, dict]) -> None:
    for program, result in results.items():
        wall, cpu = result["wall_ms"], result["cpu_ms"]
        print(
            f"{mode:12} wall {wall['median']:8.1f} ms ({wall['min']:.1f} to {wall['max']:.1f})"
            f"  cpu {cpu['median']:8.1f} ms"
            f"  instructions {result['instructions']['median'] / 1e9:7.3f} G"
            f"  peak {result['peak_kib']['median'] / 1024:6.1f} MiB"
            f"  size {result['bytes']}  {program}"
        )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    make = commands.add_parser("make", help="write the Markdown source of the book")
    make.add_argument("--out", type=pathlib.Path, required=True)
    make.add_argument("--chapters", type=int, default=CHAPTERS)
    run = commands.add_parser("run", help="measure one or more programs")
    run.add_argument("--input", type=pathlib.Path, required=True)
    run.add_argument("--weavon", action="append", required=True)
    run.add_argument("--runs", type=int, default=5)
    run.add_argument("--mode", action="append", choices=sorted(MODES))
    run.add_argument("--json", type=pathlib.Path)
    arguments = parser.parse_args(argv)
    if arguments.command == "make":
        arguments.out.write_text(book(arguments.chapters), encoding="utf-8")
        return 0
    print(f"load average {os.getloadavg()[0]:.1f}, {os.cpu_count()} processors")
    results = {}
    for mode in arguments.mode or list(MODES):
        results[mode] = measure(arguments.weavon, arguments.input, mode, arguments.runs)
        print_table(mode, results[mode])
    if arguments.json:
        arguments.json.write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
