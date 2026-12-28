#!/usr/bin/env python3
"""Compares Weavon with one or more Pandoc versions on each format, on large documents and on first use.

    breadth.py run --weavon BIN --pandoc BIN [--pandoc BIN ...] --out FILE
                   [--suite start,first-use,matrix,book,large,pdf] [--only REGEX]
                   [--runs N] [--timeout SECONDS] [--work DIR] [--pdf-engine BIN ...]
    breadth.py show FILE     print the ranked tables of a result as Markdown
    breadth.py check FILE    exit with 1 when the result breaks a limit

The suites are these.

- start: `--version` against an empty C program, and an empty document.
- first-use: a small document with one construct, against the same document without it.
- matrix: each reader to JSON and each writer from JSON, for each format except `pdf` that all Pandoc versions list.
- book: one text of 830 sections in each input format.
- large: a text of LARGE_SCALE sections in each input format, about twelve times the book.
- pdf: a book of 500 pages with the PDF engine of Weavon in native mode, and Pandoc with each `--pdf-engine`.

All tools run in turn in each round, and the first round does not count. The
ratio of a row is Pandoc divided by Weavon. The tool calculates it from the
median CPU time and from the median instruction count, and the smaller value
counts. Only macOS gives instruction counts. The count does not depend on the
load of the machine, but the CPU time does.

The result file holds the samples. `show` and `check` calculate each summary
from the samples. `check` prints each failure of Weavon, each row where Pandoc
is faster, each first use that adds too many instructions, and each format
whose cost grows faster than its text.
"""

from __future__ import annotations

import argparse
import dataclasses
import datetime
import hashlib
import json
import math
import os
import pathlib
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import zipfile
from collections.abc import Iterable, Iterator

BENCH_DIR = pathlib.Path(__file__).resolve().parent
ROOT = BENCH_DIR.parents[1]
sys.path[:0] = [str(BENCH_DIR), str(ROOT / "tools")]
import breadth_inputs  # noqa: E402
import oracle  # noqa: E402
import pdf_engines  # noqa: E402
import run as bench_run  # noqa: E402
import speed_probe  # noqa: E402
import suite as bench_suite  # noqa: E402
from breadth_inputs import Job  # noqa: E402

KIND = "weavon-breadth-result"
SCHEMA_VERSION = 1
WEAVON = "weavon"
EMPTY = "empty-program"
PANDOC_HEAP = "-M20g"

FASTER_THAN_WEAVON = 1.0
NO_SPEED_CLAIM = 2.0
FIND_THE_LIMITER = 5.0
FIRST_USE_LIMIT = 1_000_000
GROWTH_LIMIT = 1.10
GROWTH_VISIBLE = 1.5
SIZE_DIFFERENCE = 0.10
CPU_RESOLUTION_MS = 1000 * bench_run.CPU_RESOLUTION

EPUB_TEXT = re.compile(r"EPUB/text/ch\d+\.xhtml$")
CONTENT_PARTS = {
    "chunkedhtml": re.compile(r".*\.html$"),
    "docx": re.compile(r"word/(document|footnotes)\.xml$"),
    "odt": re.compile(r"content\.xml$"),
    "pptx": re.compile(r"ppt/slides/slide\d+\.xml$"),
    "epub": EPUB_TEXT,
    "epub2": EPUB_TEXT,
    "epub3": EPUB_TEXT,
}


class BreadthError(RuntimeError):
    pass


class ContentError(BreadthError):
    pass


@dataclasses.dataclass(frozen=True)
class Tool:
    key: str
    path: pathlib.Path
    flags: tuple[str, ...] = ()
    heap: str = ""

    def env(self) -> dict[str, str]:
        """In compat mode, Weavon converts in a second process when GHCRTS is set, and the counter does not see it."""
        env = bench_suite.clean_env() | {"SOURCE_DATE_EPOCH": breadth_inputs.INPUT_DATE}
        return env | {"GHCRTS": self.heap} if self.heap else env


def pandoc_tool(path: pathlib.Path) -> Tool:
    line = pdf_engines.version_line(path)
    if not line.startswith("pandoc ") or pdf_engines.is_weavon_binary(path):
        raise BreadthError(f"{path} reports {line!r}, which is not a Pandoc version")
    return Tool(line.replace(" ", "-", 1), path, heap=PANDOC_HEAP)


