"""The measured facts of the Weavon website.

Each number here comes from a receipt in the repository:

- `spec/capabilities.json`, `spec/corpus.json` and `spec/pandoc-testsuite.json`
  (read at build time by `build_site.py`),
- `docs/SERVER.md` and `docs/ISSUES.md` (server matrix),
- `crates/weavon-lua/MODULES.md` (Lua API names) and
  `spec/inventory/highlight-languages.json` (highlighting), which
  `build_site.py` checks against `LUA` and `HIGHLIGHT_LANGUAGES`,
- `docs/BENCHMARKS.md` (all benchmark tables and raw release JSON),
- `README.md` (install, features, differences from Pandoc),
- the schema-v2 result files of `tools/bench/suite.py` in `benchmarks/results/`
  (`WALL_ROWS`, `COLD_START`, `BINARY_SIZES`, `WASM_BUNDLES`, `PDF_ENGINES_*`,
  release assets), one file for each platform.

`tools/measure/test_site_seo.py` checks the release rows against the raw
data in `benchmarks/results/0.1.0-macos-arm64.json` and verifies every site
table and claim against this module.
"""

from __future__ import annotations

import json
import math
import re
import sys
import tomllib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from api_inventory import wasm_operations  # noqa: E402
from source_anchor import Source  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]

SITE_URL = "https://weavon.org"
ORIGIN = f"{SITE_URL}/"
REPO_URL = "https://github.com/weavon/weavon"
IDEAS_URL = f"{REPO_URL}/discussions/new?category=ideas"
ISSUES_URL = f"{REPO_URL}/issues"

# Deterministic pinned commit recorded in generated JSON so `build_site.py --check`
# stays reproducible across commits and CI runners. It names the site source,
# not the build that the benchmarks measured.
SITE_COMMIT = "3960483"
SITE_DATE = "2026-12-27"

DYNAMIC_LIBS_MACOS = ("/usr/lib/libSystem.B.dylib",)

UNRECORDED_RUN_STATE = "unrecorded run, replace"

# Each published speed, memory, and size number reads its value from the
# schema-v2 files of `tools/bench/suite.py` in this directory, one file for each
# platform, all from one run of `.github/workflows/benchmarks.yml`.
# `bench_result_files` finds them by content, so a new run needs no code change.
# The headline platform supplies the numbers that the site states without a
# platform table.
BENCH_RESULTS_DIR = "benchmarks/results"
PLATFORM_NAMES = {"macos-arm64": "macOS ARM64", "linux-x86_64": "Linux x86_64", "windows-x86_64": "Windows x86_64"}
HEADLINE_PLATFORM = "macos-arm64"
HEADLINE_TARGET = "aarch64-apple-darwin"

RESULT_FILES = {
    "conformance": "spec/capabilities.json",
    "server_summary": "spec/server-summary.json",
}

_LUA_VALID_STATES = frozenset({"equal", "different", "absent"})
_LUA_SUMMARY_RE = re.compile(
    r"^Names of Pandoc:\s*(\d+)\.\s*Equal\s+(\d+),\s*different\s+(\d+),\s*absent\s+(\d+)\.\s*$",
    re.MULTILINE,
)
_SERVER_LINE_RE = re.compile(
    r"In the full server matrix recorded for (v\d+\.\d+\.\d+), "
    r"([\d,]+) of ([\d,]+) units match (Pandoc \d+\.\d+) \(([0-9.]+)%\)"
    r"(?:, and the other (\d+) units are deliberate differences documented in \[ISSUES\.md\]\(ISSUES\.md\) \(([^)]*)\))?\. "
    r"(\d+) of (\d+) parity groups pass over both HTTP and CGI, "
    r"and (\d+) of (\d+) contract cases pass\."
)
_SERVER_RUN_RE = re.compile(
    r"The run gives each request a time limit of (\d+) seconds, except the requests that test the time limit\. "
    r"([\d,]+) units are not comparable, because the oracle stopped or gave two different answers\."
)


def parse_distinct_json_list(path: Path, label: str) -> list[str]:
    """Reads a JSON list of distinct non-empty strings."""
    data = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(data, list) or not data:
        raise ValueError(f"{label} ({path}) must be a non-empty JSON list")
    seen: set[str] = set()
    items: list[str] = []
    for index, item in enumerate(data):
        if not isinstance(item, str) or not item.strip():
            raise ValueError(f"{label} ({path}) item {index} must be a non-empty string")
        if item in seen:
            raise ValueError(f"{label} ({path}) contains duplicate entry {item!r}")
        seen.add(item)
        items.append(item)
    return items


def parse_lua_modules(path: Path) -> dict[str, int]:
    """Strictly parses and validates every table row in `crates/weavon-lua/MODULES.md`."""
    text = re.sub(r"<!--.*?-->", "", path.read_text(encoding="utf-8"), flags=re.S)
    lines = text.splitlines()
    header_idx: int | None = None
    for idx, line in enumerate(lines):
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")] if line.strip().startswith("|") else []
        if len(cells) == 2 and cells == ["name", "state"]:
            header_idx = idx
            break
    if header_idx is None or header_idx + 1 >= len(lines):
        raise ValueError(f"{path}: missing '| name | state |' table header")

    sep_line = lines[header_idx + 1].strip()
    if not (sep_line.startswith("|") and sep_line.endswith("|")):
        raise ValueError(f"{path}:{header_idx + 2}: missing Markdown table separator row")
    sep_cells = [cell.strip() for cell in sep_line[1:-1].split("|")]
    if len(sep_cells) != 2 or not all(re.fullmatch(r":?-{3,}:?", cell) for cell in sep_cells):
        raise ValueError(f"{path}:{header_idx + 2}: invalid Markdown table separator row {sep_line!r}")

    rows: dict[str, str] = {}
    in_table = True
    for line_no, raw in enumerate(lines[header_idx + 2 :], start=header_idx + 3):
        stripped = raw.strip()
        if not stripped:
            in_table = False
            continue
        if not in_table:
            if stripped.startswith("|"):
                raise ValueError(f"{path}:{line_no}: unexpected table row after end of Lua table")
            continue
        if not (stripped.startswith("|") and stripped.endswith("|")):
            raise ValueError(f"{path}:{line_no}: malformed Lua table row {raw!r}")
        cells = [cell.strip() for cell in stripped[1:-1].split("|")]
        if len(cells) != 2:
            raise ValueError(f"{path}:{line_no}: expected 2 columns in Lua table row, got {len(cells)}: {raw!r}")
        name_match = re.fullmatch(r"`([^`]+)`", cells[0])
        if not name_match or not name_match.group(1).strip():
            raise ValueError(f"{path}:{line_no}: Lua name cell must be backtick-wrapped, got {cells[0]!r}")
        name = name_match.group(1)
        state = cells[1]
        if state not in _LUA_VALID_STATES:
            raise ValueError(
                f"{path}:{line_no}: invalid Lua state {state!r} for {name!r} "
                f"(expected one of {sorted(_LUA_VALID_STATES)})"
            )
        if name in rows:
            raise ValueError(f"{path}:{line_no}: duplicate Lua API name {name!r}")
        rows[name] = state

    if not rows:
        raise ValueError(f"{path}: Lua interface table has no rows")

    equal = sum(1 for state in rows.values() if state == "equal")
    different = sum(1 for state in rows.values() if state == "different")
    absent = sum(1 for state in rows.values() if state == "absent")
    total = len(rows)

    summary = _LUA_SUMMARY_RE.search(text)
    if summary:
        s_total, s_equal, s_diff, s_absent = (int(summary.group(i)) for i in range(1, 5))
        if (s_total, s_equal, s_diff, s_absent) != (total, equal, different, absent):
            raise ValueError(
                f"{path}: summary line ({s_total} total, {s_equal} equal, {s_diff} different, {s_absent} absent) "
                f"disagrees with table rows ({total} total, {equal} equal, {different} different, {absent} absent)"
            )

    return {"equal": equal, "total": total}


