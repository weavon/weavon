#!/usr/bin/env python3
"""Measure the metrics of tools/measure/metrics.toml and append rows to the scoreboard.

Usage: measure.py [--suite NAME ...] [--quick] [--item ID] [--stream NAME]
                  [--filter TEXT] [--no-build]

Steps: refuse to start with less than 15 GB free on the drive; wait for
one of the 2 measurement slots of the machine; build weavon-cli and
weavon-harness (unless --no-build); copy the programs once for the whole
run (read-only, with their SHA-256); run the command of each selected
suite; write the evidence of each suite to
$WEAVON_RUNS/measure/<utc>-<sha12>/<suite>.json (fields rows, passing,
passing_by_metric, failing, failing_by_metric, no_result, unstable,
oracle_limit, no_input, programs, duration_s); append one row for
each metric to spec/scoreboard/<stream>.tsv; print each row with its change
against the previous row of the same metric; when each suite ran, write the
manifest run.json (utc, end, commit, dirty, item, stream, suites, rows) into
the evidence folder.

Default suites: each suite with an active metric. --quick: the harness suite
(harness.* and caps.*). Default stream: current branch name (sanitized). A run
with --filter is a diagnostic: it writes evidence but no row, because its TOTAL
is not the TOTAL of the metric. Rows that are older than the newest correction
of their metric (spec/corrections.tsv) do not count as the best earlier row.

Exit code: 0; 1 when a metric fell below the best earlier clean row of the
same stream with the same TOTAL; 2 when the run was refused or a tool failed
(the rows of the other suites are still written).
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import importlib.util
import json
import os
import re
import shlex
import shutil
import subprocess
import tempfile
import sys
import time
import tomllib
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Callable, Iterator

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import paths as repo_paths  # noqa: E402

METRICS_FILE = Path(__file__).resolve().with_name("metrics.toml")
SPEC = ROOT / "spec"
SCOREBOARD = SPEC / "scoreboard"
CORRECTIONS_FILE = SPEC / "corrections.tsv"
HEADER = ("utc", "commit", "dirty", "item", "metric", "pass", "total", "tool", "evidence")
STATUSES = ("active", "to-build", "external")
ENV_PLACEHOLDERS = {
    "oracle": "WEAVON_ORACLE_PANDOC",
    "pandoc_src": "WEAVON_PANDOC_SRC",
    "corpus": "WEAVON_CORPUS",
}
MIN_FREE_BYTES = 15 * 10**9
MEASURE_SLOTS = 2
SLOT_ENV = "WEAVON_MEASURE_SLOT"
SLOT_WAIT_S = 5.0


def read_tsv(path: Path) -> list[dict[str, str]]:
    """Read a tab-separated file with a header line into a list of dicts."""
    if not path.exists():
        return []
    lines = [line for line in path.read_text(encoding="utf-8").splitlines()
             if line.strip() and not line.startswith("#")]
    if not lines:
        return []
    header = lines[0].split("\t")
    return [dict(zip(header, line.split("\t"))) for line in lines[1:]]


def cutoffs(correction_rows: list[dict[str, str]]) -> dict[str, str]:
    """Newest correction timestamp for each corrected metric."""
    latest: dict[str, str] = {}
    for row in correction_rows:
        metric, utc = row.get("metric", ""), row.get("utc", "")
        if metric and utc and utc > latest.get(metric, ""):
            latest[metric] = utc
    return latest


def row_counts(row: dict[str, str], cut: dict[str, str]) -> bool:
    """True when the row is newer than any recorded correction of its metric."""
    limit = cut.get(row.get("metric", ""))
    return limit is None or row.get("utc", "") > limit


class ToolError(Exception):
    """A measurement tool failed, so its suite has no rows."""


@dataclass(frozen=True)
class Metric:
    key: str
    suite: str
    status: str
    command: str
    pass_rule: str
    total_rule: str


@dataclass(frozen=True)
class Row:
    utc: str
    commit: str
    dirty: str
    item: str
    metric: str
    passed: int
    total: int
    tool: str
    evidence: str

    def fields(self) -> tuple[str, ...]:
        return (self.utc, self.commit, self.dirty, self.item, self.metric,
                str(self.passed), str(self.total), self.tool, self.evidence)

    def line(self) -> str:
        return "\t".join(self.fields()) + "\n"

    def as_dict(self) -> dict[str, str]:
        """The row in the form of hooks/experiments.py (the TSV field names)."""
        return dict(zip(HEADER, self.fields()))


# The classes of a unit (plan/SPEC.md, 3.11). PASS counts the class pass;
# TOTAL counts pass and fail. The other classes are reported apart.
PASS, FAIL, UNSTABLE, ORACLE_LIMIT, NO_INPUT = "pass", "fail", "unstable", "oracle_limit", "no_input"


@dataclass(frozen=True)
class Unit:
    """One unit of a suite run: its class and the metrics that it counts in."""

    id: str
    cls: str
    metrics: tuple[str, ...]
    no_result: bool = False


@dataclass
class Counts:
    """The result of one suite run: PASS and TOTAL of each metric, and the unit lists of each class.

    `no_result` lists the units of class fail where Weavon gave no result.
    `passing` (the units of class pass), `passing_by_metric` and
    `failing_by_metric` (the passing and the failing units of each metric) are
    None when the parser did not use `Counts.of`: the gate then has no unit
    list to compare, and `ops next` no metric.
    """

    rows: dict[str, tuple[int, int]] = field(default_factory=dict)
    failing: list[str] = field(default_factory=list)
    no_result: list[str] = field(default_factory=list)
    unstable: list[str] = field(default_factory=list)
    oracle_limit: list[str] = field(default_factory=list)
    no_input: list[str] = field(default_factory=list)
    passing: list[str] | None = None
    passing_by_metric: dict[str, list[str]] | None = None
    failing_by_metric: dict[str, list[str]] | None = None

    @classmethod
    def of(cls, units: list[Unit], metrics: tuple[str, ...]) -> Counts:
        counts = cls(rows={key: (0, 0) for key in metrics}, passing=[],
                     passing_by_metric={key: [] for key in metrics},
                     failing_by_metric={key: [] for key in metrics})
        lists = {PASS: counts.passing, FAIL: counts.failing, UNSTABLE: counts.unstable,
                 ORACLE_LIMIT: counts.oracle_limit, NO_INPUT: counts.no_input}
        for unit in units:
            if unit.cls in (PASS, FAIL):
                for key in unit.metrics:
                    passed, total = counts.rows[key]
                    counts.rows[key] = (passed + (unit.cls == PASS), total + 1)
                    (counts.passing_by_metric if unit.cls == PASS else counts.failing_by_metric)[key].append(unit.id)
            lists[unit.cls].append(unit.id)
            if unit.no_result:
                counts.no_result.append(unit.id)
        return counts


@dataclass(frozen=True)
class SuiteResult:
    suite: str
    counts: Counts
    tool: str
    evidence: Path
    duration_s: float


# The parsers: each reads the raw output of its suite command from the evidence folder.

HARNESS_KINDS = {"read": "harness.read", "write": "harness.write", "e2e": "harness.e2e", "cmd": "harness.cmd"}
HARNESS_CLASSES = {"pass": PASS, "fail": FAIL, "no_result": FAIL, "not_recorded": FAIL, "skipped": NO_INPUT}
CAPS = {
    "caps.options": ("options", "options.json"),
}


def read_json(path: Path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise ToolError(f"cannot read {path}: {error}") from error


def inventory_names(path: Path) -> list[str]:
    """The names of an inventory list; an option is named by its first long name."""
    return [item["long"][0] if isinstance(item, dict) else item for item in read_json(path)]


def check_sum(suite: str, units: list[Unit], expected: int) -> None:
    if len(units) != expected:
        raise ToolError(f"{suite}: the classes hold {len(units)} units, but the report has {expected}")


def harness_counts(evidence: Path, log: str) -> Counts:
    report = read_json(evidence / "harness-report.json")
    units = []
    for unit in report["units"]:
        ident, status = unit["id"], unit["status"]
        kind = ident.rpartition("#")[2].partition(":")[0]
        units.append(Unit(ident, HARNESS_CLASSES[status], ("harness.units", HARNESS_KINDS[kind]),
                          status == "no_result"))
    check_sum("harness", units, report["summary"]["units"])
    counts = Counts.of(units, ("harness.units", *HARNESS_KINDS.values()))
    matrix_path = evidence / "capabilities.json"
    if matrix_path.exists():
        matrix = read_json(matrix_path)
        for key, (section, inventory) in CAPS.items():
            names = inventory_names(ROOT / "spec" / "inventory" / inventory)
            passing = sum(matrix[section].get(name, {}).get("status") == "passing" for name in names)
            counts.rows[key] = (passing, len(names))
    return counts


PANDOC_GROUPS = {"command": "suite.pandoc.command", "old": "suite.pandoc.old", "readers": "suite.pandoc.readers"}
# Failure texts of tools/pandoc-testsuite/run.py where the oracle gave no result.
PANDOC_ORACLE_LIMIT = ("no result: the oracle", "timeout (expected)", "timeout (--list-extensions")


def pandoc_counts(evidence: Path, log: str) -> Counts:
    report = read_json(evidence / "pandoc-report.json")

    def unit(ident: str, cls: str, no_result: bool = False) -> Unit:
        return Unit(ident, cls, ("suite.pandoc", PANDOC_GROUPS[ident.partition("/")[0]]), no_result)

    units = [unit(ident, PASS) for ident in report["passing"]]
    lines = log.splitlines()
    for index, line in enumerate(lines):
        if line.startswith("FAIL "):
            reason = lines[index + 1].strip() if index + 1 < len(lines) else ""
            if reason.startswith(PANDOC_ORACLE_LIMIT):
                units.append(unit(line[5:], ORACLE_LIMIT))
            else:
                units.append(unit(line[5:], FAIL, reason.startswith("timeout")))
    check_sum("pandoc", units, report["totals"]["run"])
    return Counts.of(units, ("suite.pandoc", *PANDOC_GROUPS.values()))


CORPUS_TARGETS = ("json", "html", "markdown")
CORPUS_ORACLE_LIMIT = ("oracle timeout", "error oracle")
CORPUS_NO_RESULT = ("timeout", "error program")


def corpus_counts(evidence: Path, log: str) -> Counts:
    report = read_json(evidence / "corpus-report.json")
    units = []
    for ident, status in sorted(report["results"].items()):
        cls = PASS if status == "pass" else ORACLE_LIMIT if status in CORPUS_ORACLE_LIMIT else FAIL
        target = ident.rpartition(":")[2]
        units.append(Unit(ident, cls, ("corpus.units", f"corpus.{target}"), status in CORPUS_NO_RESULT))
    check_sum("corpus", units, report["totals"]["units"])
    return Counts.of(units, ("corpus.units", *(f"corpus.{target}" for target in CORPUS_TARGETS)))


@dataclass(frozen=True)
class Runner:
    """`exits`: the exit codes of the suite command after which `parse` reads its report. A command
    that reports failed units with a nonzero exit (the gate: 1) lists that code; any other code is a
    tool error."""

    parse: Callable[[Path, str], Counts]
    filter_option: str
    tool_dir: str
    exits: tuple[int, ...] = (0,)


RUNNERS = {
    "harness": Runner(harness_counts, "--filter", "crates/weavon-harness"),
    "pandoc": Runner(pandoc_counts, "--filter", "tools/pandoc-testsuite"),
    "corpus": Runner(corpus_counts, "--only", "tools/corpus"),
}

# A new suite is a new file in tools/measure/suites/NAME.py defining
# make_runner(measure) -> Runner, with its [[metric]] entries in
# tools/measure/metrics.d/NAME.toml.
SUITES_DIR = Path(__file__).resolve().with_name("suites")
METRICS_DIR = Path(__file__).resolve().with_name("metrics.d")


def plugin_files(folder: Path, pattern: str) -> list[Path]:
    return sorted(p for p in folder.glob(pattern) if not p.name.startswith(("._", "_")))


def load_suites() -> None:
    import importlib.util

    for path in plugin_files(SUITES_DIR, "*.py"):
        if path.stem in RUNNERS:
            raise ToolError(f"{path}: the suite {path.stem} exists already")
        spec = importlib.util.spec_from_file_location(f"measure_suite_{path.stem}", path)
        if spec is None or spec.loader is None:
            raise ToolError(f"{path}: cannot load the suite module")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        RUNNERS[path.stem] = module.make_runner(sys.modules[__name__])


def read_registry(path: Path, overlays: list[Path]) -> dict[str, Metric]:
    """Reads the entries of `path` and of the overlay files: unique keys and a known status.

    An overlay entry (metrics.d) may replace a "to-build" entry of `path`."""
    entries = []
    for source in [path, *overlays]:
        try:
            entries += [(source, e) for e in tomllib.loads(source.read_text(encoding="utf-8"))["metric"]]
        except (OSError, ValueError, KeyError) as error:
            raise ToolError(f"{source}: {error}") from error
    metrics: dict[str, Metric] = {}
    for source, entry in entries:
        try:
            metric = Metric(entry["key"], entry["suite"], entry["status"], entry["command"],
                            entry["pass"], entry["total"])
        except KeyError as error:
            raise ToolError(f"{source}: an entry has no field {error}") from error
        if metric.key in metrics and not (source != path and metrics[metric.key].status == "to-build"):
            raise ToolError(f"{source}: the key {metric.key} is listed two times")
        if metric.status not in STATUSES:
            raise ToolError(f"{source}: {metric.key} has the status {metric.status!r}, not one of {STATUSES}")
        metrics[metric.key] = metric
    return metrics


def load_metrics(path: Path | None = None) -> dict[str, Metric]:
    """Reads and checks the registry: unique keys, known status, a runner and one command per suite."""
    path = path or METRICS_FILE
    if path == METRICS_FILE and not any(name not in ("harness", "pandoc", "corpus") for name in RUNNERS):
        load_suites()
    metrics = read_registry(path, plugin_files(METRICS_DIR, "*.toml") if path == METRICS_FILE else [])
    commands: dict[str, str] = {}
    for metric in metrics.values():
        if metric.status != "active":
            continue
        if metric.suite not in RUNNERS:
            raise ToolError(f"{path}: {metric.key} is active, but measure.py has no runner for suite {metric.suite}")
        if commands.setdefault(metric.suite, metric.command) != metric.command:
            raise ToolError(f"{path}: the active metrics of suite {metric.suite} have different commands")
    return metrics


def tree_registry(autobuild: Path) -> dict[str, Metric]:
    """The registry of the tree whose tool folder is `autobuild`, with no runner check (for ops)."""
    return read_registry(autobuild / "metrics.toml", plugin_files(autobuild / "metrics.d", "*.toml"))


def active_suites(metrics: dict[str, Metric]) -> list[str]:
    return sorted({m.suite for m in metrics.values() if m.status == "active"})


def run_captured(argv: list[str]) -> subprocess.CompletedProcess[str]:
    try:
        return subprocess.run(argv, cwd=ROOT, capture_output=True, text=True)
    except OSError as error:
        raise ToolError(str(error)) from error


def git(*args: str) -> str:
    done = run_captured(["git", *args])
    if done.returncode != 0:
        raise ToolError(f"git {' '.join(args)}: {done.stderr.strip()}")
    return done.stdout.strip()


def tool_version(name: str, directory: str) -> str:
    try:
        tree = git("rev-parse", f"HEAD:{directory}")[:12]
    except ToolError:
        return f"{name}@unversioned"
    changed = git("status", "--porcelain", "--", directory)
    return f"{name}@{tree}" + ("+dirty" if changed else "")


def target_dir() -> Path:
    return repo_paths.cargo_target_dir(root=ROOT)


PROGRAMS = {"weavon": "weavon", "harness": "weavon-harness"}


@dataclass(frozen=True)
class Programs:
    """The read-only copies of one run: the path and the SHA-256 of each program."""

    paths: dict[str, str]
    sha256: dict[str, str]


def programs_named(commands: list[str]) -> list[str]:
    return [name for name in PROGRAMS if any(f"{{{name}}}" in command for command in commands)]


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


@contextlib.contextmanager
def program_snapshot(names: list[str]) -> Iterator[Programs]:
    """Copies the named debug programs once into a new folder of $TMPDIR, for all suites of one run.

    A cargo command in the same target folder rewrites the programs in place
    (exFAT has no hard links), and a run of a half-written program gives a
    false result. The copies make each suite of the run use the same programs,
    and the SHA-256 in the evidence names them. exFAT ignores the read-only
    mode, so the end of the run hashes the copies again and refuses a change.
    """
    folder = Path(tempfile.mkdtemp(prefix="weavon-measure-"))
    try:
        paths, hashes = {}, {}
        suffix = repo_paths.exe_suffix()
        for name in names:
            exe_name = f"{PROGRAMS[name]}{suffix}"
            source = target_dir() / "debug" / exe_name
            copy = folder / exe_name
            try:
                shutil.copy2(source, copy)
            except OSError as error:
                raise ToolError(f"cannot copy {source}: {error}. Build it: cargo build -p weavon-cli -p weavon-harness")
            copy.chmod(0o555)
            paths[name], hashes[name] = str(copy), file_sha256(copy)
        yield Programs(paths, hashes)
        changed = [name for name in names if file_sha256(Path(paths[name])) != hashes[name]]
        if changed:
            raise ToolError(f"the copy of {', '.join(changed)} changed during the run, so its results are not used")
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def placeholders(evidence: Path, programs: dict[str, str]) -> dict[str, str]:
    values = {"python": sys.executable, "evidence": str(evidence), **programs}
    for name, variable in ENV_PLACEHOLDERS.items():
        if os.environ.get(variable):
            values[name] = os.environ[variable]
    return values


def suite_argv(command: str, evidence: Path, programs: dict[str, str], runner: Runner,
               text: str | None) -> list[str]:
    values = placeholders(evidence, programs)
    argv = []
    for token in shlex.split(command):
        try:
            argv.append(token.format(**values))
        except KeyError as missing:
            raise ToolError(f"set {ENV_PLACEHOLDERS.get(missing.args[0], missing.args[0])}") from None
    if text is not None:
        if "--matrix" in argv:
            # The harness writes the matrix only for the whole suite.
            at = argv.index("--matrix")
            del argv[at:at + 2]
        argv += [runner.filter_option, text]
    return argv


def suite_command(suite: str, metrics: dict[str, Metric]) -> str:
    active = sorted(k for k, m in metrics.items() if m.suite == suite and m.status == "active")
    if not active:
        raise ToolError(f"suite {suite} has no active metric in {METRICS_FILE.name}")
    return metrics[active[0]].command


def run_suite(suite: str, metrics: dict[str, Metric], evidence: Path, programs: Programs,
              text: str | None = None) -> SuiteResult:
    """Runs the command of `suite` with the programs of the run, parses its output, and writes
    `<suite>.json` into `evidence`."""
    runner = RUNNERS[suite]
    command = suite_command(suite, metrics)
    active = sorted(k for k, m in metrics.items() if m.suite == suite and m.status == "active")
    log_path = evidence / f"{suite}.log"
    started = time.monotonic()
    with open(log_path, "w", encoding="utf-8") as log:
        argv = suite_argv(command, evidence, programs.paths, runner, text)
        try:
            code = subprocess.run(argv, cwd=ROOT, stdout=log, stderr=subprocess.STDOUT).returncode
        except OSError as error:
            raise ToolError(f"{suite}: {argv[0]}: {error}") from error
    duration = time.monotonic() - started
    log_text = log_path.read_text(encoding="utf-8", errors="replace")
    if code not in runner.exits:
        tail = "\n".join(log_text.splitlines()[-5:])
        raise ToolError(f"{suite}: exit code {code} (log {log_path}):\n{tail}")
    try:
        counts = runner.parse(evidence, log_text)
    except (KeyError, TypeError, IndexError, AttributeError) as error:
        raise ToolError(f"{suite}: unexpected output ({error!r}); see {evidence}") from error
    unknown = set(counts.rows) - set(active)
    missing = set(active) - set(counts.rows)
    if unknown or (missing and text is None):
        raise ToolError(f"{suite}: rows {sorted(unknown)} are not active in metrics.toml, "
                        f"and active metrics {sorted(missing)} have no row")
    tool = tool_version(suite, runner.tool_dir)
    record = {
        "suite": suite, "command": argv, "filter": text, "tool": tool,
        "programs": {name: programs.sha256[name] for name in programs_named([command])},
        "rows": [{"metric": k, "pass": p, "total": t} for k, (p, t) in sorted(counts.rows.items())],
        "failing": counts.failing, "failing_by_metric": counts.failing_by_metric,
        "no_result": counts.no_result, "unstable": counts.unstable,
        "oracle_limit": counts.oracle_limit, "no_input": counts.no_input, "passing": counts.passing,
        "passing_by_metric": counts.passing_by_metric,
        "duration_s": round(duration, 1),
    }
    path = evidence / f"{suite}.json"
    path.write_text(json.dumps(record, indent=1) + "\n", encoding="utf-8")
    return SuiteResult(suite, counts, tool, path, duration)


def build() -> None:
    done = run_captured(["cargo", "build", "--quiet", "-p", "weavon-cli", "-p", "weavon-harness"])
    if done.returncode != 0:
        raise ToolError(f"cargo build failed:\n{done.stderr[-2000:]}")


def read_rows(path: Path) -> list[Row]:
    if not path.exists():
        return []
    lines = [line for line in path.read_text(encoding="utf-8").splitlines()
             if line.strip() and not line.startswith("#")]
    if not lines:
        return []
    header = lines[0].split("\t")
    rows = []
    for line in lines[1:]:
        value = dict(zip(header, line.split("\t")))
        try:
            rows.append(Row(value["utc"], value["commit"], value["dirty"], value["item"], value["metric"],
                            int(value["pass"]), int(value["total"]), value["tool"], value["evidence"]))
        except (KeyError, ValueError):
            continue
    return rows


def append_rows(path: Path, rows: list[Row]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    text = "".join(row.line() for row in rows)
    if not path.exists() or path.stat().st_size == 0:
        text = "\t".join(HEADER) + "\n" + text
    # One write on an append-only descriptor, so that two writers do not mix lines.
    descriptor = os.open(path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
    try:
        os.write(descriptor, text.encode("utf-8"))
    finally:
        os.close(descriptor)


def best_pass(history: list[Row], metric: str, total: int) -> int | None:
    """The best PASS of the clean rows of `metric` with the same TOTAL. A dirty row is an experiment."""
    values = [r.passed for r in history if r.metric == metric and r.total == total and r.dirty == "no"]
    return max(values) if values else None


def describe(row: Row, history: list[Row]) -> tuple[str, bool]:
    """The printed line of a new row, and True when it fell below the best earlier clean row."""
    same = [r for r in history if r.metric == row.metric]
    text = f"{row.metric:24} {row.passed}/{row.total}"
    if not same:
        text += "  (first row)"
    elif same[-1].total == row.total:
        text += f"  ({row.passed - same[-1].passed:+d} against {same[-1].passed}/{same[-1].total})"
    else:
        text += f"  (TOTAL changed: previous row {same[-1].passed}/{same[-1].total})"
    best = best_pass(history, row.metric, row.total)
    fell = best is not None and row.passed < best
    if fell:
        text += f"  FELL below the best clean row {best}/{row.total}"
    return text, fell


def default_stream(branch: str) -> str | None:
    if not branch or branch == "HEAD":
        return None
    sanitized = re.sub(r"[^A-Za-z0-9._-]+", "_", branch).strip("._-")
    return sanitized or None


def new_evidence_dir(kind: str, sha: str) -> tuple[str, Path]:
    runs = runs_folder()
    while True:
        now = datetime.now(timezone.utc)
        path = runs / kind / f"{now:%Y%m%dT%H%M%SZ}-{sha[:12]}"
        try:
            path.mkdir(parents=True)
            return now.strftime("%Y-%m-%dT%H:%M:%SZ"), path
        except FileExistsError:
            time.sleep(1)


def corrections() -> list[dict[str, str]]:
    return read_tsv(CORRECTIONS_FILE)


def counted(history: list[Row]) -> list[Row]:
    """The rows that the newest correction of their metric did not make obsolete."""
    cut = cutoffs(corrections())
    return [row for row in history if row_counts(row.as_dict(), cut)]


def all_rows() -> list[dict[str, str]]:
    """The rows of each scoreboard stream."""
    return [row.as_dict() for path in plugin_files(SCOREBOARD, "*.tsv") for row in read_rows(path)]


def runs_folder() -> Path:
    runs = os.environ.get("WEAVON_RUNS")
    if runs:
        return Path(runs)
    return repo_paths.env_dir() / "runs"


def check_free_disk(path: Path) -> None:
    """Refuse to start when the drive has less than MIN_FREE_BYTES free."""
    free = shutil.disk_usage(path if path.exists() else ROOT).free
    if free < MIN_FREE_BYTES:
        raise ToolError(f"{free / 1e9:.0f} GB free on the drive (a measurement needs {MIN_FREE_BYTES / 1e9:.0f} GB)")


def slots_folder() -> Path:
    return repo_paths.env_dir() / "tmp" / "slots"


def slot_is_stale(slot: Path) -> bool:
    """A slot whose process ended. A slot with no PID file yet is stale only after 60 seconds."""
    try:
        pid = int((slot / "pid").read_text().strip())
    except (OSError, ValueError):
        try:
            return time.time() - slot.stat().st_mtime > 60
        except OSError:
            return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return True
    except OSError:
        return False
    return False


MIN_FREE_MEMORY_PERCENT = 25


def free_memory_percent() -> int:
    """The free memory of the machine in percent (macOS memory_pressure); 100 when unknown."""
    try:
        out = subprocess.run(["memory_pressure"], capture_output=True, text=True, timeout=20).stdout
    except (OSError, subprocess.SubprocessError):
        return 100
    match = re.search(r"free percentage: (\d+)%", out)
    return int(match.group(1)) if match else 100


def take_slot() -> Path | None:
    # Several measurements can each stay below the watchdog limit and still
    # fill the memory together, so a new one waits for free memory.
    if free_memory_percent() < MIN_FREE_MEMORY_PERCENT:
        return None
    folder = slots_folder()
    folder.mkdir(parents=True, exist_ok=True)
    for number in range(1, MEASURE_SLOTS + 1):
        slot = folder / f"measure-{number}"
        try:
            slot.mkdir()
        except FileExistsError:
            if slot_is_stale(slot):
                shutil.rmtree(slot, ignore_errors=True)
            continue
        (slot / "pid").write_text(f"{os.getpid()}\n", encoding="utf-8")
        return slot
    return None


@contextlib.contextmanager
def measurement_slot() -> Iterator[str]:
    """One of the MEASURE_SLOTS measurement slots of the machine (a folder slots/measure-N with
    the PID of its holder). A child process of a holder ($WEAVON_MEASURE_SLOT is set) uses the
    slot of its parent, so a gate that measures inside a measurement does not wait for itself."""
    if os.environ.get(SLOT_ENV):
        yield os.environ[SLOT_ENV]
        return
    waited = False
    while (slot := take_slot()) is None:
        if not waited:
            print(f"measure: waits for a measurement slot ({MEASURE_SLOTS} for the machine, in {slots_folder()})",
                  file=sys.stderr, flush=True)
            waited = True
        time.sleep(SLOT_WAIT_S)
    os.environ[SLOT_ENV] = slot.name
    try:
        yield slot.name
    finally:
        os.environ.pop(SLOT_ENV, None)
        shutil.rmtree(slot, ignore_errors=True)


def quick_suites(_item: str, _metrics: dict[str, Metric]) -> list[str]:
    return ["harness"]


def parse_args(argv: list[str] | None, metrics: dict[str, Metric]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--suite", action="extend", nargs="+", choices=active_suites(metrics),
                        help="the suites to run (default: each suite with an active metric)")
    choice.add_argument("--quick", action="store_true",
                        help="run only the harness suite")
    parser.add_argument("--item", help="optional label recorded in the item column (default: -)")
    parser.add_argument("--stream", help="the scoreboard file spec/scoreboard/STREAM.tsv")
    parser.add_argument("--filter", help="only the units whose identifier holds TEXT; writes no row")
    parser.add_argument("--no-build", action="store_true", help="do not build weavon-cli and weavon-harness")
    args = parser.parse_args(argv)
    for name in ("item", "stream"):
        value = getattr(args, name)
        if value is not None and not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", value):
            parser.error(f"--{name} {value!r} must be letters, digits, '.', '_' or '-'")
    if args.filter is not None and not args.filter.strip():
        parser.error("--filter needs a text")
    return args


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def main(argv: list[str] | None = None) -> int:
    try:
        metrics = load_metrics()
    except ToolError as error:
        print(f"measure: {error}", file=sys.stderr)
        return 2
    args = parse_args(argv, metrics)
    try:
        branch = git("rev-parse", "--abbrev-ref", "HEAD")
        stream = args.stream or default_stream(branch)
        if stream is None:
            raise ToolError(f"cannot infer stream from detached HEAD: pass --stream NAME")
        item = args.item or "-"
        commit = git("rev-parse", "HEAD")
        dirty = "yes" if git("status", "--porcelain", "--untracked-files=no") else "no"
        suites = quick_suites(item, metrics) if args.quick else (args.suite or active_suites(metrics))
        check_free_disk(runs_folder())
    except ToolError as error:
        print(f"measure: {error}", file=sys.stderr)
        return 2
    with measurement_slot():
        return measure_run(args, metrics, stream, item, commit, dirty, suites)


def measure_run(args: argparse.Namespace, metrics: dict[str, Metric], stream: str, item: str, commit: str,
                dirty: str, suites: list[str]) -> int:
    """The run inside a measurement slot: the build, the suites and the rows."""
    try:
        if not args.no_build:
            build()
        commands = [suite_command(suite, metrics) for suite in suites]
        utc, evidence = new_evidence_dir("measure", commit)
    except ToolError as error:
        print(f"measure: {error}", file=sys.stderr)
        return 2

    scoreboard = SCOREBOARD / f"{stream}.tsv"
    history = counted(read_rows(scoreboard))
    print(f"measure: {commit[:12]}{' (dirty)' if dirty == 'yes' else ''}, stream {stream}, item {item}, "
          f"evidence {evidence}")
    failed = False
    fell = False
    new_rows: list[Row] = []
    try:
        with program_snapshot(programs_named(commands)) as programs:
            for suite in suites:
                try:
                    result = run_suite(suite, metrics, evidence, programs, args.filter)
                except ToolError as error:
                    print(f"measure: {error}", file=sys.stderr)
                    failed = True
                    continue
                c = result.counts
                print(f"{suite}: {result.duration_s:.0f} s, {result.tool}; {len(c.failing)} fail "
                      f"({len(c.no_result)} with no result); not in TOTAL: {len(c.unstable)} unstable, "
                      f"{len(c.oracle_limit)} oracle-limit, {len(c.no_input)} no input")
                for key, (passed, total) in sorted(result.counts.rows.items()):
                    row = Row(utc, commit, dirty, item, key, passed, total, result.tool, str(result.evidence))
                    text, below = describe(row, history)
                    print(f"  {text}")
                    fell = fell or below
                    new_rows.append(row)
    except ToolError as error:
        print(f"measure: {error}", file=sys.stderr)
        return 2
    if args.filter is not None:
        print(f"measure: filtered run, so no row went to {scoreboard}")
    elif new_rows:
        append_rows(scoreboard, new_rows)
        print(f"measure: appended {len(new_rows)} rows to {scoreboard}")
        if not failed:
            # The manifest of a completed run: only such a run resets the commit counter of the guard.
            manifest = {"utc": utc, "end": utc_now(), "commit": commit, "dirty": dirty, "item": item,
                        "stream": stream, "suites": suites, "rows": len(new_rows)}
            (evidence / "run.json").write_text(json.dumps(manifest, indent=1) + "\n", encoding="utf-8")
    return 2 if failed else 1 if fell else 0


if __name__ == "__main__":
    sys.exit(main())
