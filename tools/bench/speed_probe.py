#!/usr/bin/env python3
"""Runs the P-speed probe and writes one schema-v2 benchmark result with a `probe` section.

The probe measures two things on one machine with one fixed method.

- The start time of `weavon --version` above an empty C program. hyperfine
  2.0.0 times both programs with `--shell=none`, in blocks that alternate
  the order.
- The cold start and each conversion workload of `suite.py` against the
  pinned Pandoc. After the timed runs, the probe runs each output again and
  compares the bytes.

`speed_profile.py` records samply profiles from a result of this tool. A
profile is never part of the timing result.

Usage:
    python3 tools/bench/speed_probe.py build-empty --out EMPTY
    python3 tools/bench/speed_probe.py train --weavon BIN --pandoc PANDOC
    python3 tools/bench/speed_probe.py run --weavon BIN --pandoc PANDOC --empty-program EMPTY \\
        --hyperfine HYPERFINE --out benchmarks/results/p-speed-<commit>-<platform>.json
"""

from __future__ import annotations

import argparse
import dataclasses
import datetime
import json
import math
import os
import pathlib
import shlex
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from decimal import Decimal

BENCH_DIR = pathlib.Path(__file__).resolve().parent
ROOT = BENCH_DIR.parents[1]
if str(BENCH_DIR) not in sys.path:
    sys.path.insert(0, str(BENCH_DIR))

import pdf_engines  # noqa: E402
import suite as bench_suite  # noqa: E402

PROBE_NAME = "p-speed"
START_TARGET_ABOVE_EMPTY_MS = 2.0
WORKLOAD_IDS = ("cold-start", *(w["id"] for w in bench_suite.CONVERSION_WORKLOADS))
EMPTY_PROGRAM_SOURCE = "int main(void){return 0;}\n"
HYPERFINE_VERSION = "2.0.0"
HYPERFINE_EXPORT_SCHEMA = 2


class ProbeError(RuntimeError):
    """A measurement that must not become a result: a failed run, a dropped sample or a changed output."""


@dataclasses.dataclass(frozen=True)
class StartMethod:
    warmup: int = 20
    runs: int = 200
    blocks: int = 10

    def __post_init__(self) -> None:
        if self.warmup < 0 or self.runs < 1 or self.blocks < 1 or self.runs % self.blocks:
            raise ValueError(
                f"start method needs warmup >= 0, runs >= 1 and runs divisible by blocks; "
                f"got warmup={self.warmup}, runs={self.runs}, blocks={self.blocks}"
            )

    @property
    def runs_per_block(self) -> int:
        return self.runs // self.blocks


def empty_build_argv(cc: str, source: pathlib.Path, out: pathlib.Path) -> list[str]:
    return [cc, "-O2", "-o", str(out), str(source)]


def default_cc() -> str:
    if os.name != "nt":
        return "cc"
    found = shutil.which("clang")
    if found:
        return found
    return r"C:\Program Files\LLVM\bin\clang.exe"


def build_empty_program(cc: str, out: pathlib.Path) -> None:
    out.parent.mkdir(parents=True, exist_ok=True)
    source = out.with_name(out.stem + ".c")
    source.write_text(EMPTY_PROGRAM_SOURCE, encoding="utf-8")
    subprocess.run(empty_build_argv(cc, source, out), check=True)
    code = subprocess.run([str(out)], check=False).returncode
    if code != 0:
        raise ProbeError(f"the empty program {out} exits with code {code}")


def hyperfine_argv(
    hyperfine: pathlib.Path,
    commands: list[tuple[str, list[str]]],
    *,
    warmup: int,
    runs: int,
    export: pathlib.Path,
) -> list[str]:
    """One hyperfine call. `--shell=none` splits each command string with POSIX rules, so each argument is quoted."""
    argv = [
        str(hyperfine),
        "--shell=none",
        "--metrics",
        "time_wall_clock",
        "--warmup",
        str(warmup),
        "--runs",
        str(runs),
        "--output=null",
        "--style=none",
        "--export-json",
        str(export),
    ]
    for name, _ in commands:
        argv += ["--command-name", name]
    argv += [shlex.join(command) for _, command in commands]
    return argv


