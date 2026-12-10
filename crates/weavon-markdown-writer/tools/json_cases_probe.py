#!/usr/bin/env python3
"""Runs the `pandoc -f json -t FORMAT ARGS` cases of `src/blocks/tests.rs`
with the oracle and with Weavon, and compares each output with the test.

Usage (from the root of the worktree, with `WEAVON_ORACLE_PANDOC` set, `GHCRTS` set to `-M3g`, and after
`cargo build -p weavon-cli`):

    python3 -I crates/weavon-markdown-writer/tools/json_cases_probe.py [WEAVON]

The cases are the tables of each `check(&[...])` call and of
`reference_labels_follow_pandoc_across_blocks`. For each case the tool
runs `PROGRAM -f json -t FORMAT ARGS` with the oracle
($WEAVON_ORACLE_PANDOC) and with `weavon --compat=pandoc-3.14`, and
compares the output in the form that the test compares. It prints one row
for each case and program, and exits with 1 when an output differs from
the test or is missing.
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools"))
from oracle import checked_oracle  # noqa: E402
from paths import cargo_binary  # noqa: E402
from rust_literals import Name, value  # noqa: E402
from source_anchor import Source, guarded  # noqa: E402

TESTS = ROOT / "crates/weavon-markdown-writer/src/blocks/tests.rs"
API = [1, 23, 1, 2]
REFERENCE_TEST = "fn reference_labels_follow_pandoc_across_blocks()"


def bracketed(text, start):
    depth = 0
    for match in re.finditer(r'r(#*)".*?"\1|"(?:[^"\\]|\\.)*"|[\[\]]', text[start:], re.S):
        if match.group() == "[":
            depth += 1
        elif match.group() == "]":
            depth -= 1
            if depth == 0:
                return text[start:start + match.end()]
    raise ValueError("no closing bracket")


def link_paragraphs(paragraphs):
    return json.dumps([
        {"t": "Para", "c": [
            item
            for i, (text, url) in enumerate(links)
            for item in ([{"t": "Space"}] if i else []) + [
                {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": text}], [url, ""]]}
            ]
        ]}
        for links in paragraphs
    ], ensure_ascii=False)


def cases():
    source = Source(__file__, TESTS)
    text = source.text
    out = []
    for match in source.finditer(r"\nfn (\w+)\(\) \{\n    check\(&"):
        rows = value(bracketed(text, match.end()))
        for i, (form, args, blocks, expected) in enumerate(rows, 1):
            out.append((f"{match.group(1)}#{i}", form, args, blocks, expected, False))
    start = source.index(REFERENCE_TEST)
    block = value(bracketed(text, source.index("let block = ", start) + len("let block = ")))
    rows = value(bracketed(text, source.index("] = [", start) + 4))
    for i, (args, paragraphs, expected) in enumerate(rows, 1):
        args = block if args == Name("block") else args
        out.append((f"reference_labels#{i}", "markdown", args, link_paragraphs(paragraphs), expected, True))
    return out


def run(program, compat, form, args, blocks):
    doc = f'{{"pandoc-api-version":{json.dumps(API)},"meta":{{}},"blocks":{blocks}}}'
    done = subprocess.run(
        [program, *compat, "-f", "json", "-t", form, *args],
        input=doc.encode(), capture_output=True, timeout=60,
    )
    if done.returncode != 0:
        return None, f"exit {done.returncode}: {done.stderr.decode(errors='replace').strip()}"
    return done.stdout.decode(), None


def compared(output, trim):
    if trim:
        return output.rstrip()
    if output.endswith("\n") and not output.endswith("\n\n"):
        return output[:-1]
    return output


def main():
    pandoc = os.environ.get("WEAVON_ORACLE_PANDOC")
    print(checked_oracle(pandoc))
    weavon = sys.argv[1] if len(sys.argv) > 1 else str(cargo_binary("weavon", "debug", root=ROOT))
    if not Path(weavon).is_file():
        sys.exit(f"no Weavon binary: {weavon}")
    programs = [("pandoc", pandoc, []), ("weavon", weavon, ["--compat=pandoc-3.14"])]
    table = cases()
    failed = 0
    for name, form, args, blocks, expected, trim in table:
        for label, program, compat in programs:
            output, error = run(program, compat, form, args, blocks)
            got = error if error else compared(output, trim)
            verdict = "PASS" if error is None and got == expected else "FAIL"
            print(f"{verdict}\t{label}\t{name}\t{form} {' '.join(args)}".rstrip())
            if verdict == "FAIL":
                failed += 1
                print(f"  expected: {expected!r}\n  got:      {got!r}")
    total = len(table) * len(programs)
    print(f"{total - failed} PASS, {failed} FAIL of {total} runs ({len(table)} cases)")
    sys.exit(1 if failed or not table else 0)


if __name__ == "__main__":
    guarded(main)
