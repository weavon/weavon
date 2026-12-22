#!/usr/bin/env python3
"""Compares the Python package, the Node.js package, the WebAssembly module and the program.

Each case runs in each of them. The outputs and the errors must be equal, and
each call must end less than MAX_CANCEL_MS after a cancel.

The Python package without its extension uses the C library through ctypes.
The table shows that fallback too, but it does not change the exit code.

    crates/weavon-wasm/tests/parity_matrix.py --program target/release/weavon \\
        --python-extension target/release/lib_native.dylib --node-addon weavon.node \\
        --module weavon_wasm.wasm --c-library target/release/libweavon_c.dylib
"""

from __future__ import annotations

import argparse
import base64
import collections
import hashlib
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any, Callable, Iterator

ROOT = Path(__file__).resolve().parents[3]
PARITY = ROOT / "crates/weavon-c/tests/parity"
SAMPLES = json.loads((ROOT / "crates/weavon-wasm/tests/formats/samples.json").read_text("utf-8"))
COMPAT = json.loads((ROOT / "spec/inventory/oracle.json").read_text("utf-8"))["version"].replace(" ", "-")
EPOCH = 1_700_000_000
# The outputs with a date. Only the option source_date_epoch makes them repeatable.
DATED = {"beamer", "chunkedhtml", "docx", "epub", "epub2", "epub3", "fodt", "latex", "odt", "pdf", "pptx", "xlsx"}
FALLBACK = "Python ctypes"
# The error of the WebAssembly module, which has no Lua.
NO_LUA = "a Lua filter needs the native package"
MAX_CANCEL_MS = 50
CANCEL_RUNS = 25
PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
)
BIBLIOGRAPHY = "@book{doe99, author={Doe, Jane}, title={A Book}, year={1999}, publisher={Pub}}\n"
STYLE = (
    '<style xmlns="http://purl.org/net/xbiblio/csl" class="in-text" version="1.0"><info><title>t</title><id>t</id>'
    "<updated>2020-01-01T00:00:00+00:00</updated></info><citation><layout prefix='{' suffix='}'>"
    "<text variable='title'/></layout></citation><bibliography><layout><text variable='title'/></layout>"
    "</bibliography></style>"
)
UPPER = "function Str(s) return pandoc.Str(pandoc.text.upper(s.text)) end\n"
TEMPLATE = "T[$title$|$for(tag)$$tag$,$endfor$]\n$part()$\n$body$\n"
OPTIONS_DOCUMENT = """---
title: The *Report*
---

# One

Text "q" --- dash [@doe99] and café with a long line of words that goes past the usual column limit of the page.

<!-- comment -->

## Two {#two}

$x^2$ and <a@b.org> and [l](http://e.org/x) [r]{.smallcaps}^[note].

```python
print("hi")
```

    code\ttab

| Name | Amount |
|---|---|
| Apples | 12 |

: table caption

- i
- j

> q
"""
# The options of the program. Each name in {} is a file of the case folder.
OPTION_CASES = [
    ("html", args.split())
    for args in (
        "", "-s", "-s --toc", "-s --toc --toc-depth=1", "-N", "--number-offset=2,1", "--ascii", "-p", "--tab-stop=8",
        "--strip-comments", "--no-highlight", "-s --highlight-style=kate", "--syntax-highlighting=idiomatic",
        "--section-divs", "--html-q-tags", "--email-obfuscation=javascript", "--id-prefix=p-", "-s -T Site",
        "-s -M title=Other", "-s --metadata=lang:de", "-s -V lang=de", "-s -H {head} -B {head} -A {head}",
        "-s -c a.css --css=b.css", "-s --mathjax", "-s --katex=http://k/", "--webtex", "--gladtex", "--mathml",
        "--shift-heading-level-by=1", "--wrap=none", "--wrap=preserve", "--columns=30", "--template={template}",
        "--template={template} -V tag=1 -V tag=2", "--citeproc --bibliography={refs}",
        "-C --bibliography={refs} --csl={style}", "-L {upper}", "-L {upper} -C --bibliography={refs}",
        "-C --bibliography={refs} -L {upper}", "--table-caption-position=below", "--indented-code-classes=python",
    )
] + [
    ("latex", args.split())
    for args in ("", "-s", "--listings", "--natbib", "--biblatex", "--top-level-division=chapter", "-s --lof --lot")
] + [
    ("markdown", args.split())
    for args in ("--reference-links", "--markdown-headings=setext", "--reference-location=section", "-s")
] + [
    ("rst", ["--list-tables"]), ("revealjs", ["-s", "--slide-level=1"]), ("revealjs", ["-s", "-i"]),
    ("beamer", ["-s", "--slide-level=2"]), ("docx", ["--reference-doc={reference}", "-N"]), ("epub", ["--toc"]),
]