def formats(tool: Tool, direction: str) -> list[str]:
    done = subprocess.run([str(tool.path), f"--list-{direction}-formats"], capture_output=True, text=True, env=tool.env(), check=True)
    return done.stdout.split()


def shared_formats(tools: Iterable[Tool], direction: str) -> list[str]:
    lists = [formats(tool, direction) for tool in tools]
    return [name for name in lists[0] if all(name in other for other in lists[1:])]


def content(path: pathlib.Path, output_format: str) -> bytes:
    """The part of an output that shows if two tools did the same work.

    The styles and the metadata of a ZIP document are different on purpose, so only its text parts count.
    """
    try:
        if parts := CONTENT_PARTS.get(output_format):
            with zipfile.ZipFile(path) as archive:
                texts = [archive.read(name) for name in sorted(archive.namelist()) if parts.match(name)]
            if not texts:
                raise zipfile.BadZipFile("no text part")
            return b"\0".join(texts)
        if output_format == "json":
            tree = json.loads(path.read_bytes())
            return json.dumps([tree["pandoc-api-version"], tree["meta"], tree["blocks"]], sort_keys=True).encode()
        return path.read_bytes()
    except (zipfile.BadZipFile, ValueError, LookupError, TypeError) as error:
        raise ContentError(f"the output is not a valid {output_format} file: {error}") from error


def output_fingerprint(path: pathlib.Path, output_format: str) -> tuple[int, str, int | None]:
    data = content(path, output_format)
    pages = pdf_engines.count_pdf_pages(data) if path.suffix == ".pdf" else None
    return path.stat().st_size, hashlib.sha256(data).hexdigest(), pages


@dataclasses.dataclass
class Record:
    instructions: list[int] = dataclasses.field(default_factory=list)
    cpu_ms: list[float] = dataclasses.field(default_factory=list)
    wall_ms: list[float] = dataclasses.field(default_factory=list)
    memory_bytes: int = 0
    output_bytes: int = 0
    output_sha256: str = ""
    pages: int | None = None
    error: str = ""

    def add(self, sample: bench_run.Sample) -> None:
        if sample.instructions is not None:
            self.instructions.append(sample.instructions)
        self.cpu_ms.append(round(sample.cpu * 1000, 3))
        self.wall_ms.append(round(sample.wall * 1000, 3))
        self.memory_bytes = max(self.memory_bytes, sample.maxrss)


def argv_of(tool: Tool, job: Job, source: pathlib.Path, out: pathlib.Path) -> list[str]:
    if tool.key == EMPTY:
        return [str(tool.path)]
    if job.options == ("--version",):
        return [str(tool.path), "--version"]
    flags = () if job.native and tool.key == WEAVON else tool.flags
    return [str(tool.path), *flags, *job.options, "-o", str(out), str(source)]


def run_job(job: Job, tools: list[Tool], source: pathlib.Path, runs: int, timeout: float, scratch: pathlib.Path) -> dict[str, Record]:
    records = {tool.key: Record() for tool in tools}
    out, err = scratch / job.output, scratch / "stderr"
    output_format = job.options[job.options.index("-t") + 1] if "-t" in job.options else ""
    for turn in range(runs + 1):
        for tool in tools if turn % 2 else tools[::-1]:
            record = records[tool.key]
            if record.error:
                continue
            out.unlink(missing_ok=True)
            argv = argv_of(tool, job, source, out)
            try:
                code, sample = bench_run.run_once(argv, os.devnull, stderr_path=err, timeout=timeout, env=tool.env())
            except subprocess.TimeoutExpired:
                record.error = f"time limit of {timeout:g} s"
                continue
            if code != 0:
                record.error = f"exit code {code}: {bench_run.public_text(err.read_text(errors='replace'))[:200].strip()}"
                continue
            if "-o" in argv:
                try:
                    if not out.exists():
                        raise ContentError("no output file")
                    output = output_fingerprint(out, output_format)
                except ContentError as error:
                    record.error = f"output mismatch on run {turn}: {error}" if turn else str(error)
                    continue
                if turn == 0:
                    record.output_bytes, record.output_sha256, record.pages = output
                elif output != (record.output_bytes, record.output_sha256, record.pages):
                    record.error = f"output mismatch on run {turn}"
                    continue
            if turn:
                record.add(sample)
    return records