def _is_suite_v2(data: dict) -> bool:
    return data.get("kind") == "weavon-benchmark-result" and int(data.get("schema_version", 0)) == 2


def _suite_v2_measured_by(data: dict, path: Path) -> str:
    measured_utc = str(data.get("measured_utc", "")).strip()
    if not measured_utc:
        raise ValueError(f"{path}: schema v2 benchmark result missing measured_utc")
    commit = str((data.get("weavon") or {}).get("short_commit") or "").strip()
    cmd = str((data.get("settings") or {}).get("command") or "tools/bench/suite.py").strip()
    suffix = f", commit {commit}" if commit else ""
    return f"{cmd} ({measured_utc}{suffix})"


def load_result_json(path: Path, label: str) -> dict:
    """Loads a required JSON result file and validates its `measured_by` field (or suite v2 metadata)."""
    if not path.is_file():
        raise ValueError(f"missing required result file for {label}: {path}")
    data = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(data, dict):
        raise ValueError(f"{label} ({path}) must be a JSON object")
    if _is_suite_v2(data):
        data = dict(data)
        data.setdefault("measured_by", _suite_v2_measured_by(data, path))
        return data
    measured_by = data.get("measured_by")
    if not isinstance(measured_by, str) or not measured_by.strip():
        raise ValueError(f"{label} ({path}) is missing a non-empty 'measured_by' field")
    return data


def bench_result_files(root: Path = ROOT) -> dict[str, str]:
    """Returns {platform_id: path} of the schema-v2 result files in `BENCH_RESULTS_DIR`.

    Fails unless each platform of `PLATFORM_NAMES` has exactly one file and all
    files measure the same commit.
    """
    found: dict[str, str] = {}
    commits: dict[str, str] = {}
    for path in sorted((root / BENCH_RESULTS_DIR).glob("*.json")):
        if path.name.startswith("._"):
            # On exFAT, macOS writes file metadata to `._` AppleDouble files.
            continue
        doc = json.loads(path.read_text(encoding="utf-8"))
        if not isinstance(doc, dict) or not _is_suite_v2(doc):
            continue
        rel = path.relative_to(root).as_posix()
        platform = str(doc.get("platform_id"))
        if platform not in PLATFORM_NAMES:
            raise ValueError(f"{rel}: unknown platform_id {platform!r}")
        if platform in found:
            raise ValueError(f"two result files for {platform}: {found[platform]} and {rel}, keep one")
        found[platform] = rel
        commits[rel] = str(doc["weavon"]["commit"])
    missing = [p for p in PLATFORM_NAMES if p not in found]
    if missing:
        raise ValueError(
            "missing required result file for "
            + ", ".join(f"bench.{p}" for p in missing)
            + f": no schema-v2 file with that platform_id in {BENCH_RESULTS_DIR}/"
        )
    if len(set(commits.values())) != 1:
        raise ValueError(f"result files measure different commits: {commits}")
    return {p: found[p] for p in PLATFORM_NAMES}


def bench_source_keys(files: dict[str, str]) -> dict[str, str]:
    """Maps the fact source keys `bench` and `bench.<platform>` to result file paths."""
    return {"bench": files[HEADLINE_PLATFORM], **{f"bench.{p}": rel for p, rel in files.items()}}


def _platform_label(machine: dict) -> str:
    """Names the runner and the CPU that a schema-v2 result file records."""
    return f"a GitHub Actions {machine['ci_runner']} runner with {machine['cpu_model']}, {machine['core_count']} cores, and {machine['os']}"


def parse_bench_result(root: Path, rel: str) -> dict:
    """Reads one schema-v2 result file of `tools/bench/suite.py` for one platform.

    Every speed, memory, and size number of the site comes from these fields:
    `workloads[].tools.*.median_ms` and `.peak_memory_mib`, `workloads[].comparison`,
    `tools.*.binary_bytes`, `release_assets.targets[]`, and `wasm_bundles[]`.
    """
    path = root / rel
    if not path.is_file():
        raise ValueError(f"missing benchmark result file: {path}")
    doc = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(doc, dict) or not _is_suite_v2(doc):
        raise ValueError(f"{path}: not a schema-v2 weavon-benchmark-result file")
    workloads = [w for w in doc["workloads"] if isinstance(w, dict)]
    by_suite: dict[str, list[dict]] = {}
    for w in workloads:
        by_suite.setdefault(str(w["suite"]), []).append(w)
    for suite in ("cold-start", "conversion", "pdf", "wasm"):
        if not by_suite.get(suite):
            raise ValueError(f"{path}: no {suite} workloads")
    weavon_version = re.match(r"weavon (\d+\.\d+\.\d+)\b", str(doc["weavon"]["version"]))
    if weavon_version is None:
        raise ValueError(f"{path}: weavon.version does not start with 'weavon X.Y.Z'")
    machine = doc["machine"]
    settings = doc["settings"]
    tools = doc["tools"]

    versions = {}
    for key in ("weavon", "pandoc"):
        banner = str(tools[key]["version"])
        version = re.match(rf"{key} (\d+(?:\.\d+)+)\b", banner)
        if version is None:
            raise ValueError(f"{path}: invalid {key} version {banner!r}")
        versions[key] = version[1]

    conversion = by_suite["conversion"]
    wall_rows = [
        (
            str(w["label"]),
            float(w["tools"]["weavon"]["median_ms"]),
            float(w["tools"]["pandoc"]["median_ms"]),
            float(w["tools"]["weavon"]["peak_memory_mib"]),
            float(w["tools"]["pandoc"]["peak_memory_mib"]),
        )
        for w in conversion
    ]
    cold = by_suite["cold-start"][0]
    pdf_rows = [
        (
            str(w["id"]).removeprefix("pdf-"),
            str(w["label"]),
            key,
            str(t["version"]),
            float(t["median_ms"]),
            float(t["peak_memory_mib"]),
            t.get("pdf_bytes"),
            t.get("pdf_pages"),
        )
        for w in by_suite["pdf"]
        for key, t in w["tools"].items()
    ]
    wasm = {str(w["id"]): w["tools"] for w in by_suite["wasm"]}
    release = doc["release_assets"]
    return {
        "path": rel,
        "platform": str(doc["platform_id"]),
        "versions": versions,
        "measuredBy": _suite_v2_measured_by(doc, path),
        "method": {
            "date": str(doc["measured_utc"])[:10],
            "commit": str(doc["weavon"]["short_commit"]),
            "platform": PLATFORM_NAMES[str(doc["platform_id"])],
            "where": f"a GitHub Actions {PLATFORM_NAMES[str(doc['platform_id'])]} runner",
            "machine": _platform_label(machine),
            "runner": str(machine["ci_runner"]),
            "cpu": str(machine["cpu_model"]),
            "cores": int(machine["core_count"]),
            "os": str(machine["os"]),
            "runs": int(settings["conversion_runs"]),
            "warmup": int(settings["conversion_warmup"]),
            "pdfRuns": int(settings["pdf_runs"]),
            "pdfWarmup": int(settings["pdf_warmup"]),
            "wasmRuns": int(settings["wasm_runs"]),
            "wasmWarmup": int(settings["wasm_warmup"]),
            "metric": "median wall time of interleaved runs and median peak memory",
            "command": str(settings["command"]),
        },
        "wallRows": wall_rows,
        "wallSlugs": [str(w["id"]) for w in conversion],
        "speedups": [
            float(w["tools"]["pandoc"]["median_ms"]) / float(w["tools"]["weavon"]["median_ms"]) for w in conversion
        ],
        "rssRatios": [
            float(w["tools"]["pandoc"]["peak_memory_mib"]) / float(w["tools"]["weavon"]["peak_memory_mib"])
            for w in conversion
        ],
        "outputsEqual": sum(1 for w in conversion if w["comparison"]["output_equal"] is True),
        "inputBytes": {str(w["id"]): int(w["input"]["bytes"]) for w in conversion},
        "coldStart": {
            "weavonMs": float(cold["tools"]["weavon"]["median_ms"]),
            "weavonRssMiB": float(cold["tools"]["weavon"]["peak_memory_mib"]),
            "pandocMs": float(cold["tools"]["pandoc"]["median_ms"]),
            "pandocRssMiB": float(cold["tools"]["pandoc"]["peak_memory_mib"]),
            "speedup": float(cold["comparison"]["speedup_median"]),
        },
        "weavonBinaryBytes": int(doc["weavon"]["binary_bytes"]),
        "pandocBinaryBytes": int(tools["pandoc"]["binary_bytes"]),
        "pdfRows": pdf_rows,
        "pdfTools": {
            key: (str(tools[key]["version"]), int(tools[key]["binary_bytes"]), int(tools[key]["external_engines"]), len(tools[key]["shared_libs"]))
            for key in dict.fromkeys(row[2] for row in pdf_rows)
        },
        "wasmBundles": [(str(b["label"]), int(b["raw_bytes"]), int(b["gzip_bytes"])) for b in doc["wasm_bundles"]],
        "wasmSpeed": {
            "runtime": f"Node.js {tools['node']['version']}",
            "inputBytes": int(next(w for w in by_suite["wasm"] if w["id"] == "wasm-md-html")["input"]["bytes"]),
            "instMs": float(wasm["wasm-instantiate"]["weavon-wasm-dist"]["median_ms"]),
            "mdMs": float(wasm["wasm-md-html"]["weavon-wasm-dist"]["median_ms"]),
            "cmMs": float(wasm["wasm-cm-html"]["weavon-wasm-dist"]["median_ms"]),
            "distWasmInstMs": float(wasm["wasm-instantiate"]["weavon-wasm-dist-wasm"]["median_ms"]),
            "distWasmMdMs": float(wasm["wasm-md-html"]["weavon-wasm-dist-wasm"]["median_ms"]),
            "distWasmCmMs": float(wasm["wasm-cm-html"]["weavon-wasm-dist-wasm"]["median_ms"]),
        },
        "measuredVersion": weavon_version[1],
        "measuredPandocVersion": versions["pandoc"],
        "releaseVersion": str(release["tag"]).lstrip("v"),
        "releaseAssets": [
            {
                "platform": str(t["platform"]),
                "target": str(t["target"]),
                "binary": str(t["binary_name"]),
                "binaryBytes": int(t["binary_bytes"]),
                "archive": str(t["archive_name"]),
                "archiveExt": str(t["archive_ext"]),
                "archiveBytes": int(t["archive_bytes"]),
                "archiveSha256": str(t["archive_sha256"]),
            }
            for t in release["targets"]
        ],
    }


