#!/usr/bin/env python3
"""Runs each PDF-writing command of weavon and checks each PDF with veraPDF 1.30.4.

`WRITES` names each command, `weavon pdf` operation and `--pdf-` option that
writes a PDF, and gives its jobs. `READS` names each other one, with the
reason. A name in `weavon --help --json` that is in neither table fails the
run, so a person must put each new name in one of them.

Each PDF must pass PDF/A-2u and PDF/UA-1, also after an edit. A
`--pdf-standard` output must pass that standard and PDF/UA-1. The output of
`redact --profile all` must pass PDF/A-2u only, because the command removes the
title that PDF/UA-1 needs. The run fails (exit 1) when a command writes no PDF,
when a PDF fails its profile, or when a command or an input format has fewer
than MIN_FILES files. An input that the reader refuses (exit 64) counts as no
file. A missing or different veraPDF gives exit 77.

    python3 -B tools/verapdf/each_command.py [--list] [--weavon CMD]
        [--verapdf CMD] [--only TEXT] [--out DIR]

CMD is a command line. The defaults come from the variables WEAVON_BIN and
VERAPDF_BIN (or VERAPDF), then from the debug build and the `env` folder.
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
import tomllib
import urllib.parse
import urllib.request
from collections import defaultdict
from collections.abc import Callable, Iterator
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from functools import cached_property
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "tools" / name) for name in ("", "validate", "evals")]
import corpus  # noqa: E402
import paths  # noqa: E402
import pdf_syntax as ps  # noqa: E402
import verapdf_check  # noqa: E402
from tool_missing import EXIT_TOOL_MISSING, ToolMissing  # noqa: E402

VERAPDF_VERSION = "1.30.4"
MIN_FILES = 10
REFUSED_INPUT = 64
CASES_PER_FORMAT = 15
MAX_TEXT = 2000
SECONDS = 120
WORKERS = 6
FILES_PER_VERAPDF = 200
A2B, A2U, UA1 = "PDF/A-2b", "PDF/A-2u", "PDF/UA-1"
DOCUMENT = (A2U, UA1)
PROFILES = {profile.name: profile for profile in verapdf_check.PROFILES}

DOCUMENTS = [
    *(ROOT / f"tools/validate/inputs/{name}.md" for name in ("latin", "tables", "math", "images", "links", "footnotes", "code")),
    ROOT / "benchmarks/inputs/pdf/short-note.md",
    ROOT / "benchmarks/inputs/pdf/tech-report.md",
    ROOT / "conformance/fixtures/files/media-sample.md",
]
RESOURCES = os.pathsep.join(str(ROOT / folder) for folder in ("tools/validate/inputs", "conformance/fixtures/files", ""))
CONVERT = ("--offline", f"--resource-path={RESOURCES}")
MORE_INPUTS = {
    "xlsx": [
        ROOT / "crates/weavon-c/tests/parity/addresses/book.xlsx",
        ROOT / "crates/weavon-office/fuzz/seeds/xlsx_read/package-stored.xlsx",
        ROOT / "crates/weavon-office/fuzz/seeds/xlsx_read/package-deflated.xlsx",
    ]
}
# These readers have no writer and no conformance case. Each reads this output.
WRITER_FOR = {"notion": "markdown", "obsidian": "markdown", "confluence": "html"}
STANDARDS = {
    "pdfa-2b": (A2B, UA1),
    "pdfa-2u": (A2U, UA1),
    "pdfua-1": (UA1,),
    "pdfa-2u,pdfua-1": (A2U, UA1),
}
PRESETS = ("article", "report", "book", "letter", "resume", "slides")
TEMPLATES = ("paper", "resume", "book", "slides", "invoice", "report")


@dataclass(frozen=True)
class Job:
    """`make` writes PDF files into the empty folder that it gets."""

    command: str
    label: str
    source: str
    make: Callable[[Path], object]
    profiles: tuple[str, ...] = DOCUMENT


@dataclass(frozen=True)
class Result:
    job: Job
    pdf: Path | None
    profile: str
    verdict: str
    rules: tuple[str, ...]


class RefusedInput(Exception):
    pass


class Bench:
    def __init__(self, weavon: list[str], folder: Path) -> None:
        self.weavon = weavon
        self.folder = folder

    def run(self, cwd: Path, *args: object) -> str:
        argv = [*self.weavon, *map(str, args)]
        proc = subprocess.run(argv, cwd=cwd, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=SECONDS)
        if proc.returncode == REFUSED_INPUT:
            raise RefusedInput
        if proc.returncode:
            raise RuntimeError(f"exit {proc.returncode}: {proc.stderr.strip()[-300:]}")
        return proc.stdout

    def call(self, *args: object) -> Callable[[Path], str]:
        return lambda folder: self.run(folder, *args)

    @cached_property
    def help(self) -> dict:
        return json.loads(self.run(ROOT, "--help", "--json"))

    @cached_property
    def input_formats(self) -> list[str]:
        return self.run(ROOT, "--list-input-formats").split()

    @cached_property
    def pdfs(self) -> list[Path]:
        folder = self.folder / "inputs"
        folder.mkdir()
        for path in DOCUMENTS:
            self.run(folder, path, *CONVERT, "-o", f"{path.stem}.pdf")
        return sorted(folder.glob("*.pdf"))

    @cached_property
    def forms(self) -> list[Path]:
        folder = self.folder / "forms"
        folder.mkdir()
        for path in self.pdfs:
            (folder / path.name).write_bytes(with_text_field(path.read_bytes()))
        return sorted(folder.glob("*.pdf"))


def conformance_inputs() -> dict[str, list[tuple[str, str, bytes]]]:
    """The longest inputs of each reader in the conformance cases."""
    found: dict[str, dict[bytes, tuple[str, str]]] = defaultdict(dict)
    for path in sorted((ROOT / "conformance/cases").glob("*/*.toml")):
        suite = tomllib.loads(path.read_text(encoding="utf-8"))
        for case in suite["case"]:
            reader = case.get("from", suite.get("from"))
            if not reader or case.get("reader_error", suite.get("reader_error")):
                continue
            if file := case.get("input_file"):
                data = (ROOT / "conformance/fixtures" / file).read_bytes()
            else:
                data = case.get("input", "").encode()
                if not 0 < len(data) < MAX_TEXT:
                    continue
            source = f"{path.parent.name}/{path.stem}/{case['id']}"
            found[re.split("[+-]", reader)[0]].setdefault(data, (source, reader))
    return {
        name: [(*inputs[data], data) for data in sorted(inputs, key=lambda data: (-len(data), data))[:CASES_PER_FORMAT]]
        for name, inputs in found.items()
    }


def with_text_field(data: bytes) -> bytes:
    document = ps.parse_pdf(data)
    root = document.root()
    tree_ref = root["StructTreeRoot"]
    tree = document.get(tree_ref)
    top_ref = tree["K"]
    top = document.get(top_ref)
    page_ref = ps.page_refs(document)[0]
    page = document.get(page_ref)
    font = next(iter(document.get(document.get(page["Resources"])["Font"]).values()))
    key = tree["ParentTreeNextKey"]
    size = max(document.objects)
    look, field, element = (ps.Ref(size + step) for step in (1, 2, 3))
    fonts = {"Font": {"F1": font}}
    box = [0, 0, 200, 20]
    changed = {
        look.num: ps.Stream({"Type": ps.Name("XObject"), "Subtype": ps.Name("Form"), "BBox": box, "Resources": fonts}, b"/Tx BMC EMC"),
        field.num: {
            "Type": ps.Name("Annot"), "Subtype": ps.Name("Widget"), "FT": ps.Name("Tx"), "T": b"name", "TU": b"Name",
            "V": b"", "DA": b"/F1 12 Tf 0 g", "Rect": [72, 20, 272, 40], "F": 4, "P": page_ref, "StructParent": key,
            "AP": {"N": look},
        },
        element.num: {
            "Type": ps.Name("StructElem"), "S": ps.Name("Form"), "P": top_ref, "Pg": page_ref,
            "K": [{"Type": ps.Name("OBJR"), "Pg": page_ref, "Obj": field}],
        },
        top_ref.num: {**top, "K": [*top["K"], element]},
        page_ref.num: {**page, "Annots": [*document.get(page.get("Annots", [])), field], "Tabs": ps.Name("S")},
        tree["ParentTree"].num: {"Nums": [*document.get(tree["ParentTree"])["Nums"], key, element]},
        tree_ref.num: {**tree, "ParentTreeNextKey": key + 1},
        document.trailer["Root"].num: {**root, "AcroForm": {"Fields": [field], "DR": fonts, "DA": b"/F1 12 Tf 0 g"}},
    }
    return ps.append_update(data, changed)


def format_jobs(bench: Bench) -> Iterator[Job]:
    cases = conformance_inputs()
    writers = bench.run(ROOT, "--list-output-formats").split()
    for name in bench.input_formats:
        more = [(path.name, name, path.read_bytes()) for path in MORE_INPUTS.get(name, [])]
        for source, reader, data in cases.get(name, []) + more:
            def convert_case(folder: Path, reader: str = reader, data: bytes = data) -> None:
                (folder / "input").write_bytes(data)
                bench.run(folder, "input", "-f", reader, *CONVERT, "-o", "out.pdf")

            yield Job("convert", name, source, convert_case)
        writer = WRITER_FOR.get(name, name)
        for path in DOCUMENTS if writer in writers else []:
            def convert_document(folder: Path, name: str = name, writer: str = writer, path: Path = path) -> None:
                bench.run(folder, path, *CONVERT, "-s", "-t", writer, "-o", "input")
                bench.run(folder, "input", "-f", name, *CONVERT, "-o", "out.pdf")

            yield Job("convert", name, f"{path.name} through {writer}", convert_document)


def convert_jobs(bench: Bench) -> Iterator[Job]:
    yield from format_jobs(bench)
    for path in DOCUMENTS:
        for label, args in [
            ("two outputs", ("-o", "out.html", "-o", "out.pdf")),
            ("--output-dir", ("-t", "pdf", "--output-dir", "out")),
            ("--toc -N", ("--toc", "-N", "-o", "out.pdf")),
        ]:
            yield Job("convert", label, path.name, bench.call(path, *CONVERT, *args))


def option_jobs(option: str, values: dict[str, tuple[str, ...]]) -> Callable[[Bench], Iterator[Job]]:
    def jobs(bench: Bench) -> Iterator[Job]:
        for value, profiles in values.items():
            for path in DOCUMENTS:
                make = bench.call(path, *CONVERT, f"{option}={value}", "-o", "out.pdf")
                yield Job(option, value, path.name, make, profiles)

    return jobs


def joined_jobs(option: str) -> Callable[[Bench], Iterator[Job]]:
    def jobs(bench: Bench) -> Iterator[Job]:
        for path, other in zip(DOCUMENTS, bench.pdfs):
            yield Job(option, "one PDF", path.name, bench.call(path, *CONVERT, f"{option}={other}", "-o", "out.pdf"))

    return jobs


def edit_jobs(operation: str, *variants: tuple[str, ...]) -> Callable[[Bench], Iterator[Job]]:
    def jobs(bench: Bench) -> Iterator[Job]:
        for args in variants:
            for path in bench.pdfs:
                make = bench.call("pdf", operation, path, *args, "-o", "out.pdf")
                yield Job(f"pdf {operation}", " ".join(args) or "default", path.name, make)

    return jobs


def reorder_jobs(bench: Bench) -> Iterator[Job]:
    for path in bench.pdfs:
        pages = json.loads(bench.run(bench.folder, "pdf", "info", path, "--json"))["pages"]
        order = ",".join(map(str, range(pages, 0, -1)))
        yield Job("pdf reorder", "last page first", path.name, bench.call("pdf", "reorder", path, order, "-o", "out.pdf"))


def pdf_merge_jobs(bench: Bench) -> Iterator[Job]:
    for path, other in zip(bench.pdfs, bench.pdfs[1:] + bench.pdfs[:1]):
        make = bench.call("pdf", "merge", path, other, "-o", "out.pdf")
        yield Job("pdf merge", "two files", f"{path.name} and {other.name}", make)


def fill_jobs(bench: Bench) -> Iterator[Job]:
    for path in bench.forms:
        yield Job("pdf fill", "the input", path.name, lambda folder, path=path: (folder / path.name).write_bytes(path.read_bytes()))
    for label, args in [("--set", ()), ("--set --flatten", ("--flatten",))]:
        for path in bench.forms:
            make = bench.call("pdf", "fill", path, "--set", "name=Ann", *args, "-o", "out.pdf")
            yield Job("pdf fill", label, path.name, make)


def build_jobs(bench: Bench) -> Iterator[Job]:
    yield Job("build", "many inputs", "each document", bench.call("build", *DOCUMENTS, *CONVERT, "-t", "pdf", "--output-dir", "out"))

    def project(folder: Path) -> None:
        for path in DOCUMENTS[:3]:
            (folder / path.name).write_bytes(path.read_bytes())
        chapters = "".join(f"  - {path.name}\n" for path in DOCUMENTS[:3])
        (folder / "weavon.yaml").write_text(f"metadata:\n  title: Book\n  lang: en\nchapters:\n{chapters}targets:\n  - pdf\n", encoding="utf-8")
        bench.run(folder, "build", "--output-dir", "out")

    yield Job("build", "book project", "3 chapters", project)
    for name in TEMPLATES:
        def template(folder: Path, name: str = name) -> None:
            bench.run(folder, "init", "--template", name)
            bench.run(folder, "build", "--output-dir", "out")
            if not any(folder.rglob("*.pdf")):
                for path in sorted(folder.glob("*.md")):
                    bench.run(folder, path.name, "-o", f"{path.stem}.pdf")

        yield Job("build", f"template {name}", f"init --template {name}", template)


def merge_jobs(bench: Bench) -> Iterator[Job]:
    def make(folder: Path) -> None:
        (folder / "letter.md").write_text("---\ntitle: Letter\nlang: en\n---\n\n# Hello\n\nDear {{name}}\n", encoding="utf-8")
        rows = "".join(f"Reader {number}\n" for number in range(MIN_FILES))
        (folder / "rows.csv").write_text(f"name\n{rows}", encoding="utf-8")
        bench.run(folder, "merge", "letter.md", "--data", "rows.csv", "-t", "pdf", "--output-dir", "out")

    yield Job("merge", "one PDF for each row", "letter.md", make)


def changed_copy(folder: Path, path: Path) -> Path:
    copy = folder / path.name
    copy.write_text(path.read_text(encoding="utf-8").replace(" the ", " a ").replace("a", "e", 3) + "\n\nA new paragraph.\n", encoding="utf-8")
    return copy


def diff_jobs(bench: Bench) -> Iterator[Job]:
    for path in DOCUMENTS:
        def make(folder: Path, path: Path = path) -> None:
            bench.run(folder, "diff", path, changed_copy(folder, path), "-o", "redline.pdf")

        yield Job("diff", "-o redline.pdf", path.name, make)


def redact_jobs(bench: Bench) -> Iterator[Job]:
    for kind, inputs in [("PDF", bench.pdfs), ("Markdown", DOCUMENTS)]:
        for args in [("--profile", "pii"), ("--profile", "pii", "--term", "the")]:
            for path in inputs:
                yield Job("redact", f"{kind}, {' '.join(args)}", path.name, bench.call("redact", path, *args, "-o", "out.pdf"))
        for path in inputs:
            make = bench.call("redact", path, "--term", "the", "-o", "out.pdf")
            yield Job("redact", f"{kind}, --profile all --term the", path.name, make, (A2U,))


def watch_jobs(bench: Bench) -> Iterator[Job]:
    for path in DOCUMENTS:
        yield Job("watch", "--once", path.name, bench.call("watch", path, *CONVERT, "-o", "out.pdf", "--once"))


def mcp_jobs(bench: Bench) -> Iterator[Job]:
    for path in DOCUMENTS:
        def make(folder: Path, path: Path = path) -> None:
            start = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "each_command", "version": "1"}}
            call = {"name": "convert", "arguments": {"input": path.read_text(encoding="utf-8"), "from": "markdown", "to": "pdf"}}
            messages = [
                {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": start},
                {"jsonrpc": "2.0", "method": "notifications/initialized"},
                {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": call},
            ]
            text = "".join(json.dumps(message) + "\n" for message in messages)
            proc = subprocess.run([*bench.weavon, "mcp", "--sandbox"], cwd=folder, input=text, capture_output=True, text=True, timeout=SECONDS)
            result = json.loads(proc.stdout.splitlines()[-1])["result"]
            if result.get("isError"):
                raise RuntimeError(str(result)[:300])
            (folder / "out.pdf").write_bytes(base64.b64decode(result["structuredContent"]["base64"]))

        yield Job("mcp", "convert tool", path.name, make)


def ask_server(bench: Bench, folder: Path, args: tuple[object, ...], request: Callable[[str], urllib.request.Request | str]) -> None:
    argv = [*bench.weavon, *map(str, args), "--port", "0"]
    server = subprocess.Popen(argv, cwd=folder, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    try:
        address = next(filter(None, (re.search(r"127\.0\.0\.1:\d+", line) for line in server.stdout)), None)
        if address is None:
            raise RuntimeError(f"{args[0]} gave no address")
        with urllib.request.urlopen(request(f"http://{address[0]}"), timeout=SECONDS) as reply:
            (folder / "out.pdf").write_bytes(reply.read())
    finally:
        server.kill()
        server.communicate()


def server_jobs(bench: Bench) -> Iterator[Job]:
    for path in DOCUMENTS:
        text = path.read_text(encoding="utf-8")
        query = urllib.parse.urlencode({"from": "markdown", "to": "pdf"})
        body = json.dumps({"old": text, "new": f"{text}\n\nA new paragraph.\n", "to": "pdf"}).encode()
        for label, target, data in [
            ("POST /v1/convert", f"/v1/convert?{query}", text.encode()),
            ("POST /v1/diff", "/v1/diff", body),
        ]:
            def make(folder: Path, target: str = target, data: bytes = data) -> None:
                headers = {"Content-Type": "application/json"}
                ask_server(bench, folder, ("server", "--timeout", 60), lambda url: urllib.request.Request(url + target, data, headers))

            yield Job("server", label, path.name, make)


def preview_jobs(bench: Bench) -> Iterator[Job]:
    for path in DOCUMENTS:
        def make(folder: Path, path: Path = path) -> None:
            ask_server(bench, folder, ("preview", path, "--format", "pdf"), lambda url: f"{url}/document.pdf")

        yield Job("preview", "--format pdf", path.name, make)


WRITES: dict[str, Callable[[Bench], Iterator[Job]]] = {
    "convert": convert_jobs,
    "build": build_jobs,
    "watch": watch_jobs,
    "preview": preview_jobs,
    "merge": merge_jobs,
    "diff": diff_jobs,
    "redact": redact_jobs,
    "mcp": mcp_jobs,
    "server": server_jobs,
    "pdf rotate": edit_jobs("rotate", ("90",)),
    "pdf crop": edit_jobs("crop", ("36", "36", "560", "750")),
    "pdf set-info": edit_jobs("set-info", ("Title", "New title"), ("Author", "New author")),
    "pdf extract": edit_jobs("extract", ("1",)),
    "pdf reorder": reorder_jobs,
    "pdf merge": pdf_merge_jobs,
    "pdf repair": edit_jobs("repair", ()),
    "pdf fill": fill_jobs,
    "pdf stamp": edit_jobs(
        "stamp",
        ("--text", "Copy", "--position", "header"),
        ("--text", "Draft", "--position", "diagonal", "--opacity", "0.3"),
    ),
    "pdf optimize": edit_jobs("optimize", ()),
    "pdf redact": edit_jobs("redact", ("--rect", "1:72,600,300,740")),
    "--pdf-standard": option_jobs("--pdf-standard", STANDARDS),
    "--pdf-preset": option_jobs("--pdf-preset", dict.fromkeys(PRESETS, DOCUMENT)),
    "--pdf-watermark": option_jobs("--pdf-watermark", {"Draft": DOCUMENT}),
    "--pdf-bates": option_jobs("--pdf-bates", {"CASE-000001": DOCUMENT}),
    "--pdf-prepend": joined_jobs("--pdf-prepend"),
    "--pdf-append": joined_jobs("--pdf-append"),
}
READS = {
    "check": "reports findings",
    "lint": "reports findings",
    "fmt": "writes Markdown",
    "audit": "reports the loss of a conversion",
    "inspect": "reports the structure of a document",
    "edit": "writes DOCX, XLSX and PPTX files",
    "extract": "writes Markdown, JSON and chunks",
    "chunk": "writes JSON Lines",
    "init": "writes the sources of a project",
    "trust": "records a project file",
    "doctor": "reports the environment",
    "setup": "installs links, fonts and packs",
    "completions": "prints a shell script",
    "git-setup": "writes Git settings",
    "index": "writes a search index",
    "grep": "prints addresses",
    "read": "prints text",
    "lsp": "serves the preview of `weavon preview`",
    "pdf info": "reports the properties of a PDF",
    "pdf forms": "reports the fields of a PDF",
    "pdf verify-redaction": "reports the text that a redaction left",
    "--pdf-engine": "selects a program; the jobs use the default, the embedded engine",
    "--pdf-engine-opt": "gives options to an external program",
    "--pdf-fallback": "permits an external program",
    "--pdf-check": "reports the findings of the built-in check",
}
PROBES = {
    "edit": [("edit", "replace-text", "{pdf}", "--find", "the", "--replace", "a", "--all", "-o", "out.pdf")],
    "extract": [("extract", "{document}", "-o", "out.pdf"), ("extract", "{document}", "--to", "pdf", "-o", "out.pdf")],
    "chunk": [("chunk", "{document}", "-o", "out.pdf")],
    "inspect": [("inspect", str(ROOT / "tools/validate/inputs"), "--citations", "-o", "out.pdf")],
}


def names_in_help(help_json: dict) -> set[str]:
    names = set()
    for command in help_json["commands"]:
        if command["name"] == "pdf":
            names |= {f"pdf {word}" for word in re.findall(r"weavon pdf ([a-z][a-z-]*)", command["usage"])}
        else:
            names.add(command["name"])
        names |= {option for option in command["options"] if option.startswith("--pdf-")}
    return names


def list_problems(help_json: dict) -> list[str]:
    names = names_in_help(help_json)
    listed = WRITES.keys() | READS.keys()
    problems = [f"{name} is in `weavon --help --json` and in neither WRITES nor READS" for name in sorted(names - listed)]
    problems += [f"{name} is listed, and `weavon --help --json` does not have it" for name in sorted(listed - names)]
    with_output = {command["name"] for command in help_json["commands"] if "--output" in command["options"]}
    problems += [f"{name} has --output and no call in PROBES" for name in sorted(READS.keys() & with_output - PROBES.keys())]
    return problems


def probe_problems(bench: Bench) -> list[str]:
    problems = []
    for name, calls in PROBES.items():
        for number, call in enumerate(calls):
            folder = bench.folder / f"probe-{name}-{number}"
            folder.mkdir()
            args = [arg.format(pdf=bench.pdfs[0], document=DOCUMENTS[0]) for arg in call]
            try:
                bench.run(folder, *args)
            except RuntimeError:
                continue
            if any(path.read_bytes().startswith(b"%PDF-") for path in folder.glob("*.pdf")):
                problems.append(f"{name} is in READS, and `weavon {shlex.join(args)}` writes a PDF")
    return problems


def write_pdfs(jobs: list[Job], folder: Path) -> list[tuple[Job, Path | None, str]]:
    def write(numbered: tuple[int, Job]) -> list[tuple[Job, Path | None, str]]:
        number, job = numbered
        place = folder / f"job-{number}"
        place.mkdir(parents=True)
        try:
            job.make(place)
        except RefusedInput:
            return []
        except (RuntimeError, OSError, KeyError, ValueError, IndexError, subprocess.TimeoutExpired) as error:
            return [(job, None, f"{type(error).__name__}: {error}")]
        found = sorted(place.rglob("*.pdf"))
        return [(job, path, "") for path in found] or [(job, None, "the command wrote no PDF")]

    with ThreadPoolExecutor(WORKERS) as pool:
        return [row for rows in pool.map(write, enumerate(jobs)) for row in rows]


def verdicts(verapdf: list[str], profile: str, files: list[Path]) -> dict[str, verapdf_check.Verdict]:
    chunks = [files[at:at + FILES_PER_VERAPDF] for at in range(0, len(files), FILES_PER_VERAPDF)]
    found: dict[str, verapdf_check.Verdict] = {}
    for chunk in chunks:
        part, crash = verapdf_check.run_verapdf(verapdf, PROFILES[profile], chunk)
        found |= {str(path): verapdf_check.Verdict("error", [], crash) for path in chunk if crash} | part
    return found


def check(jobs: list[Job], verapdf: list[str], folder: Path) -> list[Result]:
    written = write_pdfs(jobs, folder)
    results = [Result(job, None, "no PDF", "fail", (reason,)) for job, path, reason in written if path is None]
    for profile in PROFILES:
        rows = [(job, path.resolve()) for job, path, _ in written if path is not None and profile in job.profiles]
        found = verdicts(verapdf, profile, [path for _, path in rows]) if rows else {}
        for job, path in rows:
            verdict = found.get(str(path)) or verapdf_check.Verdict("error", [], "veraPDF gave no result")
            rules = verdict.rules or ([verdict.detail] if verdict.detail else [])
            results.append(Result(job, path, profile, verdict.verdict, tuple(rules)))
    return results


def table(results: list[Result]) -> str:
    rows: dict[tuple[str, str], list[Result]] = defaultdict(list)
    for result in results:
        rows[result.job.command, result.job.label].append(result)
    lines = ["| Command | Input or mode | PDFs | PDF/A-2b | PDF/A-2u | PDF/UA-1 | Failed rules (PDFs) |", "| --- | --- | ---: | ---: | ---: | ---: | --- |"]
    for (command, label), row in rows.items():
        cells = []
        for profile in PROFILES:
            checked = [r for r in row if r.profile == profile]
            cells.append(f"{sum(r.verdict == 'pass' for r in checked)}/{len(checked)}" if checked else "")
        counts: dict[str, int] = defaultdict(int)
        for result in row:
            for rule in result.rules:
                short = "no PDF" if result.pdf is None else f"{result.profile} {rule}"
                counts[short] += 1
        failed = ", ".join(f"{rule} ({count})" for rule, count in sorted(counts.items()))
        files = len({r.pdf for r in row if r.pdf})
        lines.append(f"| {command} | {label} | {files} | {' | '.join(cells)} | {failed} |")
    return "\n".join(lines)


def count_problems(results: list[Result], commands: set[str], formats: list[str]) -> list[str]:
    files: dict[str, set[Path]] = defaultdict(set)
    for result in results:
        if result.pdf:
            files[result.job.command].add(result.pdf)
            files[f"convert {result.job.label}"].add(result.pdf)
    wanted = [*sorted(commands), *(f"convert {name}" for name in formats if "convert" in commands)]
    return [f"{name} has {len(files[name])} PDFs, and {MIN_FILES} are necessary" for name in wanted if len(files[name]) < MIN_FILES]


def verapdf_command(value: str | None) -> list[str]:
    installed = paths.env_dir() / f"tools/verapdf-{VERAPDF_VERSION}/verapdf"
    default = str(installed) if installed.is_file() else "verapdf"
    command = corpus.tool_command(value or os.environ.get("VERAPDF_BIN"), "VERAPDF", default)
    version = verapdf_check.checker_version(command, "--version")
    if version != f"veraPDF {VERAPDF_VERSION}":
        raise ToolMissing(f"{command[0]} is {version or 'not a program that runs'}, not veraPDF {VERAPDF_VERSION}")
    return command


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--list", action="store_true", help="print each PDF-writing command, and check the list against weavon")
    parser.add_argument("--weavon", help="weavon command (default: $WEAVON_BIN, then the debug build)")
    parser.add_argument("--verapdf", help="veraPDF command (default: $VERAPDF_BIN, $VERAPDF, then the env folder)")
    parser.add_argument("--only", help="run only the commands that contain TEXT, with no check of the file counts")
    parser.add_argument("--out", type=Path, help="keep the PDFs and write result.json in this new folder")
    args = parser.parse_args(argv)
    try:
        weavon = corpus.tool_command(args.weavon, "WEAVON_BIN", str(paths.cargo_binary("weavon", "debug")))
        verapdf = [] if args.list else verapdf_command(args.verapdf)
    except ToolMissing as error:
        print(f"each_command: {error}", file=sys.stderr)
        return EXIT_TOOL_MISSING
    with tempfile.TemporaryDirectory() as temp:
        folder = args.out.resolve() if args.out else Path(temp)
        folder.mkdir(parents=True, exist_ok=True)
        bench = Bench(weavon, folder)
        problems = list_problems(bench.help) or probe_problems(bench)
        if args.list or problems:
            print("\n".join(sorted(WRITES)))
        else:
            commands = {name for name in WRITES if not args.only or args.only in name}
            results = check([job for name in WRITES if name in commands for job in WRITES[name](bench)], verapdf, folder)
            print(table(results))
            if not args.only:
                problems += count_problems(results, commands, bench.input_formats)
            if not commands:
                problems.append(f"no command contains {args.only}")
            bad = [result for result in results if result.verdict != "pass"]
            if bad:
                problems.append(f"checks: {len(results)}, failures: {len(bad)}")
            if args.out:
                records = [
                    {"command": r.job.command, "label": r.job.label, "source": r.job.source, "pdf": r.pdf and str(r.pdf.relative_to(folder)),
                     "profile": r.profile, "verdict": r.verdict, "rules": r.rules}
                    for r in results
                ]
                (folder / "result.json").write_text(json.dumps(records, indent=1) + "\n", encoding="utf-8")
    for problem in problems:
        print(f"each_command: {problem}", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
