"""Score the A to B to A round trip of Weavon through Markdown.

For each input of `files.txt` in format X, the runner converts X to Markdown,
converts that Markdown back to X, and compares the first and the last file as
Pandoc JSON trees (`weavon -f X -t json`). Each file gets two scores:

- text: the share of equal words of the two plain texts (difflib ratio, 0 to 100).
  The text holds the metadata, the words, the code, the math, the raw blocks and
  inlines, and the targets of the links and images. Only the metadata keys of the
  first file count, because a standalone template adds keys such as `generator`;
- structure: for the counted element kinds (headings by level, lists, tables,
  images, links, notes, code, math, quotes, emphasis, strong emphasis), the sum of
  the smaller count of each kind divided by the sum of the larger count.

A conversion that fails gives the file 0 for both scores. The summary gives the
scores of all inputs of a format, and apart the scores of the repository inputs
and of the synthetic inputs (`generated:N` in `files.txt`).

    python3 tools/roundtrip/run.py --weavon target/release/weavon --out result.json \\
        [--baseline benchmarks/roundtrip/sample.json --replay benchmarks/roundtrip/baseline.json]

With `--baseline`, the run fails when a format has a lower score, more errors, or
different inputs. Use --summary-out to save the scores and input digest. With
--replay, also score the exact files of a previous full result against its own
baseline. Files common to both lists go through conversion only once.
"""

from __future__ import annotations

import argparse
import difflib
import hashlib
import json
import os
import statistics
import subprocess
import sys
import tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import corpus  # noqa: E402
from tool_missing import EXIT_TOOL_MISSING  # noqa: E402

TIMEOUT_SECONDS = 60
SPACES = {"Space", "SoftBreak", "LineBreak"}
BLOCKS = {
    "Plain", "Para", "LineBlock", "CodeBlock", "RawBlock", "BlockQuote", "OrderedList",
    "BulletList", "DefinitionList", "Header", "HorizontalRule", "Table", "Figure", "Div",
}
COUNTED = {
    "BulletList", "OrderedList", "DefinitionList", "Table", "Image", "Link", "Note",
    "Code", "CodeBlock", "Math", "BlockQuote", "Emph", "Strong",
}
KINDS = ("repository", "synthetic")


class ConversionError(Exception):
    pass


def profile(tree: dict) -> tuple[list[str], Counter]:
    pieces: list[str] = []
    counts: Counter = Counter()

    def visit(node: object) -> None:
        if isinstance(node, list):
            for child in node:
                visit(child)
            return
        if not isinstance(node, dict):
            return
        if "t" not in node:
            for key, value in node.items():
                pieces.append(f" {key} ")
                visit(value)
                pieces.append(" ")
            return
        kind, content = node["t"], node.get("c")
        if kind == "Header":
            counts[f"Header{content[0]}"] += 1
        elif kind in COUNTED:
            counts[kind] += 1
        if kind == "Str":
            pieces.append(content)
        elif kind in ("Code", "CodeBlock", "Math", "RawBlock", "RawInline"):
            pieces.append(f" {content[1]} ")
        elif kind in ("Link", "Image"):
            visit(content[1])
            pieces.append(f" {content[2][0]} ")
        elif kind in ("MetaString", "MetaBool"):
            pieces.append(f" {json.dumps(content)} ")
        elif kind in SPACES:
            pieces.append(" ")
        else:
            visit(content)
        if kind in BLOCKS:
            pieces.append(" ")

    visit(tree["meta"])
    visit(tree["blocks"])
    return "".join(pieces).split(), counts


def score(first: dict, last: dict) -> dict:
    last = {**last, "meta": {key: value for key, value in last["meta"].items() if key in first["meta"]}}
    first_words, first_counts = profile(first)
    last_words, last_counts = profile(last)
    if first_words or last_words:
        text = difflib.SequenceMatcher(None, first_words, last_words, autojunk=False).ratio() * 100
    else:
        text = 100.0
    kinds = sorted(set(first_counts) | set(last_counts))
    larger = sum(max(first_counts[kind], last_counts[kind]) for kind in kinds)
    smaller = sum(min(first_counts[kind], last_counts[kind]) for kind in kinds)
    changed = {kind: [first_counts[kind], last_counts[kind]] for kind in kinds if first_counts[kind] != last_counts[kind]}
    return {"text": round(text, 1), "structure": round(100 * smaller / larger, 1) if larger else 100.0, "changed": changed}


def weavon_run(weavon: str, args: list[str], step: str) -> str:
    try:
        proc = subprocess.run(
            [weavon, *args], stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=TIMEOUT_SECONDS
        )
    except subprocess.TimeoutExpired:
        raise ConversionError(f"{step}: no result in {TIMEOUT_SECONDS} s") from None
    if proc.returncode != 0:
        lines = proc.stderr.strip().splitlines()
        raise ConversionError(f"{step}: exit code {proc.returncode}: {lines[-1] if lines else ''}")
    return proc.stdout


def round_trip(weavon: str, fmt: str, source: str, root: Path) -> dict:
    record = {"format": fmt, "source": source}
    with tempfile.TemporaryDirectory(prefix="weavon-roundtrip-") as tmp:
        work = Path(tmp)
        ext = corpus.FORMATS[fmt]
        first, middle, last = work / f"first.{ext}", work / "middle.md", work / f"last.{ext}"
        try:
            first.write_bytes(corpus.source_bytes(fmt, source, root))
            weavon_run(weavon, ["-f", fmt, "-t", "markdown", "-s", str(first), "-o", str(middle)], f"{fmt} to markdown")
            weavon_run(weavon, ["-f", "markdown", "-t", fmt, "-s", str(middle), "-o", str(last)], f"markdown to {fmt}")
            trees = [json.loads(weavon_run(weavon, ["-f", fmt, "-t", "json", str(path)], f"{fmt} to json")) for path in (first, last)]
        except (ConversionError, json.JSONDecodeError) as error:
            return {**record, "text": 0.0, "structure": 0.0, "error": str(error)}
    return {**record, **score(*trees)}