def tools_for(job: Job, tools: list[Tool], empty: Tool | None, engines: list[Tool]) -> list[Tool]:
    if job.weavon_only:
        return tools[:1]
    if job.suite == "pdf":
        return [tools[0], *engines]
    return [*tools, empty] if empty and job.id == "start:version" else tools


def measure(args: argparse.Namespace, tools: list[Tool], scratch: pathlib.Path, work: pathlib.Path) -> dict:
    pandocs = tools[1:]
    writer = next((p for p in pandocs if p.key == f"pandoc-{oracle.declared_number()}"), pandocs[0])
    inputs = breadth_inputs.Inputs(work, writer.path, writer.key)
    readers, writers = (shared_formats(pandocs, direction) for direction in ("input", "output"))
    jobs = [job for name in args.suite for job in breadth_inputs.SUITES[name](readers, writers) if re.search(args.only, job.id)]
    if not jobs:
        raise BreadthError(f"no job matches {args.only!r}")
    empty = None
    if any(job.id == "start:version" for job in jobs) and shutil.which(speed_probe.default_cc()):
        empty = Tool(EMPTY, scratch / "empty")
        speed_probe.build_empty_program(speed_probe.default_cc(), empty.path)
    engines = [
        dataclasses.replace(pandoc, key=f"{pandoc.key}+{engine.stem}", flags=(f"--pdf-engine={engine}",))
        for pandoc in pandocs for engine in args.pdf_engine
    ]
    machine = bench_suite.collect_machine_info()
    sources = [inputs.path(job.source) for job in jobs]
    files = {path.name: {"bytes": path.stat().st_size, "sha256": bench_run.file_sha256(path)} for path in sorted(set(sources))}
    results = []
    for number, (job, source) in enumerate(zip(jobs, sources), 1):
        records = run_job(job, tools_for(job, tools, empty, engines), source, args.runs, args.timeout, scratch)
        results.append({
            "id": job.id, "suite": job.suite, "scale": job.scale, "input": source.name, "options": list(job.options),
            "tools": {key: {k: v for k, v in dataclasses.asdict(r).items() if v not in ("", None, [])} for key, r in records.items()},
        })
        failed = " ".join(f"{key}: {r.error[:80]}" for key, r in records.items() if r.error)
        print(f"[breadth] {number}/{len(jobs)} {job.id} x{job.scale} {failed}".rstrip(), file=sys.stderr, flush=True)
    machine["load_avg_end"] = bench_suite.collect_machine_info()["load_avg_start"]
    return {
        "kind": KIND,
        "schema_version": SCHEMA_VERSION,
        "measured_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "machine": machine,
        "source": bench_suite.git_info(),
        "tools": {t.key: bench_suite.binary_tool_record(t.key, t.path) | {"flags": list(t.flags), "ghcrts": t.heap} for t in tools},
        "pdf_engines": [pdf_engines.version_line(engine) for engine in args.pdf_engine],
        "settings": {"runs": args.runs, "suites": args.suite, "only": args.only, "timeout_seconds": args.timeout},
        "inputs": files,
        "jobs": results,
    }


@dataclasses.dataclass(frozen=True)
class Row:
    id: str
    suite: str
    scale: int
    rival: str
    cpu_ms: float
    rival_cpu_ms: float
    cpu_ratio: float
    instruction_ratio: float | None
    spread: float
    output: str

    @property
    def ratio(self) -> float:
        return self.cpu_ratio if self.instruction_ratio is None else min(self.cpu_ratio, self.instruction_ratio)

    @property
    def verdict(self) -> str:
        if self.ratio < FASTER_THAN_WEAVON:
            return "Pandoc is faster"
        if self.ratio < NO_SPEED_CLAIM:
            return "no speed claim"
        return "find the limiter" if self.ratio < FIND_THE_LIMITER else ""


def spread(values: list[float]) -> float:
    return (max(values) - min(values)) / statistics.median(values) if statistics.median(values) else 0.0


def output_state(weavon: dict, other: dict) -> str:
    a, b = weavon.get("output_bytes", 0), other.get("output_bytes", 0)
    if not a or not b:
        return "no output"
    if weavon["output_sha256"] == other["output_sha256"]:
        return "equal"
    return "different" if abs(a - b) <= SIZE_DIFFERENCE * b else f"different size, {a:,} against {b:,} B"


