#!/usr/bin/env python3
"""Fail when production Rust gains a site whose result can differ between runs or machines.

Rules: hash-iter (iteration of a hash container), dir-read (a folder listing),
clock (the wall clock), epoch-env (a read of SOURCE_DATE_EPOCH), random (random
bytes and process ids) and libm (a float function with unspecified precision).
`Instant` has no date, so it is not a rule.

tools/determinism-baseline.json holds {rule: {file: [count, reason]}}. The
count must match and the reason must not be empty. A new site thus needs a
review, and a removed site lowers the count.

Usage: check_determinism_hygiene.py [--root DIR] [--list] [--write]
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

from hygiene_rust import RustTree
from rust_source import RustFile

BASELINE = "tools/determinism-baseline.json"
UNARY = "sin|cos|tan|asin|acos|atan|sinh|cosh|tanh|exp|exp2|exp_m1|ln|ln_1p|log2|log10|cbrt|sin_cos"
BINARY = "atan2|powf|powi|hypot"
PATTERNS = {
    "dir-read": r"\bread_dir\s*\(|(?<!fn )\blist_directory\s*\(|\bDir\s*::\s*new\s*\(",
    "clock": r"\bSystemTime\s*::\s*now\b|(?<!fn )\bcurrent_time\s*\(",
    "random": r"\bRandomState\s*::\s*new\b|\bgetrandom\s*::\s*fill\b|(?<!fn )\brandom_bytes\s*\(|\bprocess\s*::\s*id\s*\(",
    "libm": rf"\.\s*(?:{UNARY})\s*\(\s*\)|\.\s*(?:{BINARY})\s*\(|\bf(?:32|64)\s*::\s*(?:{UNARY}|{BINARY}|log)\b",
}
RULES = ("hash-iter", "epoch-env", *PATTERNS)
HASH = "HashMap|HashSet"
ALIAS = re.compile(rf"\b(pub\s+)?(?:pub\([^)]*\)\s+)?type\s+(\w+)[^=;]*=[^;]*\b(?:{HASH}|FastHashMap)\b")
WRAP = r"(?:&\s*|'\w+\s+|mut\s+|Option<|RefCell<|Rc<|Arc<|Mutex<|RwLock<|OnceCell<|OnceLock<|\w+::)*"
CALLED = re.compile(r"\blet\s+(?:mut\s+)?(\w+|\([^)=]*\))\s*=\s*[^;]*?\b(\w+)\s*\(")
WALK = "iter|iter_mut|keys|values|values_mut|into_iter|into_keys|into_values|drain|retain|extract_if|union|intersection|difference|symmetric_difference"
USES = [
    re.compile(rf"(\.\s*)?\b(\w+)\s*\)?\s*(?:\.\s*(?:lock|borrow|borrow_mut|as_ref|as_mut|clone|unwrap)\(\)\s*)*\.\s*(?:{WALK})\s*\("),
    re.compile(r"\bin\s+(?:&\s*)?(?:mut\s+)?(?:\w+\s*(\.)\s*)*(\w+)\s*\{"),
    re.compile(r"\.\s*(?:extend|chain|zip)\s*\(\s*&?\s*(?:\w+\s*(\.)\s*)*(\w+)\s*\)"),
]


class Names:
    """The names in one crate that hold a hash container."""

    def __init__(self, files: list, shared: set[str]) -> None:
        aliases = shared | {name for file in files for _, name in ALIAS.findall(file.masked)}
        kind = rf"\b(?:{'|'.join([HASH, *sorted(aliases)])})\b"
        self.local = re.compile(
            rf"\b(\w+)\s*:\s*{WRAP}{kind}|\blet\s+(?:mut\s+)?(\w+)\s*=\s*(?:\w+::)*{kind}|\blet\s+(?:mut\s+)?(\w+)\s*=[^;]*collect::<[^;]*?{kind}"
        )
        field = re.compile(rf"^[ \t]*(?:pub(?:\([^)]*\))?\s+)?(\w+)\s*:\s*{WRAP}{kind}", re.M)
        returns = re.compile(rf"\bfn\s+(\w+)[^{{;]*->[^{{;]*{kind}")
        self.fields = {name for file in files for name in field.findall(file.masked)}
        self.returns = {name for file in files for name in returns.findall(file.masked)}

    def sites(self, text: str) -> set[int]:
        names = {name for groups in self.local.findall(text) for name in groups if name}
        for target, function in CALLED.findall(text):
            if function in self.returns:
                names.update(re.findall(r"\w+", target))
        return {
            match.start(2)
            for pattern in USES
            for match in pattern.finditer(text)
            if match[2] in names or (match[1] and match[2] in self.fields)
        }


TEST_FN = re.compile(r"#\[\s*test\s*\]\s*(?:#\[[^\]]*\]\s*)*(?:async\s+)?(?P<fn>fn)\s+")


def test_functions(file: RustFile) -> list[tuple[int, int]]:
    starts = {match.start("fn") for match in TEST_FN.finditer(file.masked)}
    if not starts:
        return []
    return [(fn.start, fn.close) for fn in file.functions if fn.start in starts]


def scan(tree: RustTree) -> dict[str, dict[str, list[int]]]:
    crates = defaultdict(list)
    for file in tree.files:
        if not file.test_file:
            crates[file.crate].append(file)
    shared = {name for file in tree.files for public, name in ALIAS.findall(file.masked) if public}
    found: dict[str, dict[str, list[int]]] = {rule: defaultdict(list) for rule in RULES}
    for files in crates.values():
        names = Names(files, shared)
        for file in files:
            hits = {("hash-iter", offset) for offset in names.sites(file.masked)}
            hits |= {(rule, match.start()) for rule, pattern in PATTERNS.items() for match in re.finditer(pattern, file.masked)}
            hits |= {("epoch-env", literal.start) for literal in file.literals if literal.value == "SOURCE_DATE_EPOCH"}
            tests = test_functions(file) if hits else []
            for rule, offset in sorted(hits):
                if not file.in_test(offset) and not any(start <= offset <= end for start, end in tests):
                    found[rule][file.rel].append(file.line_of(offset))
    return found


def problems(found: dict, baseline: dict) -> list[str]:
    out = []
    for rule in sorted(baseline.keys() - set(RULES)):
        out.append(f"{rule}: unknown rule in the baseline")
    for rule in RULES:
        known = baseline.get(rule, {})
        for rel in sorted(found[rule].keys() | known.keys()):
            lines = found[rule].get(rel, [])
            if rel not in known:
                out.append(f"{rel}: {rule}: missing baseline entry (lines {lines})")
                continue
            count, reason = known[rel]
            if not lines or len(lines) != count:
                out.append(f"{rel}: {rule}: {len(lines)} sites, the baseline has {count} (lines {lines})")
            elif not isinstance(reason, str) or not reason.strip():
                out.append(f"{rel}: {rule}: the baseline entry has no reason")
    return out


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--list", action="store_true", help="print each site")
    parser.add_argument("--write", action="store_true", help="write the counts and keep the reasons")
    args = parser.parse_args(argv)
    command = ["git", "ls-files", "-z", "crates/*/src/*.rs"]
    tracked = subprocess.run(command, cwd=args.root, capture_output=True, text=True, check=True).stdout
    found = scan(RustTree(args.root, [rel for rel in tracked.split("\0") if rel]))
    if args.list:
        for rule in RULES:
            for rel, lines in sorted(found[rule].items()):
                print(*(f"{rel}:{line}: {rule}" for line in lines), sep="\n")
        print({rule: sum(map(len, found[rule].values())) for rule in RULES})
        return 0
    path = args.root / BASELINE
    baseline = json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}
    if args.write:
        kept = {
            rule: {rel: [len(lines), baseline.get(rule, {}).get(rel, [0, ""])[1]] for rel, lines in sorted(found[rule].items())}
            for rule in RULES
        }
        path.write_text(json.dumps(kept, indent=2) + "\n", encoding="utf-8")
        return 0
    failed = problems(found, baseline)
    if failed:
        print(*failed, sep="\n", file=sys.stderr)
        return 1
    print("determinism-hygiene: all site counts and reasons match")
    return 0


if __name__ == "__main__":
    sys.exit(main())