def input_kind(source: str) -> str:
    return "synthetic" if source.startswith("generated:") else "repository"


def scores(rows: list[dict]) -> dict:
    return {
        "files": len(rows),
        "errors": sum(1 for row in rows if "error" in row),
        "text": round(statistics.fmean(row["text"] for row in rows), 1) if rows else None,
        "structure": round(statistics.fmean(row["structure"] for row in rows), 1) if rows else None,
    }


def summarize(records: list[dict]) -> dict:
    summary = {}
    for fmt in corpus.FORMATS:
        rows = [row for row in records if row["format"] == fmt]
        if rows:
            summary[fmt] = scores(rows) | {kind: scores([row for row in rows if input_kind(row["source"]) == kind]) for kind in KINDS}
    return summary


def regressions(summary: dict, baseline: dict) -> list[str]:
    problems = []
    for fmt, old in baseline.items():
        new = summary.get(fmt)
        if new is None:
            problems.append(f"{fmt}: no result, the baseline has {old['files']} files")
        elif new["files"] != old["files"]:
            problems.append(f"{fmt}: {new['files']} files, the baseline has {old['files']}; write a new baseline")
        else:
            problems += [
                f"{fmt}: the {key} score {new[key]} is lower than the baseline {old[key]}"
                for key in ("text", "structure")
                if new[key] < old[key]
            ]
            if new["errors"] > old["errors"]:
                problems.append(f"{fmt}: {new['errors']} conversions fail, the baseline has {old['errors']}")
    return problems


def inputs_of(result: dict) -> list[tuple[str, str]]:
    return [(row["format"], row["source"]) for row in result["files"]]


def input_digest(inputs: list[tuple[str, str]]) -> str:
    return hashlib.sha256(json.dumps(sorted(inputs)).encode()).hexdigest()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--weavon", required=True, help="the weavon program to test")
    parser.add_argument("--out", required=True, type=Path, help="the JSON result file to write")
    parser.add_argument("--baseline", type=Path, help="a result file; the run fails when a format scores lower")
    parser.add_argument("--summary-out", type=Path, help="write a compact baseline for this input list")
    parser.add_argument("--replay", type=Path, help="also check the original inputs of this full result file")
    parser.add_argument("--files", type=Path, default=corpus.FILES, help="the input list (default: tools/roundtrip/files.txt)")
    parser.add_argument("--root", type=Path, default=corpus.ROOT, help="the folder of the paths in the input list")
    parser.add_argument("--jobs", type=int, default=4, help="the number of files to convert at the same time")
    args = parser.parse_args(argv)

    weavon = os.path.abspath(args.weavon)
    if not (os.path.isfile(weavon) and os.access(weavon, os.X_OK)):
        print(f"roundtrip: {args.weavon} is not an executable file; build weavon first", file=sys.stderr)
        return EXIT_TOOL_MISSING
    version = weavon_run(weavon, ["--version"], "weavon --version").splitlines()[0]
    inputs = corpus.read_list(args.files)
    replay = json.loads(args.replay.read_text(encoding="utf-8")) if args.replay else None
    if replay is not None and not replay.get("files"):
        parser.error("--replay needs a full result with the original input list")
    original = inputs_of(replay) if replay else []
    unique = dict.fromkeys(inputs + original)
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        results = dict(zip(unique, pool.map(lambda item: round_trip(weavon, *item, args.root), unique)))
    records = [results[item] for item in inputs]
    summary = summarize(records)
    compact = {"weavon": version, "inputs_sha256": input_digest(inputs), "summary": summary}
    report = {**compact, "files": records}
    problems = []
    if replay:
        previous = summarize([results[item] for item in original])
        report["replay_summary"] = previous
        print(f"roundtrip: replayed {len(original)} original inputs, {len(unique)} distinct inputs in total")
        problems += [f"replay {problem}" for problem in regressions(previous, replay["summary"])]
    if args.baseline:
        baseline = json.loads(args.baseline.read_text(encoding="utf-8"))
        digest = baseline.get("inputs_sha256")
        if "files" in baseline:
            digest = input_digest(inputs_of(baseline))
        if digest != compact["inputs_sha256"]:
            problems.append("different inputs from the baseline; review the sample before recording new scores")
        problems += regressions(summary, baseline["summary"])
    if args.summary_out and not problems:
        args.summary_out.parent.mkdir(parents=True, exist_ok=True)
        args.summary_out.write_text(json.dumps(compact, indent=1) + "\n", encoding="utf-8")
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=1) + "\n", encoding="utf-8")

    print(f"roundtrip: {version}")
    print(f"{'format':10} {'inputs':10} {'files':>5} {'errors':>6} {'text':>6} {'structure':>9}")
    for fmt, total in summary.items():
        for kind, row in (("all", total), *((kind, total[kind]) for kind in KINDS)):
            if row["files"]:
                print(f"{fmt:10} {kind:10} {row['files']:5} {row['errors']:6} {row['text']:6.1f} {row['structure']:9.1f}")
    for problem in problems:
        print(f"roundtrip: {problem}", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
