#!/usr/bin/env python3
"""Runs the `pandoc.write_classic` cases of `src/tests/classic.rs` with the
oracle and with Weavon, and compares each result with the test.

Usage (from the root of the worktree, with `WEAVON_ORACLE_PANDOC` set, `GHCRTS` set to `-M3g`, and after
`cargo build -p weavon-cli`):

    python3 -I crates/weavon-lua/tools/classic-probe.py [WEAVON]

A filter case is the Lua code of a test. The tool puts the code in the
same filter as the test (the result goes to the metadata field `r`) and
runs `PROGRAM -f markdown -t json -L classic.lua` on an empty input with
the oracle ($WEAVON_ORACLE_PANDOC) and with `weavon --compat=pandoc-3.14`.
The writer cases run `PROGRAM -f native -t classic.lua -V k=v`. The tool
prints one row for each case and program, and exits with 1 when a result
differs from the test or is missing.
"""

import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools"))
from oracle import checked_oracle  # noqa: E402
from paths import cargo_binary  # noqa: E402
from rust_literals import literals, string  # noqa: E402
from source_anchor import Source, guarded  # noqa: E402

TESTS = ROOT / "crates/weavon-lua/src/tests/classic.rs"
FILTER = (
    "return {{ {{ Pandoc = function(d) local function body() {code}\nend "
    "d.meta.r = pandoc.MetaString(body()) return d end }} }}"
)
NATIVE = (
    '[Para [Str "hi",Space,Str "all"],'
    'Para [Image ("p1",[],[]) [Str "cap"] ("p.png","fig:t")]]\n'
)


def function_body(source, name):
    rest = source.section(f"fn {name}(")
    return Source(rest.tool, rest.path, rest.text.partition("\n#[test]")[0])


def cases():
    source = Source(__file__, TESTS)
    consts = {
        m.group(1): string(m.group(2))
        for m in source.finditer(r'const (\w+): &str = (r#*".*?"#*);\n', re.S)
    }
    out = [
        (name, "filter", "classic.lua", code, consts[f"{name}_ORACLE"])
        for name, code in consts.items()
        if f"{name}_ORACLE" in consts
    ]
    for name in (
        "write_classic_works_in_restricted_mode",
        "write_classic_calls_captioned_image_for_single_image_para",
    ):
        code, expected = literals(function_body(source, name).text)[:2]
        out.append((name, "filter", "classic.lua", code, expected))
    body = function_body(source, "custom_script_detects_and_runs_classic_writer")
    found = literals(body.text)
    text_output = body.search(r'Output::Text\(\s*(".*?")\.into', re.S).group(1)
    out.append(("custom_script/classic", "writer", "classic.lua", found[0], string(text_output)))
    after_bad = literals(body.section('"bad.lua"').text)[1:]
    out.append(("custom_script/bad", "writer", "bad.lua", after_bad[0], f"exit 4: {found[-1]}"))
    return out


def run(program, compat, kind, name, script):
    with tempfile.TemporaryDirectory() as folder:
        Path(folder, name).write_text(
            FILTER.format(code=script) if kind == "filter" else script, encoding="utf-8"
        )
        if kind == "filter":
            args, given = ["-f", "markdown", "-t", "json", "-L", name], ""
        else:
            args, given = ["-f", "native", "-t", name, "-V", "k=v"], NATIVE
        done = subprocess.run(
            [program, *compat, *args], input=given.encode(), capture_output=True,
            cwd=folder, timeout=60,
        )
    if done.returncode != 0:
        return f"exit {done.returncode}: {done.stderr.decode(errors='replace').strip()}"
    output = done.stdout.decode()
    if kind == "writer":
        return output.removesuffix("\n")
    return json.loads(output)["meta"]["r"]["c"]


def main():
    pandoc = os.environ.get("WEAVON_ORACLE_PANDOC")
    print(checked_oracle(pandoc))
    weavon = sys.argv[1] if len(sys.argv) > 1 else str(cargo_binary("weavon", "debug", root=ROOT))
    if not Path(weavon).is_file():
        sys.exit(f"no Weavon binary: {weavon}")
    programs = [("pandoc", pandoc, []), ("weavon", weavon, ["--compat=pandoc-3.14"])]
    table = cases()
    failed = 0
    for name, kind, file_name, script, expected in table:
        for label, program, compat in programs:
            got = run(program, compat, kind, file_name, script)
            verdict = "PASS" if got == expected else "FAIL"
            print(f"{verdict}\t{label}\t{name}")
            if verdict == "FAIL":
                failed += 1
                print(f"  expected: {expected!r}\n  got:      {got!r}")
    total = len(table) * len(programs)
    print(f"{total - failed} PASS, {failed} FAIL of {total} runs ({len(table)} cases)")
    sys.exit(1 if failed or not table else 0)


if __name__ == "__main__":
    guarded(main)
