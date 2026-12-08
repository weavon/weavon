#!/usr/bin/env python3
"""Writes the benchmark inputs in benchmarks/inputs/.

The script repeats one Markdown section 1, 10, 100, 1000, and 10000 times.
The oracle generates JSON for the scales through 1000. The writer benchmark
uses those scales. Run this script again after a change to SECTION or to the
oracle version:

    python3 tools/bench/make_inputs.py --oracle "$WEAVON_ORACLE_PANDOC"
"""

import argparse
import pathlib
import subprocess
import sys

BENCH_DIR = pathlib.Path(__file__).resolve().parent
ROOT = BENCH_DIR.parents[1]
if str(BENCH_DIR) not in sys.path:
    sys.path.insert(0, str(BENCH_DIR))

import pdf_engines  # noqa: E402

INPUTS = ROOT / "benchmarks" / "inputs"
SCALES = (1, 10, 100, 1000, 10000)

SUITE_SCALES = {
    "md": 830,
    "html": 340,
    "json": 125,
    "tex": 530,
    "docx": 330,
}

# {n} makes heading texts, note labels and reference labels unique in each copy.
SECTION = """\
# Part {n}: the pump station

The station moves water from the *lower tank* to the **upper tank**. Read the
[operating limits][limits-{n}] before you start a pump. Each pump has a
`status` word and a counter.[^count-{n}]

## Start procedure {n}

1. Open the inlet valve.
2. Set the selector to `AUTO`.
   - Make sure that the green lamp comes on.
   - If the red lamp comes on, stop and read the fault list.
3. Push the start button.

## Equipment list {n}

| Item | Part number | Quantity | Note |
|:-----|------------:|:--------:|------|
| Pump | P-100-{n} | 2 | Duty and standby |
| Valve | V-220 | 6 | Ball type |
| Sensor | S-31 | 4 | Level, 4 to 20 mA |

Term {n}
:   A word that the station manual uses with one meaning.

> Do not run a pump with the outlet valve closed. The pump becomes hot and
> the seal can fail.

```python
def flow(level, area):
    \"\"\"Return the flow in cubic metres for each hour.\"\"\"
    return level * area * 3600
```

See <https://example.com/station/{n}> for the full manual, and the
[parts catalogue](https://example.com/parts "Parts") for spare parts.
Use $Q = A v$ to calculate the flow rate [@flow-manual].

[limits-{n}]: https://example.com/limits/{n} "Operating limits"
[^count-{n}]: The counter shows the number of starts since the last service.

"""


def markdown(scale):
    """Returns the Markdown document with SECTION repeated `scale` times."""
    return "".join(SECTION.format(n=n) for n in range(1, scale + 1))


def _run_tool(cmd, stdin_bytes, label):
    done = subprocess.run(cmd, input=stdin_bytes, capture_output=True, check=False)
    if done.returncode != 0 or done.stderr:
        sys.stderr.write(done.stderr.decode("utf-8", "replace"))
        sys.exit(f"make_inputs: {label} failed (exit {done.returncode})")
    return done.stdout