# ---------------------------------------------------------------------------
# The Python runner


def dated(to: str) -> dict:
    return {"source_date_epoch": EPOCH} if to in DATED else {}


def python_calls() -> dict[str, Callable[..., Any]]:
    import weavon

    def add_block(document: Any) -> None:
        document.blocks.append(weavon.Block("Para", [weavon.Inline("Str", "added")]))

    def filter_step(step: Any) -> Any:
        if step == "add_block":
            return add_block
        return {**step, "wasm": Path(step["wasm"]).read_bytes()} if "wasm" in step else step

    def convert(source: bytes, options: dict) -> bytes:
        for name in ("files", "media"):
            if name in options:
                options[name] = {path: Path(file).read_bytes() for path, file in options[name].items()}
        if "reference_doc" in options:
            options["reference_doc"] = Path(options["reference_doc"]).read_bytes()
        if "read_file" in options:
            files = options["read_file"]
            options["read_file"] = lambda path: Path(files[path]).read_bytes() if path in files else None
        if "fetch" in options:
            pages = options["fetch"]
            options["fetch"] = lambda url: (Path(pages[url]).read_bytes(), "image/png")
        if "filters" in options:
            options["filters"] = [filter_step(step) for step in options["filters"]]
        return weavon.convert_bytes(source, options.pop("to"), options.pop("from", None), **options)

    def cancel(source: bytes, options: dict) -> dict:
        runs, to, source_format = options["runs"], options["to"], options["from"]

        def call(token: Any) -> None:
            weavon.convert_bytes(source, to, source_format, cancel_token=token)

        call(weavon.CancelToken())
        started = time.perf_counter()
        call(weavon.CancelToken())
        full = time.perf_counter() - started
        times: list[float] = []
        run = 0
        while len(times) < runs:
            token, cancelled = weavon.CancelToken(), []
            timer = threading.Timer(
                full * (run % 5 + 1) / 6, lambda: (cancelled.append(time.perf_counter()), token.cancel())
            )
            run += 1
            timer.start()
            try:
                call(token)
            except weavon.WeavonCancelledError:
                times.append((time.perf_counter() - cancelled[0]) * 1000)
            timer.cancel()
            timer.join()
        return {"full": full * 1000, "times": times}

    def renamed(options: dict) -> dict:
        names = {"from": "from_format", "source": "source_name", "to": "to_format"}
        return {names.get(name, name): value for name, value in options.items()}

    def tool(name: str) -> Callable[..., Any]:
        return lambda source, options: getattr(weavon, name)(source, **renamed(options))

    def document(source: bytes, options: dict) -> bytes:
        output = weavon.Document.parse(source, options["from"]).to_format(options["to"], standalone=True)
        return output.encode("utf-8") if isinstance(output, str) else output

    return {
        "convert": convert,
        "document": document,
        "cancel": cancel,
        "formats": lambda options: weavon.formats(options.get("compat", "native")),
        "diff": lambda old, new, options: weavon.diff(old, new, **renamed(options)),
        **{name: tool(name) for name in ("inspect", "extract", "check", "chunk", "lint", "edit")},
    }


def serve_python() -> None:
    import weavon

    calls = python_calls()
    for line in sys.stdin:
        case = json.loads(line)
        sources = [Path(file).read_bytes() for file in case["sources"].values()]
        result: dict[str, Any] = {}
        try:
            output = calls[case["operation"]](*sources, case["options"])
            if isinstance(output, bytes):
                Path(case["output"]).write_bytes(output)
                result["file"] = case["output"]
            else:
                result["value"] = output
        except weavon.CtypesUnsupportedOptionError as error:
            result["unsupported"] = str(error)
        except weavon.WeavonError as error:
            result.update(code=error.status, message=str(error))
        print(json.dumps({**result, "backend": weavon.backend()}), flush=True)