def unrecorded_result_sources(repo: dict) -> list[tuple[str, str]]:
    """Returns (key, result_file_path) pairs whose measured_by is still UNRECORDED_RUN_STATE."""
    measured = repo.get("measuredBy") or {}
    out: list[tuple[str, str]] = []
    for key, state in sorted(measured.items()):
        if state == UNRECORDED_RUN_STATE:
            out.append((key, repo["resultFiles"].get(key, key)))
    return out


def parse_server_record(path: Path, summary_path: Path | None = None, *, release: str, oracle: str) -> dict:
    summary_file = summary_path if summary_path is not None else path.parents[1] / RESULT_FILES["server_summary"]
    summary = load_result_json(summary_file, "server_summary")
    if summary["oracle"] != oracle:
        raise ValueError(
            f"{summary_file}: the server matrix was recorded against {summary['oracle']}, "
            f"not against the oracle {oracle}. Run the full server matrix again"
        )
    if summary["recordedFor"] != release:
        raise ValueError(
            f"{summary_file}: the server matrix was recorded for {summary['recordedFor']}, not for the release {release} "
            "of Cargo.toml. Run the full matrix of tools/server/server.py on the release binary, then tools/server/summary.py"
        )
    deliberate_groups = summary.get("deliberateGroups")
    if not isinstance(deliberate_groups, list) or not deliberate_groups:
        raise ValueError(f"{summary_file}: missing non-empty deliberateGroups list")
    for total in ("parityGroups", "checks", "contractCases"):
        if int(summary[f"{total}PassOrDeliberate"]) != int(summary[total]):
            raise ValueError(f"{summary_file}: {total}PassOrDeliberate is not equal to {total}")

    text = re.sub(r"<!--.*?-->", "", path.read_text(encoding="utf-8"), flags=re.S)
    match = _SERVER_LINE_RE.search(text)
    if not match:
        raise ValueError(f"{path}: missing recorded server parity sentence")
    recorded_for = match.group(1)
    matrix_equal = int(match.group(2).replace(",", ""))
    matrix_total = int(match.group(3).replace(",", ""))
    oracle = match.group(4)
    stated_pct = match.group(5)
    stated_deliberate = int(match.group(6)) if match.group(6) is not None else None
    stated_ids = sorted(re.findall(r"`([A-Z0-9-]+)`", match.group(7) or ""))
    groups_pass = int(match.group(8))
    groups_total = int(match.group(9))
    contracts_pass = int(match.group(10))
    contracts_total = int(match.group(11))
    if matrix_total <= 0 or matrix_equal > matrix_total:
        raise ValueError(f"{path}: invalid server matrix counts {matrix_equal} of {matrix_total}")
    expected_pct = f"{100 * matrix_equal / matrix_total:.2f}"
    if stated_pct != expected_pct:
        raise ValueError(f"{path}: server percentage {stated_pct}% disagrees with {matrix_equal}/{matrix_total} ({expected_pct}%)")
    deliberate = matrix_total - matrix_equal
    if stated_deliberate is not None and stated_deliberate != deliberate:
        raise ValueError(
            f"{path}: server deliberate unit count {deliberate} ({matrix_total} - {matrix_equal}) "
            f"disagrees with stated deliberate count {stated_deliberate}"
        )
    grouped = sum(int(group["units"]) for group in deliberate_groups)
    if deliberate != grouped:
        raise ValueError(
            f"{path}: server deliberate unit count {deliberate} ({matrix_total} - {matrix_equal}) "
            f"disagrees with documented deliberate groups total {grouped}"
        )
    if (
        int(summary["matrixEqual"]) != matrix_equal
        or int(summary["matrixTotal"]) != matrix_total
        or int(summary["parityGroupsPass"]) != groups_pass
        or int(summary["parityGroups"]) != groups_total
        or int(summary["contractCasesPass"]) != contracts_pass
        or int(summary["contractCases"]) != contracts_total
        or int(summary["deliberate"]) != deliberate
    ):
        raise ValueError(
            f"{path}: docs/SERVER.md figures ({matrix_equal}/{matrix_total}, {groups_pass}/{groups_total} groups, "
            f"{contracts_pass}/{contracts_total} contracts, {deliberate} deliberate) disagree with {summary_file}"
        )
    group_ids = sorted(str(group["id"]) for group in deliberate_groups)
    if stated_ids != group_ids:
        raise ValueError(f"{path}: server deliberate groups {stated_ids} disagree with {summary_file} ({group_ids})")
    run = _SERVER_RUN_RE.search(text)
    if not run:
        raise ValueError(f"{path}: missing server run sentence")
    if (int(run.group(1)), int(run.group(2).replace(",", ""))) != (summary["conversionTimeout"], int(summary["notComparable"])):
        raise ValueError(
            f"{path}: server time limit {run.group(1)} s and {run.group(2)} units not comparable disagree with {summary_file}"
        )
    if (recorded_for, oracle) != (summary["recordedFor"], summary["oracle"]):
        raise ValueError(
            f"{path}: server record of {recorded_for} against {oracle} disagrees with {summary_file} "
            f"({summary['recordedFor']} against {summary['oracle']})"
        )
    return {
        "recordedFor": recorded_for,
        "oracle": oracle,
        "parityGroups": groups_total,
        "parityGroupsPass": groups_pass,
        "checks": int(summary["checks"]),
        "checksPass": int(summary["checksPass"]),
        "contractCases": contracts_total,
        "contractCasesPass": contracts_pass,
        "matrixEqual": matrix_equal,
        "matrixTotal": matrix_total,
        "notComparable": int(summary["notComparable"]),
        "conversionTimeout": int(summary["conversionTimeout"]),
        "deliberate": deliberate,
        "deliberateGroups": [dict(group) for group in deliberate_groups],
        "measured_by": summary["measured_by"],
    }