def rows(result: dict) -> Iterator[Row]:
    for job in result["jobs"]:
        weavon = job["tools"][WEAVON]
        for rival, other in job["tools"].items():
            if rival in (WEAVON, EMPTY) or "error" in weavon or "error" in other:
                continue
            counted = weavon.get("instructions") and other.get("instructions")
            cpu, rival_cpu = statistics.median(weavon["cpu_ms"]), statistics.median(other["cpu_ms"])
            yield Row(
                job["id"], job["suite"], job["scale"], rival, cpu, rival_cpu, rival_cpu / max(cpu, CPU_RESOLUTION_MS),
                statistics.median(other["instructions"]) / statistics.median(weavon["instructions"]) if counted else None,
                max(spread(weavon["cpu_ms"]), spread(other["cpu_ms"])),
                output_state(weavon, other),
            )


def errors(result: dict) -> list[tuple[str, int, str, str]]:
    return [(job["id"], job["scale"], key, " ".join(tool["error"].split())) for job in result["jobs"] for key, tool in job["tools"].items() if "error" in tool]


def weavon_failures(result: dict) -> list[str]:
    """Weavon runs some scales alone, so the other scales tell if Pandoc can do the job."""
    rivals: dict[str, list[bool]] = {}
    for job in result["jobs"]:
        rivals.setdefault(job["id"], []).extend("error" not in t for key, t in job["tools"].items() if key not in (WEAVON, EMPTY))
    return [
        f"{name} x{scale}: {text}" for name, scale, key, text in errors(result)
        if key == WEAVON and (any(rivals[name]) or not rivals[name])
    ]


def first_use(result: dict) -> dict[str, dict[str, float]]:
    medians = {
        job["id"]: {key: statistics.median(t["instructions"]) for key, t in job["tools"].items() if t.get("instructions") and "error" not in t}
        for job in result["jobs"] if job["suite"] == "first-use"
    }
    return {
        name.removeprefix("first-use:"): {key: value - medians[f"{name}/without"][key] for key, value in tools.items() if key in medians[f"{name}/without"]}
        for name, tools in medians.items() if f"{name}/without" in medians
    }


def growth(result: dict) -> dict[str, float]:
    """The growth exponent of Weavon for each format. 1 is linear and 2 is quadratic.

    Each scale is two times the one before, and the cost is F + C * scale ** E.
    So the ratio of the two differences is 2 ** E, and the fixed cost F has no effect.
    When four times the text costs less than GROWTH_VISIBLE times as much, F hides
    the growth, and the difference of two scales is too small for an exponent.
    """
    costs: dict[str, dict[int, float]] = {}
    for job in result["jobs"]:
        samples = job["tools"][WEAVON]
        if job["suite"] == "matrix" and samples.get("instructions") and "error" not in samples:
            costs.setdefault(job["id"], {})[job["scale"]] = statistics.median(samples["instructions"])
    exponents = {}
    for name, by_scale in costs.items():
        if len(by_scale) == 3:
            small, middle, large = (by_scale[scale] for scale in sorted(by_scale))
            if middle > small and large >= GROWTH_VISIBLE * small:
                exponents[name] = math.log2((large - middle) / (middle - small))
    return exponents


def broken_limits(result: dict) -> list[str]:
    found = [f"Weavon fails: {text}" for text in weavon_failures(result)]
    found += [f"{r.id} x{r.scale}: {r.rival} is faster, ratio {r.ratio:.2f}" for r in rows(result) if r.ratio < FASTER_THAN_WEAVON]
    found += [
        f"first use of {name}: {tools[WEAVON] / 1e6:.1f}M instructions, limit {FIRST_USE_LIMIT / 1e6:.0f}M"
        for name, tools in first_use(result).items() if tools.get(WEAVON, 0) > FIRST_USE_LIMIT
    ]
    found += [f"{name}: growth exponent {value:.2f}, limit {GROWTH_LIMIT:.2f}" for name, value in growth(result).items() if value > GROWTH_LIMIT]
    return found


def table(header: Iterable[str], body: Iterable[Iterable[object]]) -> list[str]:
    names = list(header)
    lines = [f"| {' | '.join(names)} |", f"| {' | '.join('---' if i == 0 else '---:' for i in range(len(names)))} |"]
    return [*lines, *(f"| {' | '.join(str(cell) for cell in row)} |" for row in body)]