# ---------------------------------------------------------------------------
# The cases


class Cases:
    def __init__(self, folder: Path) -> None:
        self.folder = folder
        self.count = 0
        self.names: dict[bytes, str] = {}

    def file(self, data: bytes | str) -> str:
        data = data.encode("utf-8") if isinstance(data, str) else data
        if data not in self.names:
            path = self.folder / f"input-{len(self.names)}"
            path.write_bytes(data)
            self.names[data] = str(path)
        return self.names[data]

    def case(self, family: str, name: str, operation: str, *sources: bytes | str, **options: Any) -> dict:
        self.count += 1
        fields = ("old", "new") if operation == "diff" else ("input",)
        return {
            "family": family,
            "name": name,
            "operation": operation,
            "sources": {field: self.file(source) for field, source in zip(fields, sources)},
            "options": options,
            # With this ending, the program writes chunked HTML to one file and not to a folder.
            "output": str(self.folder / f"output-{self.count}.zip"),
        }


def format_cases(cases: Cases, run: Callable[[dict], dict]) -> Iterator[dict]:
    names = run(cases.case("formats", "names", "formats"))["value"]
    compat_names = run(cases.case("formats", "names", "formats", compat=COMPAT))["value"]
    yield cases.case("formats", "native names", "formats")
    yield cases.case("formats", "compat names", "formats", compat=COMPAT)
    written = {}
    for mode, outputs in (("native", names["output"]), (COMPAT, compat_names["output"])):
        for to in outputs:
            case = cases.case(
                f"write, {mode}", to, "convert", SAMPLES["document"], **{"from": "markdown"},
                to=to, compat=mode, standalone=True, **dated(to),
            )
            yield case
            if mode == "native" and to not in DATED:
                yield cases.case("Document", to, "document", SAMPLES["document"], **{"from": "markdown"}, to=to)
            if mode == "native":
                written[to] = Path(run(case)["file"]).read_bytes()
    for mode, inputs in (("native", names["input"]), (COMPAT, compat_names["input"])):
        for source_format in inputs:
            if source_format in SAMPLES["inputs"]:
                source = SAMPLES["inputs"][source_format]
            elif source_format in SAMPLES["files"]:
                source = (ROOT / SAMPLES["files"][source_format]).read_bytes()
            else:
                source = written[source_format]
            for to in ("json", "html"):
                yield cases.case(
                    f"read, {mode}", f"{source_format} to {to}", "convert", source, **{"from": source_format},
                    to=to, compat=mode,
                )


def option_cases(cases: Cases, reference: bytes) -> Iterator[dict]:
    from weavon._pandoc_args import PandocArgs

    folder = cases.folder / "options"
    folder.mkdir()
    contents = {
        "head": ("head.txt", "<!-- head -->\n"),
        "template": ("page.html", TEMPLATE), "part": ("part.html", "P $title$"),
        "refs": ("refs.bib", BIBLIOGRAPHY), "style": ("style.csl", STYLE), "upper": ("upper.lua", UPPER),
        "reference": ("reference.docx", reference),
    }
    files = {}
    for key, (name, content) in contents.items():
        (folder / name).write_bytes(content if isinstance(content, bytes) else content.encode("utf-8"))
        files[key] = str(folder / name)
    for to, template in OPTION_CASES:
        args = [arg.format(**files) for arg in template]
        options = PandocArgs(args, None, to).options
        options["files"] = {name: cases.file(data) for name, data in options.get("files", {}).items()}
        if "template" in options:
            options["files"]["part.html"] = files["part"]
        if "reference_doc" in options:
            options["reference_doc"] = cases.file(options["reference_doc"])
        case = cases.case(
            "options", f"{to} {' '.join(template)}".strip(), "convert", OPTIONS_DOCUMENT, **{"from": "markdown"},
            to=to, compat=COMPAT, **dated(to), **{k: v for k, v in options.items() if v != {}},
        )
        yield {**case, "args": args}