def _parse_rust_string_slice(source: Source, const_name: str) -> list[str]:
    match = source.search(rf"const\s+{const_name}\s*:\s*&\[&str\]\s*=\s*&\[(.*?)\];", re.S)
    body = re.sub(r"#\[[^\]]*\]", "", match.group(1))
    return re.findall(r'"([^"]+)"', body)


def native_formats(root: Path) -> tuple[list[str], list[str]]:
    source = Source(__file__, root / "crates/weavon/src/formats.rs")
    return _parse_rust_string_slice(source, "NATIVE_READERS"), _parse_rust_string_slice(source, "NATIVE_WRITERS")


UNSAFE_OVERRIDE = re.compile(r"#!?\[(?:allow|deny|expect)\(\s*unsafe_code\b")


def has_unsafe_override(src_dir: Path) -> bool:
    """True when a Rust file under `src_dir` allows or denies `unsafe_code` in place of the workspace `forbid`."""
    if not src_dir.is_dir():
        return False
    for rs in src_dir.rglob("*.rs"):
        if rs.name.startswith("._"):
            continue
        if UNSAFE_OVERRIDE.search(rs.read_text(encoding="utf-8", errors="ignore")):
            return True
    return False


def load_repo_facts(root: Path = ROOT) -> dict:
    """Reads and validates all repository-sourced facts from their single authoritative files."""
    cargo = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    ws = cargo["workspace"]
    pkg = ws["package"]
    weavon_version = pkg["version"]
    msrv = pkg["rust-version"]
    members: list[str] = list(ws["members"])

    published = 0
    forbid_unsafe = 0
    unsafe_boundary: list[str] = []
    for member in members:
        member_path = root / member
        m_toml = tomllib.loads((member_path / "Cargo.toml").read_text(encoding="utf-8"))
        if m_toml["package"].get("publish", True) is not False:
            published += 1
        if has_unsafe_override(member_path / "src"):
            unsafe_boundary.append(Path(member).name)
        else:
            forbid_unsafe += 1
    unsafe_boundary.sort()

    toolchain = tomllib.loads((root / "rust-toolchain.toml").read_text(encoding="utf-8"))["toolchain"]["channel"]

    changelog_text = (root / "CHANGELOG.md").read_text(encoding="utf-8")
    release_dates = dict(re.findall(r"^## \[(\d+\.\d+\.\d+)\] - (\d{4}-\d{2}-\d{2})\s*$", changelog_text, re.M))
    if weavon_version not in release_dates:
        raise ValueError(f"{root / 'CHANGELOG.md'}: missing release heading for version {weavon_version}")
    release_date = release_dates[weavon_version]

    oracle_data = json.loads((root / "spec/inventory/oracle.json").read_text(encoding="utf-8"))
    oracle_ver_raw = str(oracle_data.get("version", "")).strip()
    oracle_match = re.fullmatch(r"pandoc\s+(\d+\.\d+(?:\.\d+)?)", oracle_ver_raw)
    if not oracle_match:
        raise ValueError(f"{root / 'spec/inventory/oracle.json'}: invalid oracle version {oracle_ver_raw!r}")
    pandoc_version = oracle_match.group(1)

    caps = json.loads((root / "spec/capabilities.json").read_text(encoding="utf-8"))
    baseline = json.loads((root / "spec/baseline.json").read_text(encoding="utf-8"))
    units = caps["summary"]["units"]
    passing_units = int(units["passing"])
    total_units = int(units["total"])
    baseline_count = len(baseline["passing"])
    if baseline_count != passing_units:
        raise ValueError(
            f"spec/baseline.json has {baseline_count} passing units, "
            f"disagreeing with spec/capabilities.json ({passing_units})"
        )

    in_formats = parse_distinct_json_list(root / "spec/inventory/input-formats.json", "input-formats")
    out_formats = parse_distinct_json_list(root / "spec/inventory/output-formats.json", "output-formats")
    highlight_langs = parse_distinct_json_list(root / "spec/inventory/highlight-languages.json", "highlight-languages")
    ext_inv = json.loads((root / "spec/inventory/extensions.json").read_text(encoding="utf-8"))
    opt_inv = json.loads((root / "spec/inventory/options.json").read_text(encoding="utf-8"))
    ext_names = ext_inv["extensions"] if isinstance(ext_inv, dict) else ext_inv
    opt_entries = opt_inv["options"] if isinstance(opt_inv, dict) else opt_inv
    if not isinstance(ext_names, list) or len(set(ext_names)) != len(ext_names):
        raise ValueError("spec/inventory/extensions.json contains duplicate or invalid extension names")
    if not isinstance(opt_entries, list) or not opt_entries:
        raise ValueError("spec/inventory/options.json must be a non-empty list")
    opt_keys = [
        (tuple(entry.get("long", ())), tuple(entry.get("short", ())))
        if isinstance(entry, dict)
        else entry
        for entry in opt_entries
    ]
    if len(set(opt_keys)) != len(opt_keys):
        raise ValueError("spec/inventory/options.json contains duplicate option entries")
    if len(caps["input_formats"]) != len(in_formats):
        raise ValueError("spec/capabilities.json input_formats count differs from spec/inventory/input-formats.json")
    if len(caps["output_formats"]) != len(out_formats):
        raise ValueError("spec/capabilities.json output_formats count differs from spec/inventory/output-formats.json")
    if len(caps["extensions"]) != len(ext_names):
        raise ValueError("spec/capabilities.json extensions count differs from spec/inventory/extensions.json")
    if len(caps["options"]) != len(opt_entries):
        raise ValueError("spec/capabilities.json options count differs from spec/inventory/options.json")

    native_readers, native_writers = native_formats(root)

    terms_lines = (root / "crates/weavon-data/data/terms.tsv").read_text(encoding="utf-8").splitlines()[1:]
    translated_tags = len({line.split("\t", 1)[0] for line in terms_lines if line.strip()})

    syn_xml_names = re.findall(
        r'<language\b[^>]*name="([^"]+)"',
        (root / "crates/weavon-highlight/data/syntax-definitions.txt").read_text(encoding="utf-8"),
    )
    kde_defs = sum(1 for name in syn_xml_names if name != "Alerts")
    rust_defs = sum(
        len(re.findall(r"^\s*pub\(crate\)\s+fn\s+(\w+)\s*\(\)", path.read_text(encoding="utf-8"), re.M))
        for path in (root / "crates/weavon-highlight/clean_defs").glob("*.rs")
        if not path.name.startswith("._")
    )
    replay_lines = (root / "crates/weavon-highlight/data/replay.txt").read_text(encoding="utf-8").splitlines()
    replay_cases = sum(1 for line in replay_lines if line.startswith(("m ", "s ")))

    lua = parse_lua_modules(root / "crates/weavon-lua/MODULES.md")
    server = parse_server_record(
        root / "docs/SERVER.md",
        root / RESULT_FILES["server_summary"],
        release=f"v{weavon_version}",
        oracle=f"Pandoc {pandoc_version}",
    )

    byte_identical = int(units["byte_identical"])
    skipped_units = int(units["skipped"])
    regressed_units = int(units["regressions"])

    bench_files = bench_result_files(root)
    bench = {platform: parse_bench_result(root, rel) for platform, rel in bench_files.items()}
    head = bench[HEADLINE_PLATFORM]
    release_assets_raw = head["releaseAssets"]
    release_binary_sizes = [
        (
            str(r["platform"]),
            str(r["target"]),
            str(r["binary"]),
            int(r["binaryBytes"]),
            str(r["archiveExt"]),
            int(r["archiveBytes"]),
        )
        for r in release_assets_raw
    ]
    headline_entry = next((r for r in release_assets_raw if r["target"] == HEADLINE_TARGET), None)
    if headline_entry is None:
        raise ValueError(f"{head['path']}: release_assets has no {HEADLINE_TARGET} target")
    headline_binary_bytes = int(headline_entry["binaryBytes"])
    binary_sizes = [
        ("weavon", f"Weavon v{head['releaseVersion']} (macOS ARM64 release binary)", headline_binary_bytes),
        ("pandoc", f"Pandoc {pandoc_version} release binary", head["pandocBinaryBytes"]),
    ]
    for r in release_assets_raw:
        if not re.fullmatch(r"[0-9a-f]{64}", r["archiveSha256"]):
            raise ValueError(f"{head['path']}: invalid archive_sha256 for {r['archive']!r}")

    corpus_data = json.loads((root / "spec/corpus.json").read_text(encoding="utf-8"))
    corpus = {
        "passing": int(corpus_data["totals"]["pass"]),
        "total": int(corpus_data["totals"]["units"]),
        "documents": int(corpus_data["totals"]["units"]) // len(corpus_data["by_target"]),
        "formats": len(corpus_data["by_target"]),
    }

    suite_data = json.loads((root / "spec/pandoc-testsuite.json").read_text(encoding="utf-8"))
    suite_oracle = str(suite_data["oracle"]).strip()
    suite_baseline = json.loads((root / "spec/pandoc-testsuite-baseline.json").read_text(encoding="utf-8"))
    suite = {
        "passing": int(suite_data["totals"]["pass"]),
        "failing": int(suite_data["totals"]["fail"]),
        "total": int(suite_data["totals"]["run"]),
        "oracle": suite_oracle.replace("pandoc ", "Pandoc "),
        "excluded": len(json.loads((root / "tools/pandoc-testsuite/exclusions.json").read_text(encoding="utf-8"))["exclusions"]),
        "units": int(suite_data["totals"]["units"]),
        "notApplicable": int(suite_data["totals"]["unsupported"]),
        "regressions": len(set(suite_baseline["passing"]) - set(suite_data["passing"])),
    }

    migration = (root / "crates/weavon-migrate-rules/src/lib.rs").read_text(encoding="utf-8")
    limit = re.search(r"pub const MAX_BYTES: usize = ([0-9]+) << 20;", migration)
    if limit is None:
        raise ValueError("Cannot read the migration scanner's per-file limit")
    release_yml = (root / ".github/workflows/release.yml").read_text(encoding="utf-8")
    release_targets = re.findall(r"^\s*- target:\s*(\S+)\s*$", release_yml, re.M)

    return {
        "weavonVersion": weavon_version,
        "releaseDate": release_date,
        "releaseDates": release_dates,
        "pandocVersion": pandoc_version,
        "msrv": msrv,
        "rustToolchain": toolchain,
        "crates": len(members),
        "cratesPublished": published,
        "migrationLimit": f"{limit[1]} MiB",
        "cratesForbidUnsafe": forbid_unsafe,
        "cratesUnsafeBoundary": tuple(unsafe_boundary),
        "workspaceMembers": [Path(m).name for m in members],
        "releaseTargets": release_targets,
        "releaseTargetCount": len(release_targets),
        "conformance": {
            "passing": passing_units,
            "total": total_units,
            "byteIdentical": byte_identical,
            "skipped": skipped_units,
            "deliberate": total_units - passing_units,
            "regressions": regressed_units,
        },
        "inputFormats": {
            "passing": int(caps["summary"]["input_formats"]["passing"]),
            "partial": int(caps["summary"]["input_formats"].get("partial", 0)),
            "total": len(in_formats),
            "nativeTotal": len(in_formats) + len(native_readers),
        },
        "outputFormats": {
            "passing": int(caps["summary"]["output_formats"]["passing"]),
            "partial": int(caps["summary"]["output_formats"].get("partial", 0)),
            "notApplicable": int(caps["summary"]["output_formats"].get("not_applicable", 0)),
            "total": len(out_formats),
            "nativeTotal": len(out_formats) + len(native_writers),
        },
        "extensions": {
            "passing": int(caps["summary"]["extensions"]["passing"]),
            "total": len(ext_names),
        },
        "options": {
            "passing": int(caps["summary"]["options"]["passing"]),
            "partial": int(caps["summary"]["options"].get("partial", 0)),
            "notApplicable": int(caps["summary"]["options"].get("not_applicable", 0)),
            "total": len(opt_entries),
        },
        "highlightLanguages": len(highlight_langs),
        "highlightKdeDefs": kde_defs,
        "highlightRustDefs": rust_defs,
        "highlightReplayCases": replay_cases,
        "translatedLanguageTags": translated_tags,
        "lua": lua,
        "server": server,
        "corpus": corpus,
        "pandocTestSuite": suite,
        "bench": bench,
        "wallMethod": head["method"],
        "wallRows": head["wallRows"],
        "wallSlugs": head["wallSlugs"],
        "coldStart": head["coldStart"],
        "binarySizes": binary_sizes,
        "binaryBytes": {key: size for key, _, size in binary_sizes},
        "headlineBinaryBytes": headline_binary_bytes,
        "benchmarkedBinaryBytes": head["weavonBinaryBytes"],
        "wasmBundles": head["wasmBundles"],
        "wasmSpeed": head["wasmSpeed"],
        "measuredVersion": head["measuredVersion"],
        "measuredPandocVersion": head["measuredPandocVersion"],
        "releaseBinaryVersion": head["releaseVersion"],
        "releaseBinarySizes": release_binary_sizes,
        "releaseAssets": release_assets_raw,
        "headlineTarget": HEADLINE_TARGET,
        "resultFiles": {**RESULT_FILES, **bench_source_keys(bench_files)},
        "measuredBy": {
            **{f"bench.{platform}": b["measuredBy"] for platform, b in bench.items()},
            "conformance": str(caps.get("generated_by") or UNRECORDED_RUN_STATE),
            "server_summary": server["measured_by"],
        },
    }