def summary_rows(found: list[Row]) -> Iterator[list[object]]:
    groups = sorted({(r.suite, r.scale, r.rival) for r in found})
    for suite, scale, rival in groups:
        group = [r for r in found if (r.suite, r.scale, r.rival) == (suite, scale, rival)]
        ratios, equal = sorted(r.ratio for r in group), [r.ratio for r in group if r.output == "equal"]
        below = [sum(ratio < limit for ratio in ratios) for limit in (FASTER_THAN_WEAVON, NO_SPEED_CLAIM, FIND_THE_LIMITER, 10.0)]
        yield [
            f"{suite} x{scale}", rival, len(ratios), f"{statistics.geometric_mean(ratios):.1f}", f"{statistics.median(ratios):.1f}",
            f"{ratios[0]:.2f}", f"{ratios[-1]:.1f}", *below, sum(ratio >= 50 for ratio in ratios),
            len(equal), f"{statistics.geometric_mean(equal):.1f}" if equal else "",
        ]


def render(result: dict) -> str:
    machine, found = result["machine"], sorted(rows(result), key=lambda r: (r.ratio, r.id, r.rival))
    tools = ", ".join(f"{key} ({t['binary_bytes']:,} B)" for key, t in result["tools"].items())
    lines = [
        f"Measured {result['measured_utc']} on {machine['cpu_model']}, {result['settings']['runs']} runs of each tool in turn. "
        f"Load average {machine['load_avg_start'][:1]} at the start and {machine['load_avg_end'][:1]} at the end.",
        "", f"Tools: {tools}.", "", "## Summary", "",
        *table(("Suite", "Pandoc", "Rows", "Geometric mean", "Median", "Lowest", "Highest", "< 1x", "< 2x", "< 5x", "< 10x", ">= 50x",
                "Equal output", "Geometric mean of these"), summary_rows(found)),
    ]
    slow = [r for r in found if r.verdict]
    lines += ["", f"## Rows below {FIND_THE_LIMITER:g}x", "", *table(
        ("Row", "Pandoc", "Ratio", "CPU ratio", "Instruction ratio", "Weavon ms", "Pandoc ms", "Verdict"),
        ([f"{r.id} x{r.scale}", r.rival, f"{r.ratio:.2f}", f"{r.cpu_ratio:.2f}", f"{r.instruction_ratio:.2f}" if r.instruction_ratio else "",
          f"{r.cpu_ms:.1f}", f"{r.rival_cpu_ms:.1f}", r.verdict] for r in slow),
    )]
    if costs := first_use(result):
        keys = [key for key in result["tools"] if any(key in tools for tools in costs.values())]
        lines += ["", "## Added instructions of the first use, in millions", "", *table(
            ("Construct", *keys),
            ([name, *(f"{tools[key] / 1e6:.1f}" if key in tools else "" for key in keys)] for name, tools in sorted(costs.items(), key=lambda i: -i[1].get(WEAVON, 0))),
        )]
    if exponents := growth(result):
        lines += ["", f"## Growth exponents of Weavon above {GROWTH_LIMIT:.2f}, of {len(exponents)} formats", "", *table(
            ("Row", "Exponent"), ([name, f"{value:.2f}"] for name, value in sorted(exponents.items(), key=lambda i: -i[1]) if value > GROWTH_LIMIT),
        )]
    lines += ["", "## All rows", "", *table(
        ("Row", "Pandoc", "Ratio", "CPU ratio", "Instruction ratio", "Weavon ms", "Pandoc ms", "CPU spread", "Output"),
        ([f"{r.id} x{r.scale}", r.rival, f"{r.ratio:.2f}", f"{r.cpu_ratio:.2f}", f"{r.instruction_ratio:.2f}" if r.instruction_ratio else "",
          f"{r.cpu_ms:.1f}", f"{r.rival_cpu_ms:.1f}", f"{100 * r.spread:.0f}%", r.output] for r in found),
    )]
    start = next((job["tools"] for job in result["jobs"] if job["id"] == "start:version"), {})
    started = {key: t for key, t in start.items() if "error" not in t}
    if EMPTY in started:
        lines += ["", "## Start above an empty program", "", *table(
            ("Tool", "Wall ms", "Above the empty program", "Instructions, M"),
            ([key, f"{statistics.median(t['wall_ms']):.2f}", f"{statistics.median(t['wall_ms']) - statistics.median(started[EMPTY]['wall_ms']):.2f}",
              f"{statistics.median(t['instructions']) / 1e6:.1f}" if t.get("instructions") else ""] for key, t in started.items()),
        )]
    pages = [(job["id"], key, t["pages"]) for job in result["jobs"] for key, t in job["tools"].items() if t.get("pages")]
    if pages:
        lines += ["", "## Pages", "", *table(("Row", "Tool", "Pages"), pages)]
    if failed := errors(result):
        lines += ["", "## Errors", "", *table(("Row", "Tool", "Error"), ([f"{i} x{s}", key, text.replace("|", "/")] for i, s, key, text in failed))]
    return "\n".join(lines)