def host_cases(cases: Cases, wasm_filter: bytes) -> Iterator[dict]:
    image = cases.file(PNG)
    images = "![](a.png) ![](missing.png) ![](https://example.org/b.png)\n"
    markdown = {"from": "markdown"}

    def convert(name: str, source: str, to: str, **options: Any) -> dict:
        return cases.case("callbacks and filters", name, "convert", source, **markdown, to=to, **dated(to), **options)

    pages = {"https://example.org/b.png": image}
    for to in ("docx", "odt", "epub", "pdf", "pptx"):
        yield convert(f"read_file and fetch, {to}", images, to, read_file={"a.png": image}, fetch=pages)
        yield convert(f"media, {to}", "![](a.png)\n", to, media={"a.png": image})
        yield convert(f"no callback, {to}", images, to)
    yield convert("include", "!include a.md\n", "html", read_file={"a.md": cases.file("*in*")}, enable_include=True)
    yield convert("function filter", "one\n", "html", filters=["add_block"])
    yield convert("WASM filter", "a \\~ b\n", "html", filters=[{"wasm": cases.file(wasm_filter)}])
    yield convert("Lua filter", "one\n", "html", filters=[{"lua": UPPER, "name": "upper.lua"}])


def tool_cases(cases: Cases) -> Iterator[dict]:
    for name in ("notes.md", "page.html", "table.csv", "report.docx", "addresses/numbered.docx", "addresses/report.pdf",
                 "addresses/deck.pptx", "addresses/book.xlsx", "addresses/book.ods", "addresses/contract.md"):
        data = (PARITY / name).read_bytes()
        for operation in ("inspect", "extract", "check"):
            yield cases.case("tools", f"{operation} {name}", operation, data, source=name)
        yield cases.case("tools", f"chunk {name}", "chunk", data, max_tokens=40, overlap_tokens=8)
        yield cases.case("tools", f"lint {name}", "lint", data)
    old, new = "# T\n\nold *text*\n", "# T\n\nnew *text* here\n"
    for to in ("criticmarkup", "html", "json", "docx", "pdf"):
        date = "2024-05-01T00:00:00Z"
        yield cases.case("tools", f"diff {to}", "diff", old, new, to=to, old_format="markdown", author="Ada", date=date)
    edit = {"from": "markdown", "source": "n.md", "old": "old", "new": "new"}
    yield cases.case("tools", "edit markdown", "edit", old, **edit)
    yield cases.case("tools", "edit at an address", "edit", old + "\nold\n", **edit, address="b2")


def error_cases(cases: Cases) -> Iterator[dict]:
    html = {"to": "html"}
    for name, source, options in (
        ("unknown output", "a", {"to": "nope"}),
        ("unknown input", "a", {**html, "from": "nope"}),
        ("unknown extension", "a", {**html, "from": "markdown+nope"}),
        ("broken DOCX", b"PK\x03\x04\xff\xff", {**html, "from": "docx"}),
        ("broken PDF", b"%PDF-1.7 \x00", {**html, "from": "pdf"}),
        ("broken JSON", "{", {**html, "from": "json"}),
        ("not UTF-8", b"a\xff\xfe", {**html, "from": "markdown"}),
        ("broken template", "a", {**html, "template": "$if("}),
        ("broken WASM filter", "a", {**html, "filters": [{"wasm": cases.file(b"\x00\x01\x02")}]}),
        ("missing bibliography", "[@a]", {**html, "from": "markdown", "citeproc": True, "bibliography": ["no.bib"]}),
        ("wrong math", "a", {**html, "math": "nope"}),
        ("wrong wrap", "a", {**html, "wrap": "nope"}),
        ("wrong columns", "a", {**html, "columns": -1}),
    ):
        yield cases.case("errors", name, "convert", source, **options)
    yield cases.case("errors", "unknown address", "extract", "a\n", **{"from": "markdown"}, address="b9")
    yield cases.case("errors", "text is not in the document", "edit", "a\n", old="x", new="y", **{"from": "markdown"})
    yield cases.case("errors", "text occurs two times", "edit", "a a\n", old="a", new="b", **{"from": "markdown"})
    yield cases.case("errors", "unknown diff format", "diff", "a", "b", to="nope")