def parse_hyperfine_export(doc: object, names: list[str], runs: int) -> dict[str, list[float]]:
    """Return the wall samples in milliseconds of each named command from a hyperfine 2.x export.

    Raise on another export schema, a dropped run, or a run that did not exit with code 0.
    """
    if not isinstance(doc, dict) or doc.get("schema_version") != HYPERFINE_EXPORT_SCHEMA:
        found = doc.get("schema_version") if isinstance(doc, dict) else None
        raise ProbeError(
            f"the hyperfine export has schema_version {found!r}, and the probe reads only schema "
            f"{HYPERFINE_EXPORT_SCHEMA} of hyperfine {HYPERFINE_VERSION}"
        )
    results = doc.get("results")
    if not isinstance(results, list):
        raise ProbeError("the hyperfine export has no results list")
    by_name = {r.get("name"): r for r in results if isinstance(r, dict)}
    samples: dict[str, list[float]] = {}
    for name in names:
        result = by_name.get(name)
        if result is None:
            raise ProbeError(f"the hyperfine export has no result for {name!r}")
        runs_found = result.get("measurements")
        if not isinstance(runs_found, list) or len(runs_found) != runs:
            got = len(runs_found) if isinstance(runs_found, list) else 0
            raise ProbeError(f"hyperfine dropped {runs - got} of {runs} samples of {name!r}")
        values = []
        for run in runs_found:
            code = run.get("exit_code") if isinstance(run, dict) else None
            if code != 0:
                raise ProbeError(f"a run of {name!r} did not exit with code 0 (exit code {code!r})")
            wall = run.get("time_wall_clock") or {}
            if wall.get("unit") != "second" or not _is_number(wall.get("value")):
                raise ProbeError(f"a run of {name!r} has no wall-clock time in seconds ({wall!r})")
            # The clock has a resolution of 1 ns, so 6 decimals of a millisecond keep each measured digit.
            values.append(round(float(wall["value"]) * 1000.0, 6))
        samples[name] = values
    return samples


def require_version(binary: pathlib.Path, name: str, version: str) -> None:
    """Refuse a tool whose `--version` line is not `NAME VERSION`, because the file formats differ between versions."""
    line = pdf_engines.version_line(binary)
    if line != f"{name} {version}":
        raise ProbeError(f"{binary} reports {line!r}, but this tool reads only the files of {name} {version}")