_REPO = load_repo_facts(ROOT)
BENCH_RESULT_FILES = bench_result_files(ROOT)
RESULT_FILES = _REPO["resultFiles"]

WEAVON_VERSION = _REPO["weavonVersion"]
RELEASE_DATE = _REPO["releaseDate"]
PANDOC_VERSION = _REPO["pandocVersion"]
MSRV = _REPO["msrv"]
RUST_TOOLCHAIN = _REPO["rustToolchain"]

# The release and the date of the conformance measurement.
MEASURED_RELEASE = f"v{WEAVON_VERSION}"
MEASURED_DATE = RELEASE_DATE

CONFORMANCE = _REPO["conformance"]
SERVER = _REPO["server"]
CORPUS = _REPO["corpus"]
PANDOC_TESTSUITE = _REPO["pandocTestSuite"]

TESTSUITE_LABEL = f"{PANDOC_TESTSUITE['oracle']} test suite"

LUA = _REPO["lua"]
HIGHLIGHT_LANGUAGES = _REPO["highlightLanguages"]
HIGHLIGHT_KDE_DEFS = _REPO["highlightKdeDefs"]
HIGHLIGHT_RUST_DEFS = _REPO["highlightRustDefs"]
HIGHLIGHT_REPLAY_CASES = _REPO["highlightReplayCases"]
TRANSLATED_LANGUAGE_TAGS = _REPO["translatedLanguageTags"]
NATIVE_INPUT_FORMATS = _REPO["inputFormats"]["nativeTotal"]
NATIVE_OUTPUT_FORMATS = _REPO["outputFormats"]["nativeTotal"]
WASM_OPERATIONS = wasm_operations(ROOT)
CRATES = _REPO["crates"]
MIGRATION_LIMIT = _REPO["migrationLimit"]
CRATES_PUBLISHED = _REPO["cratesPublished"]
CRATES_FORBID_UNSAFE = _REPO["cratesForbidUnsafe"]
CRATES_UNSAFE_BOUNDARY = _REPO["cratesUnsafeBoundary"]
RELEASE_TARGETS = _REPO["releaseTargetCount"]