def cancel_cases(cases: Cases, run: Callable[[dict], dict]) -> Iterator[dict]:
    part = "## Part {0}\n\nSome *text* with `code`, [a link](#p{0}) and **more** text.\n\n- one\n- two\n\n"
    large = "".join(part.format(number) for number in range(25_000))
    small = "".join(part.format(number) for number in range(2_000))

    def output(source: str, to: str) -> bytes:
        return Path(run(cases.case("", "", "convert", source, **{"from": "markdown"}, to=to))["file"]).read_bytes()

    for source, source_format, to in (
        (large, "markdown", "html"), (large, "markdown", "latex"), (output(large, "html"), "html", "markdown"),
        (small, "markdown", "docx"), (output(small, "docx"), "docx", "markdown"), (small, "markdown", "epub"),
        (small, "markdown", "pdf"), (output(small, "pdf"), "pdf", "markdown"),
    ):
        options = {"from": source_format, "to": to, "runs": CANCEL_RUNS}
        yield cases.case("cancel", f"{source_format} to {to}", "cancel", source, **options)


# ---------------------------------------------------------------------------
# The comparison


class Runner:
    """A process that reads a case from each line and writes its result."""

    def __init__(self, command: list[str], backend: str, **environment: str) -> None:
        environment = {**os.environ, "SOURCE_DATE_EPOCH": str(EPOCH), "PYTHONDONTWRITEBYTECODE": "1", **environment}
        self.backend = backend
        self.process = subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=environment
        )

    def __call__(self, case: dict) -> dict:
        self.process.stdin.write(json.dumps(case) + "\n")
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            raise SystemExit(f"{self.backend} stopped at {case['family']}: {case['name']}")
        result = json.loads(line)
        if result.pop("backend") != self.backend:
            raise SystemExit(f"the backend of {self.process.args} is not {self.backend}")
        return result


def run_program(program: str, case: dict) -> dict | None:
    """Runs a conversion that the program has an equal command for."""
    options = case["options"]
    if case["operation"] != "convert" or case["family"].startswith(("callbacks", "errors")):
        return None
    if "args" in case:
        args = case["args"]
    else:
        args = ["--standalone"] if options.get("standalone") else []
    compat = [] if options["compat"] == "native" else ["--compat=pandoc"]
    command = [program, *compat, "-f", options["from"], "-t", options["to"], *args, "-o", case["output"]]
    environment = {**os.environ, "SOURCE_DATE_EPOCH": str(EPOCH)}
    with open(case["sources"]["input"], "rb") as source:
        done = subprocess.run(command, stdin=source, capture_output=True, text=True, env=environment)
    return {"file": case["output"]} if done.returncode == 0 else {"code": done.returncode, "message": done.stderr}