def run_hyperfine(argv: list[str]) -> None:
    proc = subprocess.run(argv, capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        raise ProbeError(f"hyperfine exits with code {proc.returncode}: {proc.stderr.strip()[-1000:]}")


def measure_start(
    hyperfine: pathlib.Path,
    weavon: pathlib.Path,
    empty: pathlib.Path,
    method: StartMethod,
) -> dict:
    """Time `weavon --version` and the empty program in blocks that alternate the order of the two commands."""
    commands = [("weavon", [str(weavon), "--version"]), ("empty", [str(empty)])]
    names = [name for name, _ in commands]
    samples: dict[str, list[float]] = {name: [] for name in names}
    with tempfile.TemporaryDirectory(prefix="weavon-start-") as tmp:
        export = pathlib.Path(tmp) / "block.json"
        for block in range(method.blocks):
            order = commands if block % 2 == 0 else commands[::-1]
            run_hyperfine(
                hyperfine_argv(hyperfine, order, warmup=method.warmup, runs=method.runs_per_block, export=export)
            )
            doc = json.loads(export.read_text(encoding="utf-8"))
            for name, values in parse_hyperfine_export(doc, names, method.runs_per_block).items():
                samples[name].extend(values)
    return start_summary(samples, method)


def _p95(samples: list[float]) -> float:
    return bench_suite._round4(pdf_engines.percentile(samples, 95.0))


def _above_empty(samples_ms: dict[str, list[float]]) -> Decimal:
    weavon, empty = (statistics.median(Decimal(str(x)) for x in samples_ms[name]) for name in ("weavon", "empty"))
    return weavon - empty


def start_summary(samples_ms: dict[str, list[float]], method: StartMethod) -> dict:
    programs = {}
    for name in ("weavon", "empty"):
        samples = list(samples_ms[name])
        programs[name] = {
            "samples_ms": samples,
            "median_ms": bench_suite.compute_median(samples),
            "p95_ms": _p95(samples),
        }
    above_empty = _above_empty(samples_ms)
    return {
        "method": {
            "tool": "hyperfine",
            "shell": "none",
            "warmup": method.warmup,
            "runs": method.runs,
            "blocks": method.blocks,
            "order": "alternating",
        },
        "weavon_command": ["weavon", "--version"],
        "empty_program": EMPTY_PROGRAM_SOURCE.strip(),
        "weavon": programs["weavon"],
        "empty": programs["empty"],
        "above_empty_ms": {
            "median": bench_suite._round4(above_empty),
            "p95": bench_suite._round4(programs["weavon"]["p95_ms"] - programs["empty"]["p95_ms"]),
        },
        "target_above_empty_ms": START_TARGET_ABOVE_EMPTY_MS,
        "meets_target": above_empty < Decimal(str(START_TARGET_ABOVE_EMPTY_MS)),
    }


def actual_argv(command: list[str], binary: pathlib.Path, root: pathlib.Path, input_rel: str | None) -> list[str]:
    """Turn a recorded display command (`weavon ... benchmarks/inputs/x.md`) back into the argv that ran."""
    return [str(binary), *(str(root / arg) if arg == input_rel else arg for arg in command[1:])]


def recheck_outputs(
    workloads: list[dict],
    binaries: dict[str, pathlib.Path],
    *,
    root: pathlib.Path,
    env: dict[str, str],
    timeout: float,
) -> list[dict]:
    """Run each tool of each workload once more and require the output bytes of the first run."""
    checks = []
    with tempfile.TemporaryDirectory(prefix="weavon-recheck-") as tmp:
        out = pathlib.Path(tmp) / "out"
        err = pathlib.Path(tmp) / "err"
        for workload in workloads:
            input_rel = (workload.get("input") or {}).get("path")
            for key, entry in workload["tools"].items():
                argv = actual_argv(entry["command"], binaries[key], root, input_rel)
                bench_suite._run_checked(argv, env=env, stdout_path=out, stderr_path=err, timeout=timeout)
                sha = bench_suite.bench_run.file_sha256(out)
                if sha != entry["output_sha256"]:
                    raise ProbeError(
                        f"the output of {key} on {workload['id']} changed between runs: "
                        f"{entry['output_sha256'][:12]} then {sha[:12]}"
                    )
                checks.append(
                    {"workload": workload["id"], "tool": key, "runs": 2, "output_sha256": sha}
                )
    return checks


def speed_summary(workloads: list[dict]) -> dict:
    ids = [w["id"] for w in workloads]
    if sorted(ids) != sorted(WORKLOAD_IDS):
        raise ProbeError(f"the probe needs the {len(WORKLOAD_IDS)} workloads {list(WORKLOAD_IDS)}, got {ids}")
    speedups = {w["id"]: w["comparison"]["speedup_median"] for w in workloads}
    lowest = min(speedups, key=speedups.__getitem__)
    return {
        "workloads": len(speedups),
        "speedup_by_workload": speedups,
        "median_speedup": round(statistics.median(speedups.values()), 3),
        "lowest": {"workload": lowest, "speedup": speedups[lowest]},
    }


def validate_probe(data: dict) -> list[str]:
    """Check that each number of the `probe` section follows from its samples and from the workloads."""
    probe = data.get("probe")
    if not isinstance(probe, dict):
        return ["probe must be an object"]
    errors: list[str] = []
    if probe.get("name") != PROBE_NAME:
        errors.append(f"probe.name must be {PROBE_NAME!r}, got {probe.get('name')!r}")
    if not isinstance(probe.get("candidate"), str) or not probe["candidate"].strip():
        errors.append("probe.candidate must be a non-empty string")
    errors.extend(_validate_start(probe.get("start")))
    workloads = {w.get("id"): w for w in data.get("workloads") or [] if isinstance(w, dict)}
    errors.extend(_validate_speed(probe.get("speed"), workloads))
    errors.extend(_validate_output_checks(probe.get("output_checks"), workloads))
    return errors


def _is_number(value: object) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def _validate_start(start: object) -> list[str]:
    if not isinstance(start, dict) or not isinstance(start.get("method"), dict):
        return ["probe.start.method must be an object"]
    try:
        method = StartMethod(
            warmup=start["method"].get("warmup", -1),
            runs=start["method"].get("runs", 0),
            blocks=start["method"].get("blocks", 0),
        )
    except (TypeError, ValueError) as err:
        return [f"probe.start.method: {err}"]
    errors = []
    for name in ("weavon", "empty"):
        entry = start.get(name)
        samples = entry.get("samples_ms") if isinstance(entry, dict) else None
        if not isinstance(samples, list) or not all(_is_number(x) for x in samples):
            errors.append(f"probe.start.{name}.samples_ms must be a list of numbers")
            continue
        if len(samples) != method.runs:
            errors.append(f"probe.start.{name}: {len(samples)} samples, method has {method.runs} runs")
            continue
        if entry.get("median_ms") != bench_suite.compute_median(samples):
            errors.append(f"probe.start.{name}.median_ms does not match its samples")
        if entry.get("p95_ms") != _p95(samples):
            errors.append(f"probe.start.{name}.p95_ms does not match its samples")
    if errors:
        return errors
    expected = start_summary({n: start[n]["samples_ms"] for n in ("weavon", "empty")}, method)
    for key in ("above_empty_ms", "meets_target"):
        if start.get(key) != expected[key]:
            errors.append(f"probe.start.{key} ({start.get(key)!r}) does not match the samples ({expected[key]!r})")
    return errors


def _validate_speed(speed: object, workloads: dict[str, dict]) -> list[str]:
    if not isinstance(speed, dict):
        return ["probe.speed must be an object"]
    try:
        expected = speed_summary([workloads[wl_id] for wl_id in WORKLOAD_IDS if wl_id in workloads])
    except (ProbeError, KeyError, TypeError) as err:
        return [f"probe.speed: {err}"]
    return [
        f"probe.speed.{key} ({speed.get(key)!r}) does not match the workloads ({value!r})"
        for key, value in expected.items()
        if speed.get(key) != value
    ]


def _validate_output_checks(checks: object, workloads: dict[str, dict]) -> list[str]:
    if not isinstance(checks, list):
        return ["probe.output_checks must be a list"]
    seen = {(c.get("workload"), c.get("tool")): c for c in checks if isinstance(c, dict)}
    errors = []
    for wl_id in WORKLOAD_IDS:
        for tool in ("weavon", "pandoc"):
            check = seen.get((wl_id, tool))
            recorded = ((workloads.get(wl_id) or {}).get("tools") or {}).get(tool, {}).get("output_sha256")
            if check is None:
                errors.append(f"probe.output_checks has no second run of {tool} on {wl_id}")
            elif check.get("runs") != 2 or check.get("output_sha256") != recorded:
                errors.append(f"probe.output_checks: the output of {tool} on {wl_id} differs between runs")
    return errors


def wait_for_quiet(max_load: float, wait_seconds: float) -> list[float]:
    """Wait until the 1-minute load average is below `max_load`, or raise. A timing above that load is not valid."""
    if not hasattr(os, "getloadavg"):
        return []
    deadline = time.monotonic() + wait_seconds
    while True:
        load = os.getloadavg()
        if load[0] < max_load:
            return [round(x, 3) for x in load]
        if time.monotonic() >= deadline:
            raise ProbeError(f"the 1-minute load average stays at {load[0]:.2f}, above {max_load}")
        time.sleep(5)


def _measure_12(
    weavon: pathlib.Path,
    pandoc: pathlib.Path,
    *,
    root: pathlib.Path,
    runs: int,
    warmup: int,
    timeout: float,
    env: dict[str, str],
) -> tuple[list[dict], dict, dict]:
    weavon_info = bench_suite.binary_tool_record("weavon", weavon)
    pandoc_info = bench_suite.binary_tool_record("pandoc", pandoc)
    common = {"runs": runs, "warmup": warmup, "timeout": timeout, "env": env}
    workloads = [bench_suite.run_cold_start_suite(weavon, pandoc, weavon_info, pandoc_info, **common)]
    workloads += bench_suite.run_conversion_suite(
        weavon, pandoc, weavon_info, pandoc_info, expect_equal=True, root=root, progress=_progress, **common
    )
    return workloads, weavon_info, pandoc_info


def _progress(msg: str) -> None:
    print(f"[speed-probe] {msg}", file=sys.stderr, flush=True)


def _executable(parser: argparse.ArgumentParser, value: str | None, name: str) -> pathlib.Path:
    path = pdf_engines.find_executable(value, [name], name)
    if path is None:
        parser.error(f"{name} not found. Pass --{name} PATH.")
    return path


def _pandoc(parser: argparse.ArgumentParser, value: str | None) -> pathlib.Path:
    path, reason = pdf_engines.find_upstream_pandoc(value)
    if path is None:
        parser.error(f"Pandoc 3.14 not found ({reason}). Pass --pandoc PATH or set WEAVON_ORACLE_PANDOC.")
    return path


def _empty_record(path: pathlib.Path) -> dict:
    return {
        "name": "empty-program",
        "version": EMPTY_PROGRAM_SOURCE.strip(),
        "binary_bytes": path.stat().st_size,
        "sha256": bench_suite.bench_run.file_sha256(path),
    }


def cmd_build_empty(args: argparse.Namespace) -> int:
    build_empty_program(args.cc or default_cc(), args.out)
    _progress(f"built {args.out}")
    return 0


def cmd_train(args: argparse.Namespace, parser: argparse.ArgumentParser) -> int:
    """Run each probe workload once, for the profile data of an instrumented build."""
    weavon = _executable(parser, args.weavon, "weavon")
    pandoc = _pandoc(parser, args.pandoc)
    env = bench_suite.clean_env([weavon.parent, pandoc.parent])
    _measure_12(weavon, pandoc, root=args.source, runs=1, warmup=0, timeout=args.timeout, env=env)
    return 0


def cmd_run(args: argparse.Namespace, parser: argparse.ArgumentParser) -> int:
    try:
        method = StartMethod(warmup=args.start_warmup, runs=args.start_runs, blocks=args.start_blocks)
    except ValueError as err:
        parser.error(str(err))
    if args.runs < 1:
        parser.error("--runs must be >= 1")
    weavon = _executable(parser, args.weavon, "weavon")
    pandoc = _pandoc(parser, args.pandoc)
    hyperfine = _executable(parser, args.hyperfine, "hyperfine")
    empty = _executable(parser, args.empty_program, "empty-program")
    env = bench_suite.clean_env([weavon.parent, pandoc.parent])
    source = args.source.resolve()

    require_version(hyperfine, "hyperfine", HYPERFINE_VERSION)
    load_start = wait_for_quiet(args.max_load, args.load_wait)
    machine = bench_suite.collect_machine_info()
    machine["load_avg_start"] = load_start

    _progress("start time above the empty program")
    start = measure_start(hyperfine, weavon, empty, method)
    workloads, weavon_info, pandoc_info = _measure_12(
        weavon, pandoc, root=source, runs=args.runs, warmup=args.warmup, timeout=args.timeout, env=env
    )
    _progress("second run of each output")
    output_checks = recheck_outputs(
        workloads, {"weavon": weavon, "pandoc": pandoc}, root=source, env=env, timeout=args.timeout
    )
    speed = speed_summary(workloads)
    machine["load_avg_end"] = [round(x, 3) for x in os.getloadavg()] if hasattr(os, "getloadavg") else []

    tools = {
        "weavon": weavon_info,
        "pandoc": pandoc_info,
        "hyperfine": bench_suite.binary_tool_record("hyperfine", hyperfine),
        "empty-program": _empty_record(empty),
    }
    repo_git = bench_suite.git_info(source)
    platform_id, _, _ = bench_suite.normalized_platform_id()
    record = {
        "schema_version": bench_suite.SCHEMA_VERSION,
        "kind": bench_suite.RESULT_KIND,
        "measured_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platform_id": platform_id,
        "weavon": {
            "version": weavon_info["version"],
            "commit": repo_git["commit"],
            "short_commit": repo_git["short_commit"],
            "dirty": repo_git["dirty"],
            "profile": args.profile or bench_suite.infer_profile(weavon),
            "binary_bytes": weavon_info["binary_bytes"],
            "binary_sha256": weavon_info["sha256"],
            "shared_libs": weavon_info["shared_libs"],
        },
        "machine": machine,
        "tools": tools,
        "settings": {
            "suites": ["cold-start", "conversion"],
            "conversion_runs": args.runs,
            "conversion_warmup": args.warmup,
            "interleaved": True,
            "timeout_seconds": args.timeout,
            "expect_equal": True,
            "command": f"python3 tools/bench/speed_probe.py run --candidate {args.candidate}",
        },
        "workloads": workloads,
        "probe": {
            "name": PROBE_NAME,
            "candidate": args.candidate,
            "start": start,
            "speed": speed,
            "output_checks": output_checks,
        },
    }
    errors = validate_probe(record)
    if errors:
        raise ProbeError("; ".join(errors))
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
    _progress(
        f"wrote {args.out}: start {start['above_empty_ms']['median']} ms above the empty program, "
        f"median speedup {speed['median_speedup']} over {speed['workloads']} workloads"
    )
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)

    empty = sub.add_parser("build-empty", help="compile the empty C program on this machine")
    empty.add_argument("--out", required=True, type=pathlib.Path)
    empty.add_argument("--cc", help="C compiler (default: cc, or clang on Windows)")

    for name, helptext in (
        ("train", "run each probe workload once, for profile-guided optimisation data"),
        ("run", "measure and write the result file"),
    ):
        p = sub.add_parser(name, help=helptext)
        p.add_argument("--weavon", help="the measured weavon binary")
        p.add_argument("--pandoc", help="the Pandoc 3.14 binary (default: WEAVON_ORACLE_PANDOC)")
        p.add_argument("--source", type=pathlib.Path, default=ROOT, help="the checkout that the binary was built from")
        p.add_argument("--timeout", type=float, default=120.0, help="time limit of one run in seconds")

    run = sub.choices["run"]
    run.add_argument("--out", required=True, type=pathlib.Path)
    run.add_argument("--hyperfine", help="the hyperfine binary")
    run.add_argument("--empty-program", help="the empty C program of `build-empty`")
    run.add_argument("--candidate", default="base", help="the name of the measured build")
    run.add_argument("--profile", help="the Cargo profile label (default: from the binary path)")
    run.add_argument("--runs", type=int, default=15, help="timed interleaved runs of each probe workload")
    run.add_argument("--warmup", type=int, default=2, help="warm-up runs of each probe workload")
    run.add_argument("--start-runs", type=int, default=200)
    run.add_argument("--start-warmup", type=int, default=20)
    run.add_argument("--start-blocks", type=int, default=10, help="hyperfine calls that alternate the command order")
    run.add_argument("--max-load", type=float, default=2.0, help="refuse to time above this 1-minute load average")
    run.add_argument("--load-wait", type=float, default=300.0, help="seconds to wait for the load to fall")
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        if args.command == "build-empty":
            return cmd_build_empty(args)
        if args.command == "train":
            return cmd_train(args, parser)
        return cmd_run(args, parser)
    except RuntimeError as err:
        print(f"speed_probe: {err}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
