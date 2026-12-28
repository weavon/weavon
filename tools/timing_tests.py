#!/usr/bin/env python3
"""Run each Rust test that holds a WEAVON_TIMING block, with the variable set.

`tools/wallclock_tests.py` keeps each real time limit inside the block
`if std::env::var_os("WEAVON_TIMING").is_some() { ... }`. This tool finds the
tests that reach such a block (the test itself, or a test of the same file
that calls a guarded helper), runs them one at a time with `WEAVON_TIMING=1`,
and runs a failed test again up to `--attempts` times in total.

A package runs with the Cargo profile `test`. A package with a limit that
applies to optimized code names its profile in `Cargo.toml`:

    [package.metadata.timing]
    profile = "release"

A test fails the check when it fails each attempt. A guarded test that no
run executes (no match, or only `ignored`) also fails the check, because a
time limit that no run executes is a dead check.
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

import wallclock_tests  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
RESULT = re.compile(r"^test (?P<path>\S+) \.\.\. (?P<verdict>ok|FAILED|ignored)\b", re.MULTILINE)
MESSAGE = re.compile(r"^---- (?P<path>\S+) stdout ----\n(?P<text>.*?)(?=^---- \S+ stdout ----$|^failures:$)", re.MULTILINE | re.DOTALL)
MESSAGE_LIMIT = 4000


@dataclass
class Package:
    name: str
    profile: str
    tests: set[str] = field(default_factory=set)


def read_package(crate_dir: Path) -> Package:
    with open(crate_dir / "Cargo.toml", "rb") as handle:
        package = tomllib.load(handle)["package"]
    return Package(package["name"], package.get("metadata", {}).get("timing", {}).get("profile", "test"))


def guarded_tests(root: Path) -> dict[str, Package]:
    guards: list[wallclock_tests.GuardedAssert] = []
    wallclock_tests.scan(root, guards)
    guarded_by_file: dict[str, set[str]] = {}
    for guard in guards:
        guarded_by_file.setdefault(guard.path, set()).add(guard.name)
    packages: dict[str, Package] = {}
    for rel, names in sorted(guarded_by_file.items()):
        code = wallclock_tests.strip_comments_and_strings((root / rel).read_text(encoding="utf-8"))
        funcs = wallclock_tests.functions(code)
        reached = set(names)
        while True:
            callers = {
                f.name
                for f in funcs
                if f.name not in reached
                and any(re.search(rf"(?<![.\w]){re.escape(name)}\s*\(", f.body) for name in reached)
            }
            if not callers:
                break
            reached |= callers
        package = read_package(root / Path(rel).parts[0] / Path(rel).parts[1])
        tests = packages.setdefault(package.name, package).tests
        tests |= {f.name for f in funcs if f.is_test and f.name in reached}
    return packages


@dataclass
class Run:
    verdicts: dict[str, str]
    messages: dict[str, str]


def run_tests(root: Path, package: Package, filters: list[str], exact: bool = False) -> Run:
    argv = ["cargo", "test", "--locked", "--no-fail-fast", "--profile", package.profile, "-p", package.name]
    argv += ["--", "--test-threads=1"]
    if exact:
        argv.append("--exact")
    env = dict(os.environ, WEAVON_TIMING="1")
    proc = subprocess.run(argv + filters, cwd=root, env=env, capture_output=True, text=True)
    verdicts = {m.group("path"): m.group("verdict") for m in RESULT.finditer(proc.stdout)}
    if proc.returncode != 0 and not any(v == "FAILED" for v in verdicts.values()):
        sys.stderr.write(proc.stdout[-4000:] + proc.stderr[-4000:])
        raise RuntimeError(f"cargo test -p {package.name} exited {proc.returncode} with no failed test")
    return Run(verdicts, {m.group("path"): m.group("text").strip() for m in MESSAGE.finditer(proc.stdout)})


@dataclass
class Outcome:
    problems: list[str] = field(default_factory=list)
    passed_on_retry: list[str] = field(default_factory=list)
    run: int = 0


def check_package(root: Path, package: Package, attempts: int) -> Outcome:
    filters = sorted(package.tests)
    first = run_tests(root, package, filters)
    verdicts = first.verdicts
    outcome = Outcome(run=sum(1 for v in verdicts.values() if v != "ignored"))
    for name in filters:
        ran = [p for p, v in verdicts.items() if p.rsplit("::", 1)[-1] == name and v != "ignored"]
        if not ran:
            outcome.problems.append(f"{package.name}: {name}: no run executes this guarded test (dead timing check)")
    for path in sorted(p for p, v in verdicts.items() if v == "FAILED"):
        last = first
        for _ in range(attempts - 1):
            last = run_tests(root, package, [path], exact=True)
            if last.verdicts.get(path) == "ok":
                outcome.passed_on_retry.append(f"{package.name}: {path}")
                break
        else:
            outcome.problems.append(
                f"{package.name}: {path}: failed {attempts} of {attempts} attempts\n"
                f"{last.messages.get(path, '')[-MESSAGE_LIMIT:]}"
            )
    return outcome


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--attempts", type=int, default=3, help="runs of a failed test before it fails the check")
    parser.add_argument("--list", action="store_true", help="print the guarded tests by package and stop")
    parser.add_argument("--package", action="append", help="check only this package (repeatable)")
    args = parser.parse_args(argv)
    packages = guarded_tests(args.root)
    if args.package:
        packages = {name: p for name, p in packages.items() if name in args.package}
    if args.list:
        for package in packages.values():
            for name in sorted(package.tests):
                print(f"{package.name}\t{name}")
        return 0
    total = Outcome()
    for package in packages.values():
        outcome = check_package(args.root, package, args.attempts)
        total.problems += outcome.problems
        total.passed_on_retry += outcome.passed_on_retry
        total.run += outcome.run
    problems, retried, run = total.problems, total.passed_on_retry, total.run
    for item in retried:
        print(f"RETRIED {item}: passed after a failed attempt")
    for item in problems:
        print(f"FAIL {item}")
    guarded = sum(len(p.tests) for p in packages.values())
    print(f"timing-tests: {guarded} guarded tests in {len(packages)} packages, {run} tests run, "
          f"{len(retried)} passed on a later attempt, {len(problems)} problems", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