def comparable(result: dict) -> dict:
    """Replaces an output file with its size and its hash."""
    if "file" not in result:
        return result
    data = Path(result["file"]).read_bytes()
    # For an empty text, the program writes one newline.
    data = b"" if data == b"\n" else data
    os.unlink(result["file"])
    return {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def stage_python(folder: Path, extension: str | None) -> str:
    package = folder / ("python-native" if extension else "python-ctypes")
    ignored = shutil.ignore_patterns("_native.*", "*weavon_c.*", "__pycache__")
    shutil.copytree(ROOT / "bindings/python/weavon", package / "weavon", ignore=ignored)
    if extension:
        shutil.copy2(extension, package / "weavon" / ("_native.pyd" if sys.platform == "win32" else "_native.so"))
    return str(package)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for name in ("program", "python-extension", "c-library", "node-addon", "module"):
        parser.add_argument(f"--{name}", required=True, type=lambda path: str(Path(path).resolve(strict=True)))
    parser.add_argument("--report", type=Path, help="write each difference as JSON")
    args = parser.parse_args()
    node = ["node", str(ROOT / "crates/weavon-wasm/tests/parity_matrix.mjs")]
    with tempfile.TemporaryDirectory(prefix="weavon-parity-") as name:
        folder = Path(name)
        native = stage_python(folder, args.python_extension)
        python = [sys.executable, "-B", __file__, "--serve-python"]
        runners = {
            "Python native": Runner(python, "native", PYTHONPATH=native),
            FALLBACK: Runner(
                python, "ctypes", PYTHONPATH=stage_python(folder, None), WEAVON_LIB_PATH=args.c_library
            ),
            "Node native": Runner(node, "native", WEAVON_NATIVE_PATH=args.node_addon),
            "WebAssembly": Runner(node, "wasm", WEAVON_NATIVE_PATH="", WEAVON_WASM_PATH=args.module),
        }
        return compare(Cases(folder), runners, args, native)


def compare(cases: Cases, runners: dict[str, Runner], args: argparse.Namespace, package: str) -> int:
    sys.path.insert(0, package)
    first = runners["Python native"]
    checks = (ROOT / "crates/weavon-wasm/tests/core_checks.mjs").read_text("utf-8")
    wasm_filter = base64.b64decode(checks.split("const WASM_FILTER = Buffer.from(")[1].split('"')[1])
    reference = cases.case("", "", "convert", "ref", **{"from": "markdown"}, to="docx")
    reference_bytes = Path(first(reference)["file"]).read_bytes()

    counts: dict[str, collections.Counter] = collections.defaultdict(collections.Counter)
    differences = []
    every = [
        *format_cases(cases, first), *option_cases(cases, reference_bytes), *host_cases(cases, wasm_filter),
        *tool_cases(cases), *error_cases(cases),
    ]
    for case in every:
        expected = comparable(first(case))
        results = {name: comparable(runner(case)) for name, runner in runners.items() if runner is not first}
        program = run_program(args.program, case)
        if program is not None:
            results["Program"] = comparable(program)
        counts[case["family"]]["cases"] += 1
        for name, result in results.items():
            if result == expected:
                kind = "equal"
            elif "unsupported" in result or NO_LUA in result.get("message", ""):
                kind = "unsupported"
            elif name == "Program" and comparable(run_program(args.program, case)) != result:
                kind = "random"
            else:
                kind = "different"
                differences.append({"family": case["family"], "name": case["name"], "backend": name,
                                    "result": result, "Python native": expected})
            counts[case["family"]][f"{name} {kind}"] += 1
    names = [*(name for name in runners if runners[name] is not first), "Program"]
    print("| Family | Cases | " + " | ".join(names) + " |")
    print("|---|---:|" + "---:|" * len(names))
    for family, count in counts.items():
        cells = []
        for name in names:
            parts = [f"{count[f'{name} {kind}']} {kind}" for kind in ("equal", "different", "unsupported", "random")
                     if count[f"{name} {kind}"]]
            cells.append(", ".join(parts) or "not run")
        print(f"| {family} | {count['cases']} | " + " | ".join(cells) + " |")
    for item in differences:
        label = "FALLBACK" if item["backend"] == FALLBACK else "DIFFERENT"
        result, expected = (json.dumps(item[key])[:300] for key in ("result", "Python native"))
        print(f"{label} {item['backend']}: {item['family']}: {item['name']}: {result} instead of {expected}")
    if args.report:
        args.report.write_text(json.dumps(differences, indent=2) + "\n", encoding="utf-8")

    slow = []
    print(f"\n| Cancel, {CANCEL_RUNS} runs each | " + " | ".join(runners) + " |\n|---|" + "---|" * len(runners))
    for case in cancel_cases(cases, first):
        cells = []
        for name, runner in runners.items():
            result = runner(case)["value"]
            times = result["times"]
            cells.append(f"{statistics.median(times):.1f} ({min(times):.1f} to {max(times):.1f}) ms")
            if name != FALLBACK and max(times) >= MAX_CANCEL_MS:
                slow.append(f"{name}: {case['name']}")
        print(f"| {case['name']} | " + " | ".join(cells) + " |")
    for name in slow:
        print(f"SLOW {name}")
    return 1 if slow or any(item["backend"] != FALLBACK for item in differences) else 0


if __name__ == "__main__":
    if sys.argv[1:] == ["--serve-python"]:
        serve_python()
    else:
        sys.exit(main())
