#!/usr/bin/env python3
"""Compares the token dumps of a clean-language test file with the oracle.

Usage (from the root of the worktree, with `WEAVON_ORACLE_PANDOC` set and `GHCRTS` set to `-M3g`):

    python3 -I crates/weavon-highlight/tools/oracle-tokens.py \
        crates/weavon-highlight/tests/replay/clean_languages/unit_a.txt

The file is one unit file of `tests/replay/clean_languages/`, in the form that
`tests/clean_languages.rs` describes. For each case the tool gives the code
to the oracle ($WEAVON_ORACLE_PANDOC) as a JSON code block (or inline code
when the inline flag is set) with the classes, reads the token spans of the
HTML output, makes the dump in the same form, and compares it with the dump
of the case. It prints one row for each case and exits with 1 when a case
differs or has no oracle result.
"""

import html
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools"))
from oracle import checked_oracle  # noqa: E402
from source_anchor import Source, guarded  # noqa: E402

API = [1, 23, 1, 2]
LINE = re.compile(
    r'(?:<div class="sourceCode" id="cb1"><pre [^>]*><code [^>]*>)?'
    r'<span id="cb1-\d+"><a href="#cb1-\d+" aria-hidden="true" tabindex="-1"></a>(.*)</span>'
    r'(?:</code></pre></div>)?'
)
INLINE = re.compile(r'<p><code class="sourceCode [^"]*">(.*)</code></p>', re.S)
TOKEN = re.compile(r'<span class="(\w+)">([^<]*)</span>|([^<]+)')


def parse_cases(text):
    if not text.startswith("@@ case\t"):
        raise ValueError("replay file must start with '@@ case\\t'")
    table = []
    seen = set()
    for case in text[len("@@ case\t"):].split("@@ case\t"):
        if "\n@@ tokens\n" not in case:
            raise ValueError("missing '\\n@@ tokens\\n' separator")
        given, expected = case.split("\n@@ tokens\n", 1)
        if not expected.endswith("\n"):
            raise ValueError("token dump must end with a newline")
        if "\n" not in given:
            raise ValueError("missing newline after case header")
        header, code = given.split("\n", 1)
        fields = header.split("\t")
        if len(fields) == 2 and fields[0] and fields[1]:
            name, classes, is_inline = fields[0], fields[1], False
        elif len(fields) == 3 and fields[0] and fields[1] and fields[2] == "inline":
            name, classes, is_inline = fields[0], fields[1], True
        else:
            raise ValueError(f"bad case header: {header!r}")
        identity = (name, classes, is_inline, code)
        if identity in seen:
            raise ValueError(f"duplicate case identity: {name!r}")
        seen.add(identity)
        table.append((name, classes, is_inline, code, expected))
    return table


def cases(path):
    source = Source(__file__, path)
    if source.index("@@ case\t") != 0:
        raise ValueError("unexpected text before the first '@@ case\\t' marker")
    return parse_cases(source.text)


def oracle_html(pandoc, classes, inline, code):
    attr = ["", classes.split(","), []]
    block = (
        {"t": "Para", "c": [{"t": "Code", "c": [attr, code]}]}
        if inline
        else {"t": "CodeBlock", "c": [attr, code]}
    )
    doc = json.dumps({"pandoc-api-version": API, "meta": {}, "blocks": [block]})
    done = subprocess.run(
        [pandoc, "-f", "json", "-t", "html", "--wrap=none"],
        input=doc.encode(), capture_output=True, timeout=60,
    )
    if done.returncode != 0:
        raise RuntimeError(done.stderr.decode(errors="replace").strip())
    return done.stdout.decode()


def tokens(fragment):
    out = []
    for match in TOKEN.finditer(fragment):
        cls, span_text, bare = match.groups()
        cls, text = (cls, span_text) if cls else ("--", bare)
        text = html.unescape(text)
        if out and cls == "--" and out[-1][0] == "--":
            out[-1][1] += text
        elif not (cls == "--" and text == ""):
            out.append([cls, text])
    return out


def dump(output, inline):
    if 'class="sourceCode' not in output:
        return "NOT-HIGHLIGHTED\n"
    if inline:
        match = INLINE.search(output)
        if not match:
            raise RuntimeError("no inline code in the oracle output")
        lines = [match.group(1)]
    else:
        matches = [LINE.fullmatch(line) for line in output.split("\n") if 'id="cb1-' in line]
        if not matches or not all(matches):
            raise RuntimeError("a code line of the oracle output has another form")
        lines = [m.group(1) for m in matches]
    out = []
    for line in lines:
        escaped = ((cls, text.replace("\\", "\\\\").replace("\t", "\\t")) for cls, text in tokens(line))
        out.append("\t".join(f"{cls}:{text}" for cls, text in escaped) + "\n")
    return "".join(out)


def compare_tokens(got, expected):
    return got == expected


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    pandoc = os.environ.get("WEAVON_ORACLE_PANDOC")
    print(checked_oracle(pandoc))
    failed = 0
    try:
        table = cases(sys.argv[1])
    except ValueError as error:
        sys.exit(f"invalid replay file: {error}")
    for name, classes, inline, code, expected in table:
        try:
            got = dump(oracle_html(pandoc, classes, inline, code), inline)
            verdict = "PASS" if compare_tokens(got, expected) else "FAIL"
        except (RuntimeError, subprocess.TimeoutExpired) as error:
            got, verdict = f"no oracle result: {error}\n", "FAIL"
        print(f"{verdict}\t{name}")
        if verdict == "FAIL":
            failed += 1
            print(got, end="")
    print(f"{len(table) - failed} PASS, {failed} FAIL of {len(table)} cases")
    sys.exit(1 if failed or not table else 0)


if __name__ == "__main__":
    guarded(main)
