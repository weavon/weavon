#!/usr/bin/env python3
"""Measures what the first highlight of a language adds to a conversion.

    first_use.py [--runs N] [--limit MILLIONS] [NAME=]PROGRAM...

Each program converts one Markdown document without code and one document with
code for each language. The runs of the programs are interleaved. The table has
the added instructions in millions, as the median and the range, and the added
processor time in milliseconds. The exit code is 1 when the last program adds
more than --limit for a language, or when an output differs between programs.
"""

import argparse
import hashlib
import os
import re
import resource
import statistics
import subprocess
import sys
import tempfile

SAMPLES = {
    "cpp": "#include <vector>\nint main() { std::vector<int> v{1, 2}; return v.size(); }",
    "c": "#include <stdio.h>\nint main(void) { printf(\"%d\\n\", 42); return 0; }",
    "python": "def add(a, b=1):\n    \"\"\"Adds.\"\"\"\n    return f\"{a + b}\"  # sum",
    "rust": "fn main() {\n    let x: u32 = 1;\n    println!(\"{x}\");\n}",
    "javascript": "const f = async (x) => { await g(`a ${x}`); return null; };",
    "typescript": "interface A { b: string }\nconst a: A = { b: \"c\" };",
    "bash": "for f in *.txt; do\n  echo \"$f\" | grep -c a\ndone",
    "json": "{\"a\": [1, 2.5, true, null], \"b\": \"c\"}",
    "yaml": "a: 1\nb:\n  - \"c\"\n  - true",
    "sql": "SELECT a, COUNT(*) FROM t WHERE b = 'c' GROUP BY a;",
    "go": "package main\nfunc main() { x := []int{1}; println(len(x)) }",
    "java": "public class A { public static void main(String[] a) { int b = 1; } }",
    "html": "<p class=\"a\">b &amp; c</p>",
    "css": "p.a { color: #fff; margin: 0 1px; }",
    "cs": "using System;\nclass A { static void Main() { var b = \"c\"; } }",
    "kotlin": "fun main() { val a = listOf(1, 2); println(\"$a\") }",
    "swift": "let a: [Int] = [1, 2]\nfunc b() -> String { return \"c\" }",
    "ruby": "def a(b)\n  puts \"#{b}\"\nend",
    "php": "<?php\nfunction a($b) { return \"c $b\"; }",
}

PARAGRAPH = "Some text.\n"


def run(program, path):
    """The millions of instructions, the processor time in ms and the output hash."""
    command = [program, "-f", "markdown", "-t", "html", path]
    if sys.platform == "darwin":
        command = ["/usr/bin/time", "-l", *command]
        pattern = r"(\d+)\s+instructions retired"
    else:
        command = ["perf", "stat", "-x,", "-e", "instructions:u", *command]
        pattern = r"^(\d+),,instructions:u"
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    result = subprocess.run(command, capture_output=True, text=True, check=True)
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    time = after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime
    count = re.search(pattern, result.stderr, re.M)
    if count is None:
        sys.exit(f"no instruction count in: {result.stderr}")
    digest = hashlib.sha256(result.stdout.encode()).hexdigest()
    return int(count[1]) / 1e6, 1000 * time, digest


def main():
    parser = argparse.ArgumentParser(usage=__doc__)
    parser.add_argument("--runs", type=int, default=9)
    parser.add_argument("--limit", type=float)
    parser.add_argument("programs", nargs="+")
    args = parser.parse_args()
    programs = {}
    for program in args.programs:
        name, _, path = program.rpartition("=")
        programs[name or os.path.basename(path)] = path
    failures = []
    with tempfile.TemporaryDirectory() as folder:
        paths = {None: os.path.join(folder, "none.md")}
        with open(paths[None], "w", encoding="utf-8") as file:
            file.write(PARAGRAPH)
        for language, code in SAMPLES.items():
            paths[language] = os.path.join(folder, f"{language}.md")
            with open(paths[language], "w", encoding="utf-8") as file:
                file.write(f"{PARAGRAPH}\n```{language}\n{code}\n```\n")
        runs = {(name, language): [] for name in programs for language in paths}
        for _ in range(args.runs):
            for language, path in paths.items():
                for name, program in programs.items():
                    runs[name, language].append(run(program, path))
    median = {
        key: (statistics.median(r[0] for r in rows), statistics.median(r[1] for r in rows))
        for key, rows in runs.items()
    }
    for name in programs:
        count, time = median[name, None]
        print(f"{name}: {count:.1f} million instructions and {time:.1f} ms without code")
    print(f"{'language':12}" + "".join(f"{name:>34}" for name in programs))
    for language in SAMPLES:
        cells = []
        for name in programs:
            count, time = median[name, None]
            added = [r[0] - count for r in runs[name, language]]
            value = median[name, language][0] - count
            time = median[name, language][1] - time
            cells.append(f"{value:.1f} ({min(added):.1f} to {max(added):.1f}), {time:.1f} ms")
        print(f"{language:12}" + "".join(f"{cell:>34}" for cell in cells))
        if args.limit is not None and value > args.limit:
            failures.append(f"{language} adds {value:.1f} million instructions")
        if len({row[2] for name in programs for row in runs[name, language]}) != 1:
            failures.append(f"{language} has more than one output")
    for failure in failures:
        print(failure)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