COLD_START = _REPO["coldStart"]
WALL_METHOD = _REPO["wallMethod"]
WALL_ROWS = _REPO["wallRows"]
WALL_SLUGS = _REPO["wallSlugs"]
BINARY_SIZES = _REPO["binarySizes"]
BINARY_BYTES = _REPO["binaryBytes"]
HEADLINE_BINARY_BYTES = _REPO["headlineBinaryBytes"]
BENCHMARKED_BINARY_BYTES = _REPO["benchmarkedBinaryBytes"]
MEASURED_VERSION = _REPO["measuredVersion"]
MEASURED_PANDOC_VERSION = _REPO["measuredPandocVersion"]
RELEASE_BINARY_VERSION = _REPO["releaseBinaryVersion"]
RELEASE_BINARY_SIZES = _REPO["releaseBinarySizes"]
WASM_BUNDLES = _REPO["wasmBundles"]
WASM_SPEED = _REPO["wasmSpeed"]
CONFORMANCE_BYTE_IDENTICAL = CONFORMANCE["byteIdentical"]
CONFORMANCE_SKIPPED = CONFORMANCE["skipped"]
CONFORMANCE_REGRESSIONS = CONFORMANCE["regressions"]
SERVER_CHECKS = SERVER["checks"]
SERVER_DELIBERATE_GROUPS = SERVER["deliberateGroups"]

# The differences that a user can see (README "Differences from Pandoc").
DIFFERENCES = [
    ("Default citation style", "The built-in style and locales are Weavon's own work. Some citations can differ from Pandoc's default.csl.", "Use `--csl` with the style that you need."),
    ("DOCX, ODT, FODT, and PPTX styles", "Weavon writes its own default styles, because the reference documents of Pandoc are GPL. The output bytes differ.", "Use `--reference-doc` with your reference document."),
    ("EPUB stylesheet", "Weavon uses its own default stylesheet.", "Use `--css`."),
    ("Translated labels", f"Weavon has its own labels (for example Abstract) for {TRANSLATED_LANGUAGE_TAGS} language tags. Some labels differ from Pandoc.", "Put translation files in `DATADIR/translations/`."),
    ("Syntax highlighting", f"Weavon uses {HIGHLIGHT_KDE_DEFS} KDE language definitions (plus the shared Alerts helper) and {HIGHLIGHT_RUST_DEFS} Rust definitions written for Weavon.", "Use `--syntax-definition FILE.xml` to add custom languages."),
    ("`--print-default-data-file`", "Templates and some built-in data are available. Pandoc translation files are not.", "Get other files from the Pandoc distribution."),
    ("Shell completion", "Weavon makes its own completion scripts.", "None."),
    ("Limits", "Weavon stops with an error at limits for nesting depth, input size, table size, and archive size. Pandoc can use all memory or run without end on such input.", "None for normal documents."),
    ("Error messages", "Compat mode prints the Haskell call stack lines of Pandoc only for uncaught file errors, the JSON integer stop and the `mdoc` stop. Some JSON and YAML error texts differ.", "None."),
    ("Native Office round trips", "Same-format conversion can preserve unchanged package parts. Edited content can require regeneration. Cross-format conversion can lose Office-specific features.", "Check the output after a conversion that changes the document."),
    ("Embedded PDF and PDF input", "The embedded engine supports a subset of LaTeX. The PDF reader has no OCR (optical character recognition) model for scanned pages.", "Use `lualatex` for unsupported LaTeX. For scans, pass your own OCR program to `weavon extract` with `--ocr CMD`."),
]


BENCH = _REPO["bench"]
HEADLINE_BENCH = BENCH[HEADLINE_PLATFORM]


def ratio_num(ratio: float) -> str:
    """Writes a summary ratio as a whole number.

    Two runs of the same code on shared CI machines give different ratios, so a
    decimal digit states more precision than the runs support.
    """
    return f"{ratio:.0f}"


def bench_summary(bench: dict) -> dict:
    """The summary numbers of one result file. `docs/BENCHMARKS.md#summary-numbers` defines them.

    The speed ratio of a workload is `median_ms` of Pandoc divided by `median_ms` of
    Weavon, and the memory ratio is `peak_memory_mib` of Pandoc divided by that of
    Weavon. Only the workloads of the `conversion` suite count, not the cold start.
    """
    speed, rss = bench["speedups"], bench["rssRatios"]
    geomean = math.exp(sum(math.log(x) for x in speed) / len(speed))
    return {
        "speedGeomean": geomean,
        "speedMin": min(speed),
        "speedMax": max(speed),
        "rssMin": min(rss),
        "rssMax": max(rss),
        "speedGeomeanText": f"{ratio_num(geomean)}x",
        "speedRangeText": f"{ratio_num(min(speed))}x to {ratio_num(max(speed))}x",
        "rssRangeText": f"{ratio_num(min(rss))}x to {ratio_num(max(rss))}x",
    }


HEADLINE_SUMMARY = bench_summary(HEADLINE_BENCH)
_WALL_SPEEDS = HEADLINE_BENCH["speedups"]
INPUT_TEXT = f"{round(HEADLINE_BENCH['inputBytes']['md-html'] / 1e6)} MB"
INPUT_DOCX = f"{round(HEADLINE_BENCH['inputBytes']['docx-json'] / 1e3)} KB"
_CONF_PCT = f"{100 * CONFORMANCE['passing'] / CONFORMANCE['total']:.2f}%"

# Release comparison between previous and current release in plain language.
# Lead with substantial improvements, additions, and fixes; place speed and size at the end.
V02_VS_V03_ROWS = [
    (
        "Pandoc target",
        # facts:history-start
        "Pandoc 3.13 (65,891 of 65,937 units, 99.93%)",
        # facts:history-end
        f"Pandoc {PANDOC_VERSION} ({CONFORMANCE['passing']:,} of {CONFORMANCE['total']:,} stored conformance units, {_CONF_PCT}, {CONFORMANCE['deliberate']} intentional differences, {CONFORMANCE['regressions']} regressions) via `--compat=pandoc` and the `pandoc` link of `weavon setup pandoc`",
    ),
    ("Embedded PDF engine", "Croscore fonts, presets, SVG vectors, basic layout", "Word to PDF with open substitutes for the Office fonts (`weavon setup --fonts office`), CSS Paged Media, Knuth-Plass line breaking, hyphenation, microtypography, colored code highlighting, SVG `<text>` and `<tspan>` support, `.ttc` font collections, CID CFF CJK fonts, prepend and append, watermarks, Bates numbers, and built-in PDF/A-2u and PDF/UA-1 checks"),
    ("PDF reading and redaction", "Tagged PDF and basic tables, basic redaction", "Layout-aware academic multi-column PDF reader with PDF/UA `/WritingMode` for RTL and LTR text, encrypted PDF input, and `weavon redact --verify`"),
    ("Office and PDF editing", "Lossless DOCX and PPTX round-trip", "`weavon edit` replaces text, fills templates, and adds comments, tracked changes, rows, slides, and charts in DOCX, XLSX, and PPTX files. `weavon pdf` rotates, crops, merges, repairs, fills forms, stamps, signs, optimizes, and redacts PDF files. After `weavon setup git`, `git merge` merges Word files"),
    ("Checks and search", "`weavon lint`, `weavon diff`, and `weavon extract`", "`weavon check --checks injection` finds hidden instructions to AI models in documents, PDF files, and mail. `weavon check --evidence` saves the input and findings in a signed ZIP file. `weavon check` also checks citations, PDF signatures, print profiles (`--pdfx`), and Factur-X invoices. `weavon diff --matrix` puts the clauses of many documents side by side. `weavon preflight` finds page layout problems. `weavon index`, `weavon grep`, and `weavon read` search a folder of documents and read one part in a token limit"),
    ("Document workflows", "Batch build, watch, diff, chunk, MCP, LSP, HTML books", "Persistent `.weavon-cache`, `weavon merge` mail merge, live Word citation fields, CriticMarkup round-trips, Notion, Confluence, and Google Docs HTML import, `x_charts`, expanded Mermaid diagrams, Pikchr diagrams, calendar, contact, subtitle, and OpenDocument spreadsheet and presentation input, `weavon audit` loss reports with one `W_PDF_MATH_FALLBACK` event for each formula that the PDF engine cannot typeset, book `syntax-definitions` and `.columns` CSS, cross-chapter `weavon lint`, grid-table code formatting in `weavon fmt`, bidirectional preview scroll sync, and terminal progress for long conversions, `weavon build`, and `weavon watch`"),
    ("Filters and source spans", "Lua 5.4, JSON 1.23, sandboxed WebAssembly filters", "Bidirectional 1.22 JSON filter support (`--filter-api=1.22`) and exact source spans for lint and LSP"),
    ("CLI, multilingual, and fixes", "Flat help output, baseline script handling", "`--max-memory` for one native conversion, a memory limit for each `weavon server` conversion and `weavon mcp` tool call, `weavon mcp --max-input`, grouped `weavon --help` with typo hints, `weavon build` `dist/` defaults, proxy and `--from DIR` font setup, CJK, RTL, Thai, Devanagari, and emoji ZWJ fixes, `\\tag*` math, 41-language LaTeX `babel`, chained abbreviations, stricter `--sandbox` for Typst and Org includes, LSP, MCP, and RST crash fixes, lossless WebP, PPTX SVG cache, PDF gradient fixes, and a fix for macOS APFS `ENOATTR` errors"),
    (
        "Bindings, releases, and Rust",
        # facts:history-start
        "5 release targets, Rust 1.99, Python ctypes, Node.js WASM",
        # facts:history-end
        f"{RELEASE_TARGETS} release targets with static Linux musl, Rust {MSRV} MSRV, crates.io publishing, `manylinux_2_28` and `sdist` PyPI packages, C ABI cancel and timeouts, WASM `convertWithLog` and Pandoc options, Python and Node.js timeouts, and `weavon/ast`",
    ),
]