def load(path: pathlib.Path) -> dict:
    result = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(result, dict) or result.get("kind") != KIND or result.get("schema_version") != SCHEMA_VERSION:
        raise BreadthError(f"{path} is not a {KIND} file of schema {SCHEMA_VERSION}")
    if not result["jobs"]:
        raise BreadthError(f"{path} has no jobs")
    return result


def cmd_run(args: argparse.Namespace) -> int:
    weavon = Tool(WEAVON, args.weavon.resolve(), (f"--compat=pandoc-{oracle.declared_number()}",))
    if not pdf_engines.is_weavon_binary(weavon.path):
        raise BreadthError(f"{weavon.path} is not Weavon")
    tools = [weavon, *(pandoc_tool(path.resolve()) for path in args.pandoc)]
    if len({tool.key for tool in tools}) != len(tools):
        raise BreadthError("two --pandoc programs have the same version")
    with tempfile.TemporaryDirectory(prefix="weavon-breadth-") as tmp:
        scratch = pathlib.Path(tmp)
        result = measure(args, tools, scratch, args.work or scratch / "inputs")
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(result, indent=1) + "\n", encoding="utf-8")
    print(f"[breadth] wrote {args.out}", file=sys.stderr)
    return 0


def cmd_show(args: argparse.Namespace) -> int:
    print(render(load(args.file)))
    return 0


def cmd_check(args: argparse.Namespace) -> int:
    result = load(args.file)
    found = broken_limits(result)
    for text in found:
        print(text)
    print(f"{len(found)} broken limits in {len(result['jobs'])} jobs")
    return 1 if found else 0


def suites(text: str) -> list[str]:
    names = text.split(",")
    if unknown := [name for name in names if name not in breadth_inputs.SUITES]:
        raise argparse.ArgumentTypeError(f"unknown suite {unknown[0]!r}, the suites are {', '.join(breadth_inputs.SUITES)}")
    return names


def positive(text: str) -> int:
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError("must be 1 or more")
    return value


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    run = commands.add_parser("run", help="measure and write a result file")
    run.set_defaults(call=cmd_run)
    run.add_argument("--weavon", type=pathlib.Path, required=True)
    run.add_argument("--pandoc", type=pathlib.Path, action="append", required=True, help="a Pandoc program, can repeat")
    run.add_argument("--pdf-engine", type=pathlib.Path, action="append", default=[], help="a PDF engine for Pandoc, can repeat")
    run.add_argument("--suite", type=suites, default=list(breadth_inputs.SUITES), help="comma-separated suites")
    run.add_argument("--only", default="", help="run only the jobs whose name matches this regular expression")
    run.add_argument("--runs", type=positive, default=5)
    run.add_argument("--timeout", type=float, default=300.0, help="time limit of one run in seconds")
    run.add_argument("--work", type=pathlib.Path, help="folder that keeps the inputs for the next run")
    run.add_argument("--out", type=pathlib.Path, required=True)
    for name, call, text in (("show", cmd_show, "print a result as Markdown"), ("check", cmd_check, "check the limits of a result")):
        command = commands.add_parser(name, help=text)
        command.set_defaults(call=call)
        command.add_argument("file", type=pathlib.Path)
    args = parser.parse_args(argv)
    try:
        return args.call(args)
    except (BreadthError, breadth_inputs.InputError, OSError, json.JSONDecodeError) as error:
        print(f"breadth: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
