#!/usr/bin/env python3
"""Runs the Pandoc test suite against a program with the Pandoc command line.

See docs/PANDOC_TESTSUITE.md.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import suite as testsuite  # noqa: E402

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import oracle  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
EXCLUSIONS = os.path.join(HERE, "exclusions.json")
CLEANUP_SECONDS = 5.0
# The heap limit of the oracle (a Haskell program). On 2026-11-10 one oracle
# run used 22 GB and filled the swap space of the machine.
ORACLE_GHCRTS = "-M3g"
HEAP_EXHAUSTED = 251


class NoResult(Exception):
    """The oracle reached its heap limit, so the run gives nothing to compare."""


class Runner:
    """Runs the program as `pandoc` in the suite directory with a fixed environment.

    A runner with `ghcrts` runs the oracle: it gets that heap limit, and an
    exit at the limit raises `NoResult` instead of giving an outcome.
    """

    def __init__(self, program: str, suite: str, timeout: float, bin_dir: str, ghcrts: str | None = None):
        self.suite = suite
        self.timeout = timeout
        self.ghcrts = ghcrts
        self.pandoc = os.path.join(bin_dir, "pandoc")
        os.makedirs(bin_dir, exist_ok=True)
        os.symlink(os.path.abspath(program), self.pandoc)
        # Tests/Helpers.hs sets TMP and HOME to the test directory. TZ and
        # LC_ALL come from the conformance harness. SOURCE_DATE_EPOCH is
        # absent, because it adds a PDF trailer ID to LaTeX output.
        self.env = {
            "PATH": f"{bin_dir}:/usr/bin:/bin:/usr/sbin:/sbin",
            "TMP": ".",
            "HOME": "./",
            "LANG": "en_US.UTF-8",
            "LC_ALL": "en_US.UTF-8",
            "TZ": "UTC",
            # ADR 28: Weavon runs in Pandoc compat mode. Pandoc ignores the variable.
            "WEAVON_COMPAT": "pandoc",
        }
        if ghcrts:
            self.env["GHCRTS"] = ghcrts
        self.reference: Runner | None = None
        self.against_oracle: frozenset = frozenset()

    def execute(self, command, stdin: bytes) -> testsuite.Outcome:
        if isinstance(command, str):
            argv = ["/bin/sh", "-c", command]
        else:
            argv = [self.pandoc, *command]
        # A new session puts the program and all its children in one process
        # group, so that a timeout can stop all of them.
        process = subprocess.Popen(
            argv,
            cwd=self.suite,
            env=self.env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            start_new_session=True,
        )
        try:
            out, err = process.communicate(stdin, timeout=self.timeout)
        except subprocess.TimeoutExpired:
            return self.stop(process)
        if self.ghcrts and process.returncode == HEAP_EXHAUSTED:
            raise NoResult(f"no result: the oracle reached its heap limit (GHCRTS={self.ghcrts})")
        return testsuite.Outcome(process.returncode, out, err)

    def stop(self, process) -> testsuite.Outcome:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        try:
            out, err = process.communicate(timeout=CLEANUP_SECONDS)
        except subprocess.TimeoutExpired:
            # A process outside the group still holds a pipe. Give up on the output.
            for pipe in (process.stdout, process.stderr):
                pipe.close()
            process.wait(timeout=CLEANUP_SECONDS)
            out, err = b"", b""
        return testsuite.Outcome(-1, out or b"", err or b"", timed_out=True)

    def check(self, case) -> tuple:
        reference = self.reference.execute if self.reference else None
        try:
            if reference and case.id in self.against_oracle:
                return case.id, case.evaluate_against_oracle(self.execute, self.suite, reference)
            return case.id, case.evaluate(self.execute, self.suite, reference)
        except NoResult as error:
            return case.id, str(error)
        except Exception as error:  # one test must not stop the run
            return case.id, f"[tool] {type(error).__name__}: {error}"


NO_ORACLE = "not checked: the expected files need a reference program to read them (--oracle)"


def without_reference_cases(found):
    """Moves the cases that need a reference program to the unsupported groups."""
    kept = [case for case in found.cases if not case.needs_reference]
    counts = Counter(case.group for case in found.cases if case.needs_reference)
    unsupported = list(found.unsupported)
    unsupported += [testsuite.Unsupported(group, count, NO_ORACLE) for group, count in sorted(counts.items())]
    return testsuite.Discovery(kept, unsupported, found.title_by_id)


def load_exclusions(path: str) -> dict:
    if not os.path.exists(path):
        return {}
    with open(path, encoding="utf-8") as handle:
        return {item["id"]: item["reason"] for item in json.load(handle)["exclusions"]}


def load_baseline(path: str) -> list[str]:
    with open(path, encoding="utf-8") as handle:
        saved = json.load(handle)
    passing = saved.get("passing") if isinstance(saved, dict) else None
    if not isinstance(passing, list) or any(not isinstance(unit, str) for unit in passing):
        raise ValueError("The baseline file needs a list of passing unit identifiers")
    return passing


def summarize(found, results: dict, excluded: dict, program: str, text: str = "", oracle_version: str = "") -> dict:
    """The report of one run. Each test of the suite is in one of three counts:
    it passes, it fails, or it is skipped (excluded, or of a kind that the tool
    does not run). `failing` names each test that fails."""
    groups: dict = {}
    for case in found.cases:
        if not found.selects(text, case.id):
            continue
        totals = groups.setdefault(case.group, Counter())
        if case.id in results:
            totals["run"] += 1
            totals["pass" if results[case.id] is None else "fail"] += 1
        elif case.id in excluded:
            totals["excluded"] += 1
    unsupported: dict = {}
    for item in found.unsupported:
        unsupported.setdefault(item.group, []).append({"count": item.count, "reason": item.reason})
    run = sum(t["run"] for t in groups.values())
    passed = sum(t["pass"] for t in groups.values())
    excluded_count = sum(t["excluded"] for t in groups.values())
    unsupported_count = sum(item.count for item in found.unsupported)
    return {
        "oracle": oracle_version,
        "program": program,
        "totals": {
            "units": run + excluded_count + unsupported_count,
            "run": run,
            "pass": passed,
            "fail": run - passed,
            "skipped": excluded_count + unsupported_count,
            "excluded": excluded_count,
            "unsupported": unsupported_count,
        },
        "groups": {
            name: {key: totals[key] for key in ("run", "pass", "fail", "excluded")}
            for name, totals in sorted(groups.items())
        },
        "unsupported": dict(sorted(unsupported.items())),
        "passing": sorted(ident for ident, failure in results.items() if failure is None),
        "failing": sorted(ident for ident, failure in results.items() if failure is not None),
        "excluded_tests": {
            case.id: excluded[case.id]
            for case in found.cases
            if found.selects(text, case.id) and case.id in excluded and case.id not in results
        },
    }


def markdown_tables(report: dict) -> str:
    """The tables of docs/PANDOC_TESTSUITE.md for one run."""
    rows = ["| Group | Tests | Run | Pass | Excluded |", "|---|---:|---:|---:|---:|"]
    for name, t in report["groups"].items():
        rows.append(f"| `{name}` | {t['run'] + t['excluded']} | {t['run']} | {t['pass']} | {t['excluded']} |")
    rows += ["", "| Group | Tests | Reason |", "|---|---:|---|"]
    for name, items in report["unsupported"].items():
        for item in items:
            rows.append(f"| `{name}` | {item['count']} | {item['reason']} |")
    return "\n".join(rows)


def write_json(path: str, value) -> None:
    """Writes to a temporary file and renames it, so that an interrupted run
    never leaves the file missing or half written."""
    directory = os.path.dirname(os.path.abspath(path))
    handle, temporary = tempfile.mkstemp(prefix=".pandoc-testsuite-", suffix=".json", dir=directory)
    try:
        with os.fdopen(handle, "w", encoding="utf-8") as stream:
            json.dump(value, stream, indent=1, ensure_ascii=False)
            stream.write("\n")
        os.replace(temporary, path)
    except BaseException:
        os.unlink(temporary)
        raise


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pandoc", required=True, help="the program to test")
    parser.add_argument("--suite", required=True, help="the test/ directory of the Pandoc source tree")
    parser.add_argument(
        "--oracle",
        default=os.environ.get("WEAVON_ORACLE_PANDOC") or None,
        help="the reference Pandoc that reads the expected files of the reader tests "
        "(default: $WEAVON_ORACLE_PANDOC)",
    )
    parser.add_argument("--out", help="write the results as JSON to this file")
    parser.add_argument("--label", help="store the results under this key of the --out file and keep the other keys")
    parser.add_argument("--filter", default="", help="run only the tests whose id or title contains this text")
    parser.add_argument("--baseline", help="fail when a test of this baseline file does not pass")
    parser.add_argument("--write-baseline", help="write the identifiers of the passing tests to this file")
    parser.add_argument("--exclusions", default=EXCLUSIONS,
                        help="the file of the tests where the tree differs from the oracle. With --oracle, "
                        "these tests compare with the oracle output. Without it, they are skipped")
    parser.add_argument("--timeout", type=float, default=60.0, help="seconds for one test")
    parser.add_argument("--jobs", type=int, default=4, help="number of threads")
    parser.add_argument("--show-failures", action="store_true", help="print the difference for each failure")
    parser.add_argument("--tables", action="store_true", help="print the group tables in Markdown")
    args = parser.parse_args(argv)

    # The report names the oracle version. The oracle is the declared one.
    oracle_version = oracle.checked_oracle(args.oracle) if args.oracle else ""
    suite = os.path.abspath(args.suite)
    found = testsuite.discover(suite)
    if not args.oracle:
        unchecked = {case.id for case in found.cases if case.needs_reference and found.selects(args.filter, case.id)}
        found = without_reference_cases(found)
        if unchecked:
            print(f"{len(unchecked)} reader tests not checked: no reference program "
                  "(set --oracle or $WEAVON_ORACLE_PANDOC)")
    else:
        unchecked = set()
    excluded = load_exclusions(args.exclusions)
    # Read the baseline before the run: --write-baseline can name the same file.
    try:
        baseline = load_baseline(args.baseline) if args.baseline else None
    except (OSError, ValueError) as error:
        print(f"Cannot read the baseline file {args.baseline}\n{error}", file=sys.stderr)
        return 2
    # Without the oracle, the tests of the exclusions file have nothing to compare with.
    selected = [c for c in found.cases if found.selects(args.filter, c.id) and (args.oracle or c.id not in excluded)]

    bin_dir = tempfile.mkdtemp(prefix="pandoc-testsuite-")
    started = time.monotonic()
    try:
        is_oracle = bool(args.oracle) and os.path.realpath(args.pandoc) == os.path.realpath(args.oracle)
        runner = Runner(args.pandoc, suite, args.timeout, os.path.join(bin_dir, "program"),
                        ghcrts=ORACLE_GHCRTS if is_oracle else None)
        if args.oracle:
            runner.reference = Runner(args.oracle, suite, args.timeout, os.path.join(bin_dir, "oracle"),
                                      ghcrts=ORACLE_GHCRTS)
            runner.against_oracle = frozenset(excluded)
        with ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
            results = dict(pool.map(runner.check, selected))
    finally:
        shutil.rmtree(bin_dir, ignore_errors=True)

    report = summarize(found, results, excluded, os.path.basename(args.pandoc), args.filter, oracle_version)
    for ident, failure in sorted(results.items()):
        if failure is not None:
            print(f"FAIL {ident}")
            if args.show_failures:
                print("    " + failure.replace("\n", "\n    "))
    for ident, reason in report["excluded_tests"].items():
        print(f"SKIPPED {ident} ({reason})")
    for name, totals in report["groups"].items():
        print(f"{name}: {totals['pass']}/{totals['run']} pass, {totals['excluded']} excluded")
    totals = report["totals"]
    # The three counts add up to the number of tests.
    print(
        f"total: {totals['units']} tests: {totals['pass']} pass, {totals['fail']} fail, "
        f"{totals['skipped']} skipped ({totals['excluded']} excluded, {totals['unsupported']} unsupported) "
        f"({time.monotonic() - started:.0f} s)"
    )

    if args.tables:
        print(markdown_tables(report))

    keeps_passing = baseline is None or set(baseline).issubset(report["passing"])

    def can_write(path: str | None, keeps_baseline: bool) -> bool:
        if not path:
            return False
        if not keeps_baseline and args.baseline and os.path.exists(path) and os.path.samefile(path, args.baseline):
            print(f"Kept the baseline file {path}")
            return False
        return True

    if can_write(args.out, keeps_passing and args.label != "passing"):
        if args.label:
            stored = {}
            if os.path.exists(args.out):
                with open(args.out, encoding="utf-8") as handle:
                    stored = json.load(handle)
            stored[args.label] = report
            write_json(args.out, dict(sorted(stored.items())))
        else:
            write_json(args.out, report)
    if can_write(args.write_baseline, keeps_passing):
        write_json(args.write_baseline, {"oracle": report["oracle"], "program": report["program"],
                                         "passing": report["passing"]})

    if baseline is not None:
        missing = [i for i in baseline if found.selects(args.filter, i) and (args.oracle or i not in excluded) and results.get(i, "") is not None]
        for ident in missing:
            reason = " (not checked: no reference program)" if ident in unchecked else ""
            print(f"REGRESSION {ident}{reason}")
        if missing:
            print(f"{len(missing)} tests of the baseline do not pass")
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