def write_suite_inputs(out: pathlib.Path, oracle: str, weavon: str) -> None:
    """Write the licence-clean 1 MB / 106 KB suite inputs and PDF fixtures."""
    out.mkdir(parents=True, exist_ok=True)
    md_text = markdown(SUITE_SCALES["md"])
    (out / "suite-1m.md").write_text(md_text, encoding="utf-8")
    print(f"wrote suite-1m.md ({len(md_text.encode('utf-8'))} B)")

    html_bytes = _run_tool(
        [weavon, "--compat=pandoc-3.14", "-f", "markdown", "-t", "html"],
        markdown(SUITE_SCALES["html"]).encode("utf-8"),
        "suite-1m.html",
    )
    (out / "suite-1m.html").write_bytes(html_bytes)
    print(f"wrote suite-1m.html ({len(html_bytes)} B)")

    json_bytes = _run_tool(
        [oracle, "-f", "markdown", "-t", "json"],
        markdown(SUITE_SCALES["json"]).encode("utf-8"),
        "suite-1m.json",
    )
    (out / "suite-1m.json").write_bytes(json_bytes)
    print(f"wrote suite-1m.json ({len(json_bytes)} B)")

    tex_bytes = _run_tool(
        [weavon, "--compat=pandoc-3.14", "-f", "markdown", "-t", "latex"],
        markdown(SUITE_SCALES["tex"]).encode("utf-8"),
        "suite-1m.tex",
    )
    # Standard LaTeX description environments omit Pandoc's \tightlist macro.
    tex_bytes = tex_bytes.replace(b"\\begin{description}\n\\tightlist\n", b"\\begin{description}\n")
    (out / "suite-1m.tex").write_bytes(tex_bytes)
    print(f"wrote suite-1m.tex ({len(tex_bytes)} B)")

    # Generate DOCX with Weavon (not Pandoc) so the file carries only Weavon's
    # MIT/Apache-2.0 styles and zero GPL reference.docx parts.
    docx_bytes = _run_tool(
        [weavon, "--compat=pandoc-3.14", "-f", "markdown", "-t", "docx"],
        markdown(SUITE_SCALES["docx"]).encode("utf-8"),
        "suite-106k.docx",
    )
    (out / "suite-106k.docx").write_bytes(docx_bytes)
    print(f"wrote suite-106k.docx ({len(docx_bytes)} B)")

    pdf_dir = out / "pdf"
    pdf_dir.mkdir(parents=True, exist_ok=True)
    pdf_files = {
        "short-note.md": pdf_engines.short_note_markdown(),
        "short-note.tex": pdf_engines.short_note_latex(),
        "short-note.typ": pdf_engines.short_note_typst(),
        "tech-report.md": pdf_engines.tech_report_markdown(),
        "tech-report.tex": pdf_engines.tech_report_latex(),
        "tech-report.typ": pdf_engines.tech_report_typst(),
    }
    for name, content in pdf_files.items():
        (pdf_dir / name).write_text(content, encoding="utf-8")
        print(f"wrote pdf/{name} ({len(content.encode('utf-8'))} B)")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--oracle", required=True, help="path of Pandoc 3.14")
    parser.add_argument("--weavon", help="path of Weavon binary (required with --suite)")
    parser.add_argument("--suite", action="store_true", help="write the suite-1m.*, suite-106k.docx, and pdf/* inputs only")
    parser.add_argument("--out-dir", type=pathlib.Path, default=INPUTS, help="directory for generated inputs")
    args = parser.parse_args()
    out = args.out_dir
    out.mkdir(parents=True, exist_ok=True)
    if args.suite:
        if not args.weavon:
            parser.error("--suite requires --weavon PATH")
        write_suite_inputs(out, args.oracle, args.weavon)
        return
    for scale in SCALES:
        text = markdown(scale)
        md_path = out / f"doc-x{scale}.md"
        md_path.write_text(text, encoding="utf-8")
        if scale > 1000:
            print(f"wrote {md_path.name}")
            continue
        tree = subprocess.run(
            [args.oracle, "-f", "markdown", "-t", "json"],
            input=text.encode("utf-8"),
            capture_output=True,
            check=False,
        )
        if tree.returncode != 0 or tree.stderr:
            sys.stderr.write(tree.stderr.decode("utf-8", "replace"))
            sys.exit(f"make_inputs: the oracle failed for {md_path.name}")
        (out / f"doc-x{scale}.json").write_bytes(tree.stdout)
        print(f"wrote doc-x{scale}.md and doc-x{scale}.json")

    (out / "identity.lua").write_text("function Inline(e) return e end\n", encoding="utf-8")
    block = "```python\n" + "def flow(level, area):\n    return level * area * 3600\n\n" * 20 + "```\n\n"
    for scale in (10, 100):
        (out / f"highlight-x{scale}.md").write_text(block * scale, encoding="utf-8")
    depth = 10_000
    quotes = '{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":['
    quotes += '{"t":"BlockQuote","c":[' * depth + '{"t":"Para","c":[{"t":"Str","c":"x"}]}'
    quotes += ']}' * depth + ']}'
    (out / "nested-quotes.json").write_text(quotes, encoding="utf-8")


if __name__ == "__main__":
    main()
