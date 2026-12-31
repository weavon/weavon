#!/usr/bin/env python3
"""Validates Weavon schema-v2 benchmark result JSON files.

Fails with a non-zero exit code when:
- any required field is missing or has the wrong type,
- a median, spread, peak memory median, or speedup ratio does not follow from its samples,
- an input file is missing from the repository or its SHA-256 / byte size disagrees,
- expected workloads, 5 PDF engines, 7 release targets, or 3 WASM bundles are missing,
- weavon.commit is not an ancestor of refs/remotes/origin/main,
- a `probe` section (tools/bench/speed_probe.py) does not follow from its samples and workloads.

Usage:
    python3 tools/bench/verify_results.py [FILE ...]
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import pathlib
import re
import statistics
import subprocess
import sys

BENCH_DIR = pathlib.Path(__file__).resolve().parent
ROOT = BENCH_DIR.parents[1]
if str(BENCH_DIR) not in sys.path:
    sys.path.insert(0, str(BENCH_DIR))
if str(ROOT / "tools") not in sys.path:
    sys.path.insert(0, str(ROOT / "tools"))

import oracle as repo_oracle  # noqa: E402
import speed_probe  # noqa: E402
import suite as bench_suite  # noqa: E402

HEX64_RE = re.compile(r"^[0-9a-f]{64}$")
HEX40_RE = re.compile(r"^[0-9a-f]{40}$")
ISO_UTC_RE = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")
_PATH_TAIL = (
    r"(?:[^\r\n'\"<>:;()]*[\\/])*"
    r"(?:[^\s'\"<>:;()]+(?:\s+[^\s'\"<>:;()/\\]+\.[A-Za-z0-9]{1,8})?|[^\s'\"<>:;()]*)"
)
LOCAL_PATH_RE = re.compile(
    r"(?:"
    r"file://" + _PATH_TAIL
    + r"|(?<![A-Za-z0-9_])/(?:Users|home|Volumes|mnt|root|private/tmp|private/var|var/folders|tmp)/" + _PATH_TAIL
    + r"|(?<![A-Za-z0-9_])[A-Za-z]:[\\/]" + _PATH_TAIL
    + r"|(?:\\\\[^\\\s'\"<>]+\\[^\\\s'\"<>]+)"
    + r")",
    re.IGNORECASE,
)
VALID_TOOL_MODES = frozenset({"compat", "native", "pandoc"})
PANDOC_PROGRAM_NAMES = frozenset({"pandoc", "pandoc-lua", "pandoc-server", "pandoc-server.cgi"})
_PANDOC_MAJOR, _PANDOC_MINOR = (int(part) for part in repo_oracle.declared_number().split(".")[:2])
COMPAT_PANDOC_VALUES = frozenset(
    {"pandoc", *(f"pandoc-{_PANDOC_MAJOR}.{minor}" for minor in range(max(_PANDOC_MINOR - 2, 0), _PANDOC_MINOR + 1))}
)
COMPAT_NATIVE_VALUES = frozenset({"native", "weavon"})
_VALUE_TAKING_OPTS = frozenset(
    {"-f", "-r", "--from", "--read", "-t", "-w", "--to", "--write", "-o", "--output", "-d", "--defaults"}
)
# A commit on main stays on main. A commit of a pull-request branch can be an ancestor
# of the pull-request merge commit and not of main after a squash merge.
MAIN_REF = "refs/remotes/origin/main"

EXPECTED_CONVERSION_IDS = tuple(w["id"] for w in bench_suite.CONVERSION_WORKLOADS)
EXPECTED_PDF_IDS = tuple(w["id"] for w in bench_suite.PDF_WORKLOADS)
EXPECTED_PDF_ENGINES = ("weavon-embedded", "typst", "tectonic", "pandoc-typst", "pandoc-tectonic")
EXPECTED_WASM_IDS = ("wasm-instantiate", "wasm-md-html", "wasm-cm-html")
EXPECTED_WASM_BUNDLES = ("core-dist", "pdf-dist-wasm", "core-dist-wasm")
EXPECTED_RELEASE_TARGETS = tuple(t["target"] for t in bench_suite.RELEASE_TARGETS)


def _is_number(val) -> bool:
    return isinstance(val, (int, float)) and not isinstance(val, bool) and math.isfinite(val)


def _is_pos_int(val) -> bool:
    return isinstance(val, int) and not isinstance(val, bool) and val > 0


def _is_nonneg_int(val) -> bool:
    return isinstance(val, int) and not isinstance(val, bool) and val >= 0


def _is_nonempty_str(val) -> bool:
    return isinstance(val, str) and bool(val.strip())


def _is_hex64(val) -> bool:
    return isinstance(val, str) and bool(HEX64_RE.fullmatch(val))


def find_local_path_leaks(obj: object, prefix: str = "$") -> list[str]:
    """Recursively scan a JSON-like record for local host or user filesystem paths."""
    leaks: list[str] = []
    if isinstance(obj, dict):
        for key, value in obj.items():
            key_has_leak = isinstance(key, str) and bool(LOCAL_PATH_RE.search(key))
            if key_has_leak:
                leaks.append(f"{prefix}[key]: contains a local machine path")
            key_label = "<redacted-key>" if key_has_leak else str(key)
            leaks.extend(find_local_path_leaks(value, f"{prefix}.{key_label}"))
    elif isinstance(obj, list):
        for idx, item in enumerate(obj):
            leaks.extend(find_local_path_leaks(item, f"{prefix}[{idx}]"))
    elif isinstance(obj, str):
        if LOCAL_PATH_RE.search(obj):
            leaks.append(f"{prefix}: contains a local machine path")
    return leaks


def _program_basename(argv0: str) -> str:
    base = re.split(r"[/\\]", argv0)[-1]
    if base.lower().endswith(".exe"):
        base = base[:-4]
    return base.lower()


def _resolve_command_mode(cmd: list[str]) -> tuple[str | None, str | None, bool, bool, str | None]:
    """Resolve effective conversion mode from command argv matching crates/weavon-cli/src/native.rs."""
    is_pandoc_program = _program_basename(cmd[0]) in PANDOC_PROGRAM_NAMES
    explicit_mode: str | None = None
    has_compat_opt = False
    i = 1
    while i < len(cmd):
        arg = cmd[i]
        if arg == "--":
            break
        if arg in _VALUE_TAKING_OPTS:
            i += 2
            continue
        value: str | None = None
        if arg.startswith("--compat="):
            value = arg[len("--compat=") :]
            has_compat_opt = True
        elif arg == "--compat":
            has_compat_opt = True
            if i + 1 >= len(cmd):
                return None, None, True, is_pandoc_program, "option '--compat' requires an argument MODE"
            i += 1
            value = cmd[i]
        if value is not None:
            if value in COMPAT_PANDOC_VALUES:
                explicit_mode = "compat"
            elif value in COMPAT_NATIVE_VALUES:
                explicit_mode = "native"
            else:
                return None, None, True, is_pandoc_program, f"unknown --compat value {value!r}"
        i += 1
    effective = explicit_mode if explicit_mode is not None else ("compat" if is_pandoc_program else "native")
    return effective, explicit_mode, has_compat_opt, is_pandoc_program, None


def _check_conversion_mode_integrity(
    tkey: str,
    trec: dict,
    conv_mode: str,
    explicit_settings_mode: bool,
    where: str,
    errors: list[str],
) -> None:
    cmd = trec.get("command")
    if not isinstance(cmd, list) or not cmd or not all(isinstance(c, str) for c in cmd):
        return
    effective_mode, explicit_mode, has_compat_opt, is_pandoc_program, parse_err = _resolve_command_mode(cmd)
    declared_mode = trec.get("mode")

    if parse_err is not None:
        errors.append(f"{where}: invalid command --compat option: {parse_err}")
        return

    expected_mode: str | None = None
    if tkey == "weavon":
        expected_mode = "native" if conv_mode == "native" else "compat"
    elif tkey == "weavon-native":
        expected_mode = "native"
    elif tkey == "pandoc":
        expected_mode = "pandoc"

    if declared_mode is not None and declared_mode not in VALID_TOOL_MODES:
        errors.append(f"{where}.mode must be one of {sorted(VALID_TOOL_MODES)}, got {declared_mode!r}")

    if expected_mode is None:
        return

    require_declared = expected_mode == "native" or (expected_mode == "compat" and explicit_settings_mode)
    if require_declared and declared_mode is None:
        errors.append(f"{where}: missing required mode {expected_mode!r} for {tkey}")
    elif declared_mode is not None and declared_mode != expected_mode:
        errors.append(
            f"{where}: mode ({declared_mode!r}) must be {expected_mode!r} for {tkey} under settings.mode={conv_mode!r}"
        )

    if expected_mode == "compat":
        if is_pandoc_program:
            errors.append(f"{where}: compat slot {tkey} must not invoke executable {cmd[0]!r}")
        if effective_mode != "compat" or explicit_mode != "compat":
            errors.append(
                f"{where}: effective command mode ({effective_mode!r}) must be 'compat' via --compat before '--' for {tkey}"
            )
    elif expected_mode == "native":
        if is_pandoc_program:
            errors.append(f"{where}: native slot {tkey} must not invoke executable {cmd[0]!r}")
        if effective_mode != "native":
            via = " from --compat" if has_compat_opt else ""
            errors.append(
                f"{where}: effective command mode ({effective_mode!r}){via} must be 'native' for {tkey} under settings.mode={conv_mode!r}"
            )
    elif expected_mode == "pandoc" and has_compat_opt:
        errors.append(f"{where}: unexpected --compat flag in command for pandoc")


def _file_sha256(path: pathlib.Path) -> str:
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def _check_input_record(
    inp: object,
    where: str,
    root: pathlib.Path,
    errors: list[str],
    hash_cache: dict[pathlib.Path, tuple[int, str]],
) -> None:
    if inp is None:
        return
    if not isinstance(inp, dict):
        errors.append(f"{where}: input must be an object or null")
        return
    rel = inp.get("path")
    size = inp.get("bytes")
    sha = inp.get("sha256")
    if not _is_nonempty_str(rel):
        errors.append(f"{where}: input.path must be a non-empty string")
        return
    if pathlib.PurePosixPath(rel).is_absolute() or ".." in pathlib.PurePosixPath(rel).parts:
        errors.append(f"{where}: input.path must be a safe repo-relative path, got {rel!r}")
        return
    if not _is_pos_int(size):
        errors.append(f"{where}: input.bytes must be a positive integer")
    if not _is_hex64(sha):
        errors.append(f"{where}: input.sha256 must be a 64-char hex digest")
    full = root / rel
    if not full.is_file():
        errors.append(f"{where}: input file does not exist in repository: {rel}")
        return
    if full not in hash_cache:
        hash_cache[full] = (full.stat().st_size, _file_sha256(full))
    actual_size, actual_sha = hash_cache[full]
    if _is_pos_int(size) and size != actual_size:
        errors.append(f"{where}: input.bytes ({size}) != repository file size ({actual_size}) for {rel}")
    if _is_hex64(sha) and sha != actual_sha:
        errors.append(
            f"{where}: input.sha256 ({sha}) != repository file SHA-256 ({actual_sha}) for {rel}"
        )


def _check_spread(samples: list[float], spread: object, where: str, errors: list[str]) -> None:
    if not isinstance(spread, dict):
        errors.append(f"{where}: spread must be an object")
        return
    expected = bench_suite.compute_spread(samples)
    for key, exp_val in expected.items():
        if key not in spread:
            errors.append(f"{where}: missing spread.{key}")
        elif not _is_number(spread[key]):
            errors.append(f"{where}: spread.{key} must be a finite number")
        elif abs(float(spread[key]) - exp_val) > 1e-3:
            errors.append(
                f"{where}: spread.{key} ({spread[key]}) does not match samples ({exp_val})"
            )


def _check_pair_comparison(
    comp: object,
    candidate: dict,
    baseline: dict,
    where: str,
    errors: list[str],
    *,
    check_output_equal: bool = False,
) -> None:
    if not isinstance(comp, dict):
        errors.append(f"{where}: comparison must be an object")
        return
    for key in ("baseline_tool", "candidate_tool", "speedup_median", "ratio_median", "paired_ratio_median", "paired_ratio_spread"):
        if key not in comp:
            errors.append(f"{where}: missing comparison.{key}")
    cand_sha = candidate.get("output_sha256")
    base_sha = baseline.get("output_sha256")
    actual_equal = comp.get("output_equal")
    if check_output_equal or isinstance(actual_equal, bool):
        if not (_is_hex64(cand_sha) and _is_hex64(base_sha)):
            if check_output_equal:
                errors.append(f"{where}: participating tools must include 64-char output_sha256 digests")
            elif isinstance(actual_equal, bool):
                errors.append(f"{where}: output_equal ({actual_equal}) cannot be claimed without participating output_sha256 digests")
        else:
            expected_equal = cand_sha == base_sha
            if not isinstance(actual_equal, bool):
                errors.append(f"{where}: output_equal must be a boolean, got {actual_equal!r}")
            elif actual_equal != expected_equal:
                errors.append(
                    f"{where}: output_equal ({actual_equal}) disagrees with participating output_sha256 hashes (expected {expected_equal})"
                )
    if "rss_ratio" in comp and comp["rss_ratio"] is None:
        errors.append(f"{where}: omit rss_ratio instead of setting it to null")
    if not (_is_number(candidate.get("median_ms")) and _is_number(baseline.get("median_ms"))):
        return
    cand_med = max(float(candidate["median_ms"]), 1e-6)
    base_med = max(float(baseline["median_ms"]), 1e-6)
    exp_speedup = round(base_med / cand_med, 3)
    exp_ratio = round(cand_med / base_med, 5)
    if _is_number(comp.get("speedup_median")) and abs(float(comp["speedup_median"]) - exp_speedup) > 0.01:
        errors.append(
            f"{where}: speedup_median ({comp['speedup_median']}) != expected ({exp_speedup})"
        )
    if _is_number(comp.get("ratio_median")) and abs(float(comp["ratio_median"]) - exp_ratio) > 5e-4:
        errors.append(
            f"{where}: ratio_median ({comp['ratio_median']}) != expected ({exp_ratio})"
        )
    c_samples = candidate.get("samples_ms")
    b_samples = baseline.get("samples_ms")
    if isinstance(c_samples, list) and isinstance(b_samples, list) and len(c_samples) == len(b_samples) and c_samples:
        paired = [round(max(float(c), 1e-6) / max(float(b), 1e-6), 4) for c, b in zip(c_samples, b_samples)]
        exp_paired_med = bench_suite.compute_median(paired)
        if _is_number(comp.get("paired_ratio_median")) and abs(float(comp["paired_ratio_median"]) - exp_paired_med) > 1e-3:
            errors.append(
                f"{where}: paired_ratio_median ({comp['paired_ratio_median']}) != expected ({exp_paired_med})"
            )
        _check_spread(paired, comp.get("paired_ratio_spread"), f"{where}.paired_ratio_spread", errors)


def validate_result(data: object, *, root: pathlib.Path = ROOT) -> list[str]:
    """Validate one parsed benchmark result JSON document and return a list of error strings."""
    errors: list[str] = []
    if not isinstance(data, dict):
        return ["root JSON value must be an object"]

    if data.get("schema_version") != bench_suite.SCHEMA_VERSION:
        errors.append(f"schema_version must be {bench_suite.SCHEMA_VERSION}, got {data.get('schema_version')!r}")
    if data.get("kind") != bench_suite.RESULT_KIND:
        errors.append(f"kind must be {bench_suite.RESULT_KIND!r}, got {data.get('kind')!r}")
    if not isinstance(data.get("measured_utc"), str) or not ISO_UTC_RE.fullmatch(data["measured_utc"]):
        errors.append(f"measured_utc must match YYYY-MM-DDTHH:MM:SSZ, got {data.get('measured_utc')!r}")
    if not _is_nonempty_str(data.get("platform_id")):
        errors.append("platform_id must be a non-empty string")

    # 1. Weavon metadata
    weavon = data.get("weavon")
    if not isinstance(weavon, dict):
        errors.append("weavon metadata object is missing")
    else:
        for field in ("version", "profile"):
            if not _is_nonempty_str(weavon.get(field)):
                errors.append(f"weavon.{field} must be a non-empty string")
        commit = weavon.get("commit")
        short = weavon.get("short_commit")
        if not isinstance(commit, str) or not HEX40_RE.fullmatch(commit):
            errors.append(f"weavon.commit must be a 40-char hex SHA, got {commit!r}")
        else:
            if short != commit[:7]:
                errors.append(f"weavon.short_commit ({short!r}) must equal commit[:7] ({commit[:7]!r})")
            if (root / ".git").exists():
                anc = subprocess.run(
                    ["git", "-C", str(root), "merge-base", "--is-ancestor", commit, MAIN_REF],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                if anc.returncode != 0:
                    errors.append(
                        f"weavon.commit ({commit}) is not an ancestor of {MAIN_REF}; "
                        "commit only result files of a Benchmarks run on main or on a release tag "
                        "(a squash merge removes the commits of a pull-request branch)"
                        + (f"; git: {anc.stderr.strip()}" if anc.stderr.strip() else "")
                    )
        if not isinstance(weavon.get("dirty"), bool):
            errors.append("weavon.dirty must be a boolean")
        if not _is_pos_int(weavon.get("binary_bytes")):
            errors.append("weavon.binary_bytes must be a positive integer")
        if not _is_hex64(weavon.get("binary_sha256")):
            errors.append("weavon.binary_sha256 must be a 64-char hex digest")
        if not isinstance(weavon.get("shared_libs"), list):
            errors.append("weavon.shared_libs must be a list")

    # 2. Machine metadata
    machine = data.get("machine")
    if not isinstance(machine, dict):
        errors.append("machine metadata object is missing")
    else:
        for field in ("os", "os_family", "arch", "platform", "cpu_model", "python"):
            if not _is_nonempty_str(machine.get(field)):
                errors.append(f"machine.{field} must be a non-empty string")
        if not _is_pos_int(machine.get("core_count")):
            errors.append("machine.core_count must be a positive integer")
        if not _is_pos_int(machine.get("memory_bytes")):
            errors.append("machine.memory_bytes must be a positive integer")

    # 3. Tools metadata
    tools_meta = data.get("tools")
    if not isinstance(tools_meta, dict) or "weavon" not in tools_meta:
        errors.append("tools object must exist and include 'weavon'")
    else:
        for tkey, trec in tools_meta.items():
            if not isinstance(trec, dict):
                errors.append(f"tools.{tkey} must be an object")
                continue
            if not _is_nonempty_str(trec.get("version")):
                errors.append(f"tools.{tkey}.version must be a non-empty string")
            if not _is_pos_int(trec.get("binary_bytes")):
                errors.append(f"tools.{tkey}.binary_bytes must be a positive integer")
            if not _is_hex64(trec.get("sha256")):
                errors.append(f"tools.{tkey}.sha256 must be a 64-char hex digest")

    # 4. Settings
    settings = data.get("settings")
    suites_list: list[str] = []
    conv_mode = "compat"
    explicit_settings_mode = False
    expected_conv_ids = EXPECTED_CONVERSION_IDS
    if not isinstance(settings, dict):
        errors.append("settings object is missing")
    else:
        if settings.get("interleaved") is not True:
            errors.append("settings.interleaved must be true")
        raw_suites = settings.get("suites")
        if not isinstance(raw_suites, list) or not raw_suites:
            errors.append("settings.suites must be a non-empty list")
        else:
            suites_list = [str(s) for s in raw_suites]
        if not _is_nonempty_str(settings.get("command")):
            errors.append("settings.command must be a non-empty string")
        explicit_settings_mode = "mode" in settings
        raw_mode = settings.get("mode", "compat")
        if raw_mode not in bench_suite.CONVERSION_MODES:
            errors.append(f"settings.mode must be one of {bench_suite.CONVERSION_MODES}, got {raw_mode!r}")
        else:
            conv_mode = str(raw_mode)
        raw_workloads = settings.get("workloads")
        if raw_workloads is not None:
            if not isinstance(raw_workloads, list) or not raw_workloads or not all(
                isinstance(w, str) and w in EXPECTED_CONVERSION_IDS for w in raw_workloads
            ):
                errors.append("settings.workloads must be a non-empty list of known conversion workload ids")
            else:
                expected_conv_ids = tuple(raw_workloads)
        exec_name = settings.get("executable_name")
        if isinstance(exec_name, str) and conv_mode in ("native", "both"):
            if _program_basename(exec_name) in PANDOC_PROGRAM_NAMES:
                errors.append(
                    f"settings.executable_name ({exec_name!r}) must not be a pandoc name when settings.mode={conv_mode!r}"
                )

    pub_flag: bool | None = None
    if "publishable" in data:
        pub = data["publishable"]
        if not isinstance(pub, bool):
            errors.append(f"publishable must be a boolean, got {pub!r}")
        else:
            pub_flag = pub
            if pub is True:
                if not isinstance(machine, dict) or machine.get("busy_host") is not False:
                    errors.append("publishable cannot be true unless machine.busy_host is false")
                if not isinstance(settings, dict) or settings.get("ghcrts_unset") is not True:
                    errors.append("publishable cannot be true unless settings.ghcrts_unset is true")
                if not isinstance(settings, dict) or settings.get("arena_eligible_name") is not True:
                    errors.append("publishable cannot be true unless settings.arena_eligible_name is true")

    # 5. Workloads
    workloads = data.get("workloads")
    hash_cache: dict[pathlib.Path, tuple[int, str]] = {}
    by_id: dict[str, dict] = {}
    if not isinstance(workloads, list) or not workloads:
        errors.append("workloads must be a non-empty list")
    else:
        for idx, wl in enumerate(workloads):
            where = f"workloads[{idx}]"
            if not isinstance(wl, dict):
                errors.append(f"{where} must be an object")
                continue
            wl_id = wl.get("id")
            if not _is_nonempty_str(wl_id):
                errors.append(f"{where}.id must be a non-empty string")
                continue
            where = f"workload[{wl_id}]"
            if wl_id in by_id:
                errors.append(f"duplicate workload id: {wl_id}")
            by_id[wl_id] = wl
            if not _is_nonempty_str(wl.get("suite")):
                errors.append(f"{where}.suite must be a non-empty string")
            if not _is_nonempty_str(wl.get("label")):
                errors.append(f"{where}.label must be a non-empty string")
            if not isinstance(wl.get("interleaved"), bool):
                errors.append(f"{where}.interleaved must be a boolean")
            if "input" not in wl:
                errors.append(f"{where} missing required 'input' field")
            else:
                _check_input_record(wl["input"], where, root, errors, hash_cache)

            wl_tools = wl.get("tools")
            if not isinstance(wl_tools, dict) or not wl_tools:
                errors.append(f"{where}.tools must be a non-empty object")
                continue
            if len(wl_tools) > 1 and wl.get("interleaved") is not True:
                errors.append(f"{where}: multi-tool workload must be interleaved")

            for tkey, trec in wl_tools.items():
                twhere = f"{where}.tools[{tkey}]"
                if not isinstance(trec, dict):
                    errors.append(f"{twhere} must be an object")
                    continue
                if not _is_nonempty_str(trec.get("tool")):
                    errors.append(f"{twhere}.tool must be a non-empty string")
                if not _is_nonempty_str(trec.get("version")):
                    errors.append(f"{twhere}.version must be a non-empty string")
                cmd = trec.get("command")
                if not isinstance(cmd, list) or not cmd or not all(_is_nonempty_str(c) for c in cmd):
                    errors.append(f"{twhere}.command must be a non-empty list of strings")
                if wl.get("suite") == "conversion":
                    _check_conversion_mode_integrity(tkey, trec, conv_mode, explicit_settings_mode, twhere, errors)
                if "input" not in trec:
                    errors.append(f"{twhere} missing required 'input' field")
                else:
                    _check_input_record(trec["input"], twhere, root, errors, hash_cache)

                runs = trec.get("runs")
                if not _is_pos_int(runs):
                    errors.append(f"{twhere}.runs must be a positive integer")
                if not _is_nonneg_int(trec.get("warmup")):
                    errors.append(f"{twhere}.warmup must be a non-negative integer")

                samples = trec.get("samples_ms")
                if not isinstance(samples, list) or not samples or not all(_is_number(x) and x >= 0 for x in samples):
                    errors.append(f"{twhere}.samples_ms must be a non-empty list of non-negative numbers")
                else:
                    if _is_pos_int(runs) and len(samples) != runs:
                        errors.append(f"{twhere}: len(samples_ms) ({len(samples)}) != runs ({runs})")
                    exp_med = bench_suite.compute_median([float(x) for x in samples])
                    med = trec.get("median_ms")
                    if not _is_number(med):
                        errors.append(f"{twhere}.median_ms must be a finite number")
                    elif abs(float(med) - exp_med) > 1e-3:
                        errors.append(
                            f"{twhere}: median_ms ({med}) does not match samples_ms median ({exp_med})"
                        )
                    _check_spread([float(x) for x in samples], trec.get("spread_ms"), f"{twhere}.spread_ms", errors)

                if "cpu_samples_ms" in trec:
                    cpu_samples = trec["cpu_samples_ms"]
                    if not isinstance(cpu_samples, list) or not cpu_samples or not all(_is_number(x) and x >= 0 for x in cpu_samples):
                        errors.append(f"{twhere}.cpu_samples_ms must be a non-empty list of non-negative numbers")
                    else:
                        if _is_pos_int(runs) and len(cpu_samples) != runs:
                            errors.append(f"{twhere}: len(cpu_samples_ms) ({len(cpu_samples)}) != runs ({runs})")
                        exp_cpu_med = bench_suite.compute_median([float(x) for x in cpu_samples])
                        cpu_med = trec.get("cpu_median_ms")
                        if not _is_number(cpu_med) or abs(float(cpu_med) - exp_cpu_med) > 1e-3:
                            errors.append(
                                f"{twhere}: cpu_median_ms ({cpu_med}) does not match cpu_samples_ms median ({exp_cpu_med})"
                            )

                rss_samples = trec.get("peak_memory_samples_bytes")
                rss_method = trec.get("peak_memory_method", "wait4")
                if rss_method == "unavailable":
                    if pub_flag is not False:
                        errors.append(
                            f"{twhere}: peak_memory_method 'unavailable' requires publishable=false"
                        )
                    if rss_samples != []:
                        errors.append(
                            f"{twhere}.peak_memory_samples_bytes must be empty when peak_memory_method is 'unavailable'"
                        )
                    for field in ("peak_memory_bytes", "peak_memory_mib", "peak_memory_max_bytes"):
                        if trec.get(field) is not None:
                            errors.append(
                                f"{twhere}.{field} must be null when peak_memory_method is 'unavailable'"
                            )
                elif not isinstance(rss_samples, list) or not rss_samples or not all(_is_pos_int(x) for x in rss_samples):
                    errors.append(f"{twhere}.peak_memory_samples_bytes must be a non-empty list of positive integers")
                else:
                    if _is_pos_int(runs):
                        if rss_method == "gnu-time":
                            if len(rss_samples) > runs:
                                errors.append(
                                    f"{twhere}: len(peak_memory_samples_bytes) ({len(rss_samples)}) > runs ({runs})"
                                )
                        elif len(rss_samples) != runs:
                            errors.append(
                                f"{twhere}: len(peak_memory_samples_bytes) ({len(rss_samples)}) != runs ({runs})"
                            )
                    exp_rss = bench_suite.compute_int_median(rss_samples)
                    peak_b = trec.get("peak_memory_bytes")
                    if not _is_pos_int(peak_b) or abs(peak_b - exp_rss) > 1:
                        errors.append(
                            f"{twhere}: peak_memory_bytes ({peak_b}) does not match samples median ({exp_rss})"
                        )
                    peak_mib = trec.get("peak_memory_mib")
                    exp_mib = round(exp_rss / (1024.0 * 1024.0), 2)
                    if not _is_number(peak_mib) or abs(float(peak_mib) - exp_mib) > 0.02:
                        errors.append(
                            f"{twhere}: peak_memory_mib ({peak_mib}) does not match peak_memory_bytes ({exp_mib})"
                        )

            # Check comparisons
            comp = wl.get("comparison")
            if wl.get("suite") in ("cold-start", "conversion") and "weavon" in wl_tools and "pandoc" in wl_tools:
                _check_pair_comparison(
                    comp,
                    wl_tools["weavon"],
                    wl_tools["pandoc"],
                    f"{where}.comparison",
                    errors,
                    check_output_equal=(wl.get("suite") == "conversion"),
                )
                if wl.get("suite") == "conversion":
                    if conv_mode in ("compat", "both") and isinstance(comp, dict) and comp.get("output_equal") is not True:
                        errors.append(f"{where}: conversion output_equal must be true")
                    if conv_mode == "native" and isinstance(comp, dict) and not isinstance(comp.get("output_equal"), bool):
                        errors.append(f"{where}: native conversion output_equal must be a boolean")
                    if conv_mode == "both":
                        if "weavon-native" not in wl_tools:
                            errors.append(f"{where}: mode 'both' requires tool 'weavon-native'")
                        else:
                            _check_pair_comparison(
                                wl.get("native_comparison"),
                                wl_tools["weavon-native"],
                                wl_tools["pandoc"],
                                f"{where}.native_comparison",
                                errors,
                                check_output_equal=True,
                            )
                            _check_pair_comparison(
                                wl.get("mode_comparison"),
                                wl_tools["weavon-native"],
                                wl_tools["weavon"],
                                f"{where}.mode_comparison",
                                errors,
                                check_output_equal=True,
                            )
            elif wl.get("suite") == "wasm" and isinstance(comp, dict) and "weavon-wasm-dist" in wl_tools and "weavon-wasm-dist-wasm" in wl_tools:
                _check_pair_comparison(
                    comp,
                    wl_tools["weavon-wasm-dist"],
                    wl_tools["weavon-wasm-dist-wasm"],
                    f"{where}.comparison",
                    errors,
                    check_output_equal=isinstance(comp.get("output_equal"), bool),
                )
            elif wl.get("suite") == "pdf" and isinstance(comp, dict) and isinstance(comp.get("vs"), dict):
                cand = wl_tools.get("weavon-embedded")
                if isinstance(cand, dict):
                    for other_key, sub_comp in comp["vs"].items():
                        base = wl_tools.get(other_key)
                        if isinstance(base, dict):
                            _check_pair_comparison(sub_comp, cand, base, f"{where}.comparison.vs[{other_key}]", errors)

    # 6. Suite completeness checks
    if "cold-start" in suites_list:
        if "cold-start" not in by_id:
            errors.append("missing 'cold-start' workload")
        else:
            for req_t in ("weavon", "pandoc"):
                if req_t not in by_id["cold-start"].get("tools", {}):
                    errors.append(f"cold-start missing tool {req_t!r}")

    if "conversion" in suites_list:
        req_tools = ("weavon", "weavon-native", "pandoc") if conv_mode == "both" else ("weavon", "pandoc")
        for cid in expected_conv_ids:
            if cid not in by_id:
                errors.append(f"missing conversion workload {cid!r}")
            else:
                for req_t in req_tools:
                    if req_t not in by_id[cid].get("tools", {}):
                        errors.append(f"conversion workload {cid!r} missing tool {req_t!r}")

    if "pdf" in suites_list:
        for pid in EXPECTED_PDF_IDS:
            if pid not in by_id:
                errors.append(f"missing PDF workload {pid!r}")
            else:
                for eng in EXPECTED_PDF_ENGINES:
                    if eng not in by_id[pid].get("tools", {}):
                        errors.append(f"PDF workload {pid!r} missing engine {eng!r}")

    if "release-assets" in suites_list:
        ra = data.get("release_assets")
        if not isinstance(ra, dict):
            errors.append("release_assets must be an object when release-assets suite ran")
        else:
            if not _is_nonempty_str(ra.get("tag")):
                errors.append("release_assets.tag must be a non-empty string")
            if not _is_hex64(ra.get("checksums_sha256")):
                errors.append("release_assets.checksums_sha256 must be a 64-char hex digest")
            targets = ra.get("targets")
            if not isinstance(targets, list):
                errors.append("release_assets.targets must be a list")
            else:
                seen_targets = set()
                for t in targets:
                    if not isinstance(t, dict):
                        errors.append("release_assets.targets entry must be an object")
                        continue
                    tname = t.get("target")
                    seen_targets.add(tname)
                    if not _is_pos_int(t.get("archive_bytes")):
                        errors.append(f"release_assets[{tname}].archive_bytes must be a positive integer")
                    if not _is_hex64(t.get("archive_sha256")):
                        errors.append(f"release_assets[{tname}].archive_sha256 must be a 64-char hex digest")
                    if not _is_pos_int(t.get("binary_bytes")):
                        errors.append(f"release_assets[{tname}].binary_bytes must be a positive integer")
                    if not _is_hex64(t.get("binary_sha256")):
                        errors.append(f"release_assets[{tname}].binary_sha256 must be a 64-char hex digest")
                for req_target in EXPECTED_RELEASE_TARGETS:
                    if req_target not in seen_targets:
                        errors.append(f"release_assets missing target {req_target!r}")

    if "wasm" in suites_list:
        wb = data.get("wasm_bundles")
        if not isinstance(wb, list):
            errors.append("wasm_bundles must be a list when wasm suite ran")
        else:
            seen_wb = set()
            for entry in wb:
                if not isinstance(entry, dict):
                    errors.append("wasm_bundles entry must be an object")
                    continue
                bid = entry.get("id")
                seen_wb.add(bid)
                raw_b = entry.get("raw_bytes")
                gz_b = entry.get("gzip_bytes")
                if not _is_pos_int(raw_b):
                    errors.append(f"wasm_bundles[{bid}].raw_bytes must be a positive integer")
                if not _is_pos_int(gz_b):
                    errors.append(f"wasm_bundles[{bid}].gzip_bytes must be a positive integer")
                if _is_pos_int(raw_b) and _is_pos_int(gz_b) and gz_b > raw_b:
                    errors.append(f"wasm_bundles[{bid}].gzip_bytes ({gz_b}) > raw_bytes ({raw_b})")
                if not _is_hex64(entry.get("sha256")):
                    errors.append(f"wasm_bundles[{bid}].sha256 must be a 64-char hex digest")
            for req_wb in EXPECTED_WASM_BUNDLES:
                if req_wb not in seen_wb:
                    errors.append(f"wasm_bundles missing bundle {req_wb!r}")
        for wid in EXPECTED_WASM_IDS:
            if wid not in by_id:
                errors.append(f"missing WASM workload {wid!r}")

    if "probe" in data:
        errors.extend(speed_probe.validate_probe(data))

    if "target_100x" in data:
        t100 = data["target_100x"]
        if not isinstance(t100, dict):
            errors.append("target_100x must be an object")
        else:
            expected_t100 = bench_suite.summarize_target_100x(
                workloads if isinstance(workloads, list) else [],
                machine if isinstance(machine, dict) else {},
                settings if isinstance(settings, dict) else {},
            )
            if expected_t100 is None:
                errors.append("target_100x present without md-html workload")
            else:
                for key in ("compat_speedup", "native_speedup", "meets_target_compat", "meets_target_native"):
                    if t100.get(key) != expected_t100.get(key):
                        errors.append(
                            f"target_100x.{key} ({t100.get(key)!r}) != expected ({expected_t100.get(key)!r})"
                        )
                if "publishable" in t100 and t100.get("publishable") != expected_t100.get("publishable"):
                    errors.append(
                        f"target_100x.publishable ({t100.get('publishable')!r}) != expected ({expected_t100.get('publishable')!r})"
                    )

    errors.extend(find_local_path_leaks(data))
    return errors


def discover_v2_result_files(results_dir: pathlib.Path) -> list[pathlib.Path]:
    """Find all schema-v2 result files under `benchmarks/results/`."""
    found: list[pathlib.Path] = []
    if not results_dir.is_dir():
        return found
    for path in sorted(results_dir.glob("*.json")):
        if path.name.startswith("."):
            continue
        try:
            raw = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, UnicodeDecodeError, json.JSONDecodeError):
            found.append(path)
            continue
        if isinstance(raw, dict) and (
            raw.get("schema_version") == bench_suite.SCHEMA_VERSION
            or raw.get("kind") == bench_suite.RESULT_KIND
        ):
            found.append(path)
    return found


def validate_file(path: pathlib.Path, *, root: pathlib.Path = ROOT) -> list[str]:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as err:
        return [f"failed to read JSON: {err}"]
    return validate_result(data, root=root)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("files", nargs="*", type=pathlib.Path, help="result files to validate (default: all schema-v2 files in benchmarks/results/)")
    parser.add_argument("--root", type=pathlib.Path, default=ROOT, help="repository root for input SHA-256 verification")
    args = parser.parse_args(argv)

    paths = list(args.files) if args.files else discover_v2_result_files(args.root / "benchmarks" / "results")
    if not paths:
        print("verify_results: no schema-v2 result files found", file=sys.stderr)
        return 1

    failed = 0
    for path in paths:
        errs = validate_file(path, root=args.root)
        if errs:
            failed += 1
            print(f"FAIL {path} ({len(errs)} error(s)):", file=sys.stderr)
            for err in errs:
                print(f"  - {err}", file=sys.stderr)
        else:
            print(f"OK   {path}")

    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