V03_HIGHLIGHTS = [
    (
        f"{_CONF_PCT} of stored Pandoc {PANDOC_VERSION} conformance tests pass",
        f"{CONFORMANCE['passing']:,} of {CONFORMANCE['total']:,} test units give the output of Pandoc, and {CONFORMANCE['deliberate']} differ on purpose. Link `pandoc` to Weavon to keep your scripts as they are.",
        "weavon setup pandoc",
    ),
    (
        "Sign and check PDF files",
        "`weavon pdf sign` signs a PDF file with a P-384 or an Ed25519 key. `weavon check --signatures` checks each signature, its certificate, and each change after the signature.",
        "weavon pdf sign contract.pdf --key key.pem --cert cert.pem -o signed.pdf",
    ),
    (
        "Merge Word files in Git",
        "After this command, `git merge` puts the text changes of two branches in one Word file. A conflict keeps the texts of both sides as tracked changes.",
        "weavon setup git",
    ),
    (
        "Compare the clauses of many documents",
        "`weavon diff --matrix` puts the clauses of two or more documents side by side, also when the formats differ.",
        "weavon diff --matrix nda-2025.docx nda-2026.docx",
    ),
    (
        "Check citations and quotes",
        "`weavon check --citations` finds a citation that the bibliography does not have and a cross-reference with no target. With `--source KEY=FILE`, it also compares each quote with its source.",
        "weavon check paper.md --citations",
    ),
    (
        "Read calendars, contacts, subtitles, and OpenDocument files",
        "Native mode reads iCalendar, vCard, WebVTT, and SubRip files, and OpenDocument spreadsheets and presentations.",
        "weavon meeting.ics -o meeting.md",
    ),
    (
        f"Weavon {HEADLINE_BENCH['versions']['weavon']} is {HEADLINE_SUMMARY['speedGeomeanText']} faster than Pandoc {HEADLINE_BENCH['versions']['pandoc']}",
        f"The geometric mean covers {len(WALL_ROWS)} workloads on {WALL_METHOD['where']}. The workloads run {HEADLINE_SUMMARY['speedRangeText']} faster. Choose a workload below to compare the measurements.",
        "weavon --compat=pandoc -f markdown -t html suite-1m.md",
    ),
    (
        f"{HEADLINE_BINARY_BYTES / 1e6:.2f} MB single binary in v{RELEASE_BINARY_VERSION}",
        f"The macOS ARM64 v{RELEASE_BINARY_VERSION} release binary includes all formats, syntax highlighting, and the PDF engine.",
        "wc -c < weavon",
    ),
]

# The PDF engine suite of the headline result file. Tuple: (workload, label, engine,
# version, median_ms, peak_memory_mib, pdf_bytes, pdf_pages).
PDF_ENGINES_ROWS = HEADLINE_BENCH["pdfRows"]
# Engine: (version, binary_bytes, external_engines, shared_libs).
PDF_ENGINES_TOOLS = HEADLINE_BENCH["pdfTools"]

# facts:history-start
# docs/BENCHMARKS.md, "First 0.1.0 measurement", proved by `benchmarks/results/0.1.0-macos-arm64.json`
# and `benchmarks/results/0.1.0-corpus-macos-arm64.json`. CPU time (user plus system time).
RELEASE_METHOD = {
    "date": "2026-11-30",
    "machine": "MacBookPro17,1, Apple M1 (4 performance cores and 4 efficiency cores), 16 GiB memory, mains power",
    "os": "macOS 27.0.1 (arm64)",
    "weavonBuild": "weavon 0.1.0 release candidate, dist profile (fat LTO, codegen-units 1, stripped), before the size work",
    "pandoc": "pandoc 3.13, the official arm64 macOS release binary, GHCRTS not set",
    "load": "Other programs ran during the measurement. The load average was 3.5 to 9.5 on 8 cores.",
    "metric": "CPU time of the child process (user plus system time), not wall time.",
    "raw": ["benchmarks/results/0.1.0-macos-arm64.json", "benchmarks/results/0.1.0-corpus-macos-arm64.json"],
}

RELEASE_SUMMARY = [
    ("Startup, --version, median CPU", "2.73 ms", "18.36 ms", "0.149"),
    ("Startup, empty Markdown to HTML, median CPU", "3.33 ms", "19.19 ms", "0.173"),
    ("Markdown to HTML, 1.29 MB input, median CPU", "556.6 ms", "3,103.1 ms", "0.179"),
    ("JSON to HTML, 8.19 MB input, median CPU", "245.9 ms", "1,686.7 ms", "0.143"),
    ("Corpus, 690 conversions in sequence, CPU", "5.82 s", "73.73 s", "0.079"),
    ("Corpus, median peak memory of one conversion", "7.2 MiB", "109.3 MiB", "0.065"),
]

# name, input bytes, Weavon median CPU ms, Pandoc median CPU ms, ratio text,
# Weavon peak MiB (median / max), Pandoc peak MiB (median / max), equal output.
RELEASE_ROWS = [
    ("startup-version", 0, 2.73, 18.36, "n/a", "2.9 / 2.9", "36.6 / 36.7", False),
    ("startup-empty-html", 0, 3.33, 19.19, "0.173 (0.166 to 0.178)", "4.5 / 4.6", "40.0 / 40.0", True),
    ("md-to-html-startup", 0, 3.36, 19.27, "0.174 (0.171 to 0.176)", "4.5 / 4.6", "40.0 / 40.0", True),
    ("md-to-html-x10", 12681, 9.62, 69.49, "0.138 (0.136 to 0.140)", "10.5 / 10.7", "115.1 / 115.2", True),
    ("md-to-html-x100", 127712, 57.97, 347.64, "0.166 (0.161 to 0.169)", "34.4 / 34.6", "136.2 / 136.2", True),
    ("md-to-html-x1000", 1287823, 556.58, 3103.08, "0.179 (0.174 to 0.180)", "252.0 / 254.3", "320.2 / 320.2", True),
    ("md-to-html-standalone-startup", 0, 7.20, 35.21, "0.203 (0.199 to 0.208)", "6.0 / 6.0", "108.3 / 108.3", True),
    ("md-to-html-standalone-x10", 12681, 13.95, 72.44, "0.190 (0.186 to 0.193)", "11.9 / 12.0", "116.6 / 116.6", True),
    ("md-to-html-standalone-x100", 127712, 66.87, 361.62, "0.184 (0.182 to 0.187)", "40.5 / 40.6", "136.6 / 136.7", True),
    ("md-to-html-standalone-x1000", 1287823, 623.61, 3238.52, "0.192 (0.182 to 0.194)", "305.5 / 306.3", "354.7 / 354.7", True),
    ("md-to-latex-startup", 0, 3.33, 18.84, "0.175 (0.169 to 0.183)", "4.6 / 4.6", "38.9 / 38.9", True),
    ("md-to-latex-x10", 12681, 9.28, 66.20, "0.138 (0.135 to 0.141)", "10.3 / 10.4", "114.8 / 114.8", True),
    ("md-to-latex-x100", 127712, 53.98, 325.03, "0.166 (0.160 to 0.167)", "33.4 / 33.6", "130.8 / 130.8", True),
    ("md-to-latex-x1000", 1287823, 507.06, 2857.84, "0.178 (0.175 to 0.180)", "240.9 / 241.3", "297.8 / 297.9", True),
    ("md-to-docx-startup", 0, 4.74, 32.47, "n/a", "6.9 / 7.0", "64.6 / 64.6", False),
    ("md-to-docx-x10", 12681, 10.48, 85.96, "n/a", "11.1 / 11.2", "119.3 / 119.3", False),
    ("md-to-docx-x100", 127712, 55.45, 383.96, "n/a", "28.6 / 28.7", "143.3 / 143.3", False),
    ("md-to-docx-x1000", 1287823, 521.20, 3345.42, "n/a", "197.0 / 197.1", "453.3 / 453.4", False),
    ("md-to-json-startup", 0, 3.30, 18.76, "0.172 (0.169 to 0.181)", "4.5 / 4.5", "38.5 / 38.5", True),
    ("md-to-json-x10", 12681, 7.41, 50.00, "0.146 (0.143 to 0.150)", "8.3 / 8.5", "109.6 / 109.6", True),
    ("md-to-json-x100", 127712, 39.24, 240.00, "0.163 (0.161 to 0.165)", "24.2 / 24.4", "117.6 / 117.7", True),
    ("md-to-json-x1000", 1287823, 371.83, 1996.43, "0.186 (0.184 to 0.189)", "169.3 / 169.7", "201.6 / 201.7", True),
    ("json-to-html-startup", 55, 3.36, 19.38, "0.174 (0.169 to 0.181)", "4.4 / 4.4", "39.9 / 39.9", True),
    ("json-to-html-x10", 81722, 6.46, 55.01, "0.115 (0.111 to 0.119)", "8.8 / 8.9", "115.0 / 115.0", True),
    ("json-to-html-x100", 817714, 26.95, 202.35, "0.133 (0.121 to 0.135)", "27.0 / 27.8", "137.0 / 137.0", True),
    ("json-to-html-x1000", 8188326, 245.93, 1686.74, "0.143 (0.137 to 0.146)", "227.7 / 227.8", "328.0 / 328.0", True),
    ("md-to-html-lua-identity-startup", 0, 5.51, 21.49, "0.252 (0.245 to 0.259)", "7.2 / 7.3", "44.0 / 44.0", True),
    ("md-to-html-lua-identity-x10", 12681, 13.86, 88.23, "0.156 (0.152 to 0.159)", "13.6 / 13.8", "116.2 / 116.3", True),
    ("md-to-html-lua-identity-x100", 127712, 80.68, 511.40, "0.158 (0.152 to 0.159)", "40.8 / 44.7", "138.4 / 138.4", True),
    ("md-to-html-lua-identity-x1000", 1287823, 782.34, 4887.11, "0.159 (0.155 to 0.163)", "295.7 / 333.6", "331.0 / 331.0", True),
    ("md-to-html-highlight-startup", 0, 3.37, 19.39, "0.174 (0.164 to 0.177)", "4.5 / 4.6", "40.2 / 40.2", True),
    ("md-to-html-highlight-x10", 11150, 13.06, 57.06, "0.227 (0.222 to 0.230)", "7.9 / 7.9", "68.7 / 68.7", True),
    ("md-to-html-highlight-x100", 111500, 94.94, 382.88, "0.248 (0.236 to 0.251)", "17.2 / 17.3", "173.0 / 173.0", True),
]

RELEASE_NOTES = [
    "startup-version prints the name and the licence of Weavon. This difference is deliberate.",
    "md-to-docx compares `word/document.xml`. The two files are equal after the removal of the whitespace between tags. The other DOCX parts come from the reference document of Weavon, which does not copy the GPL reference document of Pandoc.",
]

# mode, jobs, program, CPU s, elapsed wall s, documents per s, max peak MiB, equal outputs
CORPUS_ROWS = [
    ("sequential", 1, "Weavon", 5.82, 6.93, 31.00, 123.1, "645 / 690"),
    ("sequential", 1, "Pandoc", 73.73, 83.32, 2.58, 283.4, "645 / 690"),
    ("parallel", 4, "Weavon", 5.65, 1.64, 131.31, 123.2, "645 / 690"),
    ("parallel", 4, "Pandoc", 109.75, 34.00, 6.32, 283.3, "645 / 690"),
]

CORPUS_NOTE = (
    "Both programs stop with the same parse error (exit code 64) on 15 LaTeX documents in each of the 3 formats. "
    "These 45 conversions do not count as equal outputs in this table. All 645 other conversions give the same bytes. "
    "The corpus suite counts the 45 equal errors as passes and gives 690 of 690."
)
# facts:history-end


# CLI subcommands (checked against `weavon --help`).
COMMANDS = [
    ("weavon init --template", "Scaffold a paper, resume, book, slides, invoice, or report project.", "./better-pandoc.html#workflows"),
    ("weavon build", "Build folders or multi-target books (`pdf`, `epub`, `docx`, `html` plus `search.json`).", "./better-pandoc.html#workflows"),
    ("weavon watch", "Rebuild automatically when an input or `x_include` file changes.", "./better-pandoc.html#workflows"),
    ("weavon preview", "Start a local hot-reload browser preview for HTML, slides, or PDF.", "./weavon-lsp.html"),
    ("weavon extract", "Extract documents, web URLs, or OCR-backed PDFs to Markdown, JSON, or chunks.", "./pdf-to-markdown-rust.html"),
    ("weavon chunk", "Split documents into token-estimated JSON Lines chunks with heading paths.", "./llm-rag-pipeline.html"),
    ("weavon diff", "Compare versions semantically into Word tracked changes, PDF redlines, or HTML.", "./docx-diff-tracked-changes.html"),
    ("weavon redact", "Scrub PII, secrets, and EXIF, PNG, or GIF metadata deterministically.", "./markitdown-alternative.html"),
    ("weavon lint", "Check accessibility and DocOps rules with text, JSON, or SARIF 2.1.0 output.", "./better-pandoc.html#quality"),
    ("weavon fmt", "Format Markdown and refuse output that alters the parsed AST.", "./better-pandoc.html#quality"),
    ("weavon mcp", "Run the Model Context Protocol server over stdio or Streamable HTTP.", "./weavon-mcp.html"),
    ("weavon lsp", "Run the Language Server Protocol server with diagnostics, outline, and preview.", "./weavon-lsp.html"),
    ("weavon server", "Drop in for `pandoc-server` with sandboxed Lua and raw-byte `/v1/convert` routes.", "./pandoc-server-rust.html"),
    ("weavon git-setup", "Configure Git textconv diffs for Office and PDF files in one command.", "./docx-to-markdown.html"),
    ("weavon setup", "Link Weavon as `pandoc` (`weavon setup pandoc`) or download SHA-256 verified font packs.", "./install.html"),
    ("weavon doctor", "Inspect the local environment, PDF engines, and installed font packs.", "./install.html"),
]
