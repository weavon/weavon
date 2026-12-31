#!/usr/bin/env python3
"""Reproducible PDF engine benchmark: Weavon embedded PDF vs Typst and Tectonic.

Measures realistic cold-start, short-note, and multi-page technical report
workloads across locally installed engines:

- `weavon --pdf-engine=embedded` (Markdown -> PDF in one binary)
- `typst compile` (native Typst -> PDF, when `typst` is installed)
- `tectonic` (native LaTeX -> PDF, when `tectonic` is installed)
- `pandoc --pdf-engine=typst` (Markdown -> PDF, when `pandoc` and `typst` exist)
- `pandoc --pdf-engine=tectonic` (Markdown -> PDF, when `pandoc` and `tectonic` exist)

Uninstalled engines are skipped and reported transparently; no numbers are ever
estimated or fabricated. Uses Python 3 standard library only.

Usage:
    python3 tools/bench/pdf_engines.py
    python3 tools/bench/pdf_engines.py --runs 11 --warmup 2 --json out.json
"""

from __future__ import annotations

import argparse
import json
import math
import os
import platform
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
import zlib
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


# ---------------------------------------------------------------------------
# Realistic benchmark fixtures (equivalent Markdown, LaTeX, and Typst)


def short_note_markdown() -> str:
    return """---
title: Release Readiness Note
author: Platform Engineering
date: 2026-12-05
---

# Summary

The quarterly document pipeline migrated from external TeX workers to a single
static binary. Median conversion time fell below 65 ms on 1 MB inputs while
peak memory stayed under 36 MiB.

Inline energy equivalence $E = mc^2$ and throughput ratio $r = T_0 / T_1$
confirm that per-document startup dominates short jobs.

## Checklist

- Verify SHA-256 checksums for all five release targets.
- Run offline PDF generation with an empty `PATH` under `--sandbox`.
- Archive reproducible artifacts with `SOURCE_DATE_EPOCH` pinned.

| Target | Binary (MB) | Archive (MB) | Status |
| --- | ---: | ---: | --- |
| macOS ARM64 | 9.32 | 5.96 | Verified |
| Linux x86_64 | 13.70 | 6.92 | Verified |
| Windows x86_64 | 12.07 | 6.50 | Verified |

```rust
pub fn throughput(docs: usize, seconds: f64) -> f64 {
    docs as f64 / seconds.max(1e-9)
}
```
"""


def short_note_latex() -> str:
    return r"""\documentclass[11pt]{article}
\usepackage[margin=1in]{geometry}
\usepackage{amsmath}
\usepackage{booktabs}
\title{Release Readiness Note}
\author{Platform Engineering}
\date{2026-12-05}
\begin{document}
\maketitle

\section{Summary}

The quarterly document pipeline migrated from external TeX workers to a single
static binary. Median conversion time fell below 65 ms on 1 MB inputs while
peak memory stayed under 36 MiB.

Inline energy equivalence $E = mc^2$ and throughput ratio $r = T_0 / T_1$
confirm that per-document startup dominates short jobs.

\section{Checklist}

\begin{itemize}
\item Verify SHA-256 checksums for all five release targets.
\item Run offline PDF generation with an empty \texttt{PATH} under \texttt{--sandbox}.
\item Archive reproducible artifacts with \texttt{SOURCE\_DATE\_EPOCH} pinned.
\end{itemize}

\begin{tabular}{lrrl}
\toprule
Target & Binary (MB) & Archive (MB) & Status \\
\midrule
macOS ARM64 & 9.32 & 5.96 & Verified \\
Linux x86\_64 & 13.70 & 6.92 & Verified \\
Windows x86\_64 & 12.07 & 6.50 & Verified \\
\bottomrule
\end{tabular}

\begin{verbatim}
pub fn throughput(docs: usize, seconds: f64) -> f64 {
    docs as f64 / seconds.max(1e-9)
}
\end{verbatim}

\end{document}
"""


def short_note_typst() -> str:
    return """#set page(margin: 1in)
#set text(size: 11pt)

= Release Readiness Note

Platform Engineering, 2026-12-05

== Summary

The quarterly document pipeline migrated from external TeX workers to a single
static binary. Median conversion time fell below 65 ms on 1 MB inputs while
peak memory stayed under 36 MiB.

Inline energy equivalence $E = m c^2$ and throughput ratio $r = T_0 / T_1$
confirm that per-document startup dominates short jobs.

== Checklist

- Verify SHA-256 checksums for all five release targets.
- Run offline PDF generation with an empty `PATH` under `--sandbox`.
- Archive reproducible artifacts with `SOURCE_DATE_EPOCH` pinned.

#table(
  columns: 4,
  [*Target*], [*Binary (MB)*], [*Archive (MB)*], [*Status*],
  [macOS ARM64], [9.32], [5.96], [Verified],
  [Linux x86_64], [13.70], [6.92], [Verified],
  [Windows x86_64], [12.07], [6.50], [Verified],
)

```rust
pub fn throughput(docs: usize, seconds: f64) -> f64 {
    docs as f64 / seconds.max(1e-9)
}
```
"""


def tech_report_markdown(sections: int = 8) -> str:
    parts = [
        """---
title: Distributed Document Pipeline Technical Report
author: Systems Performance Group
date: 2026-12-05
---

# Executive Overview

This technical report evaluates single-binary document rendering under
continuous integration constraints. Each section exercises paragraphs, multi-column
metric tables, fenced source listings, itemized findings, footnotes, and
mathematical formulas so that layout, line breaking, font subsetting, and PDF
stream compression all contribute measurably to runtime.
"""
    ]
    for idx in range(1, sections + 1):
        base_ms = 12.4 + idx * 3.1
        rss_mib = 18.2 + idx * 1.4
        parts.append(
            f"""
# Section {idx}: Subsystem Evaluation {idx}

## Architecture and Throughput

Batch worker pool {idx} processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.[^note{idx}]

The amortized processing cost across $N = {idx * 100}$ documents follows the
weighted latency model

$$L_{{{idx}}}(N) = \\frac{{1}}{{N}} \\sum_{{k=1}}^{{N}} \\left(t_{{\\text{{parse}},k}} + t_{{\\text{{layout}},k}} + \\frac{{b_k}}{{{idx + 2}}}\\right)$$

where $t_{{\\text{{parse}},k}}$ is parser wall time, $t_{{\\text{{layout}},k}}$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

## Measured Telemetry

| Stage | Median (ms) | p95 (ms) | Peak RSS (MiB) | Output (KB) |
| --- | ---: | ---: | ---: | ---: |
| Parse AST | {base_ms * 0.25:.2f} | {base_ms * 0.31:.2f} | {rss_mib * 0.65:.1f} | {14 + idx * 3} |
| Layout blocks | {base_ms * 0.45:.2f} | {base_ms * 0.54:.2f} | {rss_mib * 0.88:.1f} | {28 + idx * 5} |
| Subset fonts | {base_ms * 0.18:.2f} | {base_ms * 0.24:.2f} | {rss_mib * 0.94:.1f} | {42 + idx * 4} |
| Emit PDF streams | {base_ms * 0.12:.2f} | {base_ms * 0.17:.2f} | {rss_mib:.1f} | {56 + idx * 6} |

## Key Findings

- Worker {idx} kept peak resident memory at {rss_mib:.1f} MiB without spawning child processes.
- Compressed object streams reduced output size by {22 + idx}% compared with uncompressed content streams.
- Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.

## Implementation Excerpt

```rust
pub struct StageBudget{idx} {{
    pub max_bytes: usize,
    pub max_depth: usize,
}}

impl StageBudget{idx} {{
    pub fn check(&self, bytes: usize, depth: usize) -> bool {{
        bytes <= self.max_bytes && depth <= self.max_depth
    }}
}}
```

[^note{idx}]: Measured on local NVMe storage with warm filesystem cache for stage {idx}.
"""
        )
    return "\n".join(parts)


def tech_report_latex(sections: int = 8) -> str:
    parts = [
        r"""\documentclass[11pt]{article}
\usepackage[margin=1in]{geometry}
\usepackage{amsmath}
\usepackage{booktabs}
\title{Distributed Document Pipeline Technical Report}
\author{Systems Performance Group}
\date{2026-12-05}
\begin{document}
\maketitle

\section{Executive Overview}

This technical report evaluates single-binary document rendering under
continuous integration constraints. Each section exercises paragraphs, multi-column
metric tables, fenced source listings, itemized findings, footnotes, and
mathematical formulas so that layout, line breaking, font subsetting, and PDF
stream compression all contribute measurably to runtime.
"""
    ]
    for idx in range(1, sections + 1):
        base_ms = 12.4 + idx * 3.1
        rss_mib = 18.2 + idx * 1.4
        parts.append(
            f"""
\\section{{Section {idx}: Subsystem Evaluation {idx}}}

\\subsection{{Architecture and Throughput}}

Batch worker pool {idx} processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.\\footnote{{Measured on local NVMe storage with warm filesystem cache for stage {idx}.}}

The amortized processing cost across $N = {idx * 100}$ documents follows the
weighted latency model

$$L_{{{idx}}}(N) = \\frac{{1}}{{N}} \\sum_{{k=1}}^{{N}} \\left(t_{{\\text{{parse}},k}} + t_{{\\text{{layout}},k}} + \\frac{{b_k}}{{{idx + 2}}}\\right)$$

where $t_{{\\text{{parse}},k}}$ is parser wall time, $t_{{\\text{{layout}},k}}$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

\\subsection{{Measured Telemetry}}

\\begin{{tabular}}{{lrrrr}}
\\toprule
Stage & Median (ms) & p95 (ms) & Peak RSS (MiB) & Output (KB) \\\\
\\midrule
Parse AST & {base_ms * 0.25:.2f} & {base_ms * 0.31:.2f} & {rss_mib * 0.65:.1f} & {14 + idx * 3} \\\\
Layout blocks & {base_ms * 0.45:.2f} & {base_ms * 0.54:.2f} & {rss_mib * 0.88:.1f} & {28 + idx * 5} \\\\
Subset fonts & {base_ms * 0.18:.2f} & {base_ms * 0.24:.2f} & {rss_mib * 0.94:.1f} & {42 + idx * 4} \\\\
Emit PDF streams & {base_ms * 0.12:.2f} & {base_ms * 0.17:.2f} & {rss_mib:.1f} & {56 + idx * 6} \\\\
\\bottomrule
\\end{{tabular}}

\\subsection{{Key Findings}}

\\begin{{itemize}}
\\item Worker {idx} kept peak resident memory at {rss_mib:.1f} MiB without spawning child processes.
\\item Compressed object streams reduced output size by {22 + idx}\\% compared with uncompressed content streams.
\\item Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.
\\end{{itemize}}

\\subsection{{Implementation Excerpt}}

\\begin{{verbatim}}
pub struct StageBudget{idx} {{
    pub max_bytes: usize,
    pub max_depth: usize,
}}

impl StageBudget{idx} {{
    pub fn check(&self, bytes: usize, depth: usize) -> bool {{
        bytes <= self.max_bytes && depth <= self.max_depth
    }}
}}
\\end{{verbatim}}
"""
        )
    parts.append(r"\end{document}" + "\n")
    return "\n".join(parts)


def tech_report_typst(sections: int = 8) -> str:
    parts = [
        """#set page(margin: 1in)
#set text(size: 11pt)

= Distributed Document Pipeline Technical Report

Systems Performance Group, 2026-12-05

== Executive Overview

This technical report evaluates single-binary document rendering under
continuous integration constraints. Each section exercises paragraphs, multi-column
metric tables, fenced source listings, itemized findings, footnotes, and
mathematical formulas so that layout, line breaking, font subsetting, and PDF
stream compression all contribute measurably to runtime.
"""
    ]
    for idx in range(1, sections + 1):
        base_ms = 12.4 + idx * 3.1
        rss_mib = 18.2 + idx * 1.4
        parts.append(
            f"""
= Section {idx}: Subsystem Evaluation {idx}

== Architecture and Throughput

Batch worker pool {idx} processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.#footnote[Measured on local NVMe storage with warm filesystem cache for stage {idx}.]

The amortized processing cost across $N = {idx * 100}$ documents follows the
weighted latency model

$ L_{idx}(N) = 1 / N sum_(k=1)^N (t_("parse", k) + t_("layout", k) + b_k / {idx + 2}) $

where $t_("parse", k)$ is parser wall time, $t_("layout", k)$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

== Measured Telemetry

#table(
  columns: 5,
  [*Stage*], [*Median (ms)*], [*p95 (ms)*], [*Peak RSS (MiB)*], [*Output (KB)*],
  [Parse AST], [{base_ms * 0.25:.2f}], [{base_ms * 0.31:.2f}], [{rss_mib * 0.65:.1f}], [{14 + idx * 3}],
  [Layout blocks], [{base_ms * 0.45:.2f}], [{base_ms * 0.54:.2f}], [{rss_mib * 0.88:.1f}], [{28 + idx * 5}],
  [Subset fonts], [{base_ms * 0.18:.2f}], [{base_ms * 0.24:.2f}], [{rss_mib * 0.94:.1f}], [{42 + idx * 4}],
  [Emit PDF streams], [{base_ms * 0.12:.2f}], [{base_ms * 0.17:.2f}], [{rss_mib:.1f}], [{56 + idx * 6}],
)

== Key Findings

- Worker {idx} kept peak resident memory at {rss_mib:.1f} MiB without spawning child processes.
- Compressed object streams reduced output size by {22 + idx}% compared with uncompressed content streams.
- Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.

== Implementation Excerpt

```rust
pub struct StageBudget{idx} {{
    pub max_bytes: usize,
    pub max_depth: usize,
}}

impl StageBudget{idx} {{
    pub fn check(&self, bytes: usize, depth: usize) -> bool {{
        bytes <= self.max_bytes && depth <= self.max_depth
    }}
}}
```
"""
        )
    return "\n".join(parts)


# ---------------------------------------------------------------------------
# Binary discovery and inspection


def find_executable(explicit: str | None, candidates: list[Path | str], label: str) -> Path | None:
    if explicit:
        path = Path(explicit).expanduser()
        if not path.is_file() or not os.access(path, os.X_OK):
            raise SystemExit(f"Invalid --{label} path (not an executable file): {explicit}")
        return path.resolve()
    for candidate in candidates:
        if isinstance(candidate, Path):
            if candidate.is_file() and os.access(candidate, os.X_OK):
                return candidate.resolve()
        else:
            found = shutil.which(candidate)
            if found:
                return Path(found).resolve()
    return None


def clean_env(extra_dirs: list[Path] | None = None) -> dict[str, str]:
    env = {
        k: v
        for k, v in os.environ.items()
        if k.upper() not in {"GHCRTS", "WEAVON_COMPAT"}
    }
    if extra_dirs:
        dirs = [str(d) for d in dict.fromkeys(extra_dirs)]
        env["PATH"] = os.pathsep.join([*dirs, env.get("PATH", "")])
    return env


def version_text(binary: Path) -> str:
    proc = subprocess.run(
        [str(binary), "--version"],
        capture_output=True,
        text=True,
        env=clean_env(),
        check=False,
        timeout=15,
    )
    return (proc.stdout or proc.stderr or "").strip()


def version_line(binary: Path) -> str:
    text = version_text(binary)
    return text.splitlines()[0] if text else "unknown"


def is_weavon_binary(binary: Path) -> bool:
    lines = [line.strip() for line in version_text(binary).splitlines()[:2]]
    return any(re.match(r"^(?:weavon|Weavon)\s+\d+\.\d+", line) for line in lines)


def _iter_path_executables(name: str) -> list[Path]:
    seen: set[Path] = set()
    found: list[Path] = []
    exts = [""]
    if os.name == "nt":
        pathext = os.environ.get("PATHEXT", ".COM;.EXE;.BAT;.CMD")
        exts = [ext for ext in pathext.split(os.pathsep) if ext]
    for entry in os.environ.get("PATH", "").split(os.pathsep):
        if not entry:
            continue
        base = Path(entry)
        for ext in exts:
            candidate = base / f"{name}{ext}"
            if candidate.is_file() and os.access(candidate, os.X_OK):
                resolved = candidate.resolve()
                if resolved not in seen:
                    seen.add(resolved)
                    found.append(resolved)
    return found


def find_upstream_pandoc(explicit: str | None) -> tuple[Path | None, str | None]:
    if explicit:
        path = find_executable(explicit, [], "pandoc")
        assert path is not None
        if is_weavon_binary(path):
            raise SystemExit(
                f"Invalid --pandoc path ({explicit}): executable reports Weavon in --version. "
                "Pass an upstream Pandoc binary with --pandoc PATH or set WEAVON_ORACLE_PANDOC."
            )
        return path, None

    candidates: list[Path] = []
    oracle_pandoc = os.environ.get("WEAVON_ORACLE_PANDOC")
    if oracle_pandoc:
        oracle_path = Path(oracle_pandoc).expanduser()
        if oracle_path.is_file() and os.access(oracle_path, os.X_OK):
            candidates.append(oracle_path.resolve())
    candidates.extend(_iter_path_executables("pandoc"))

    seen: set[Path] = set()
    saw_weavon_alias = False
    for resolved in candidates:
        if resolved in seen:
            continue
        seen.add(resolved)
        if is_weavon_binary(resolved):
            saw_weavon_alias = True
            continue
        return resolved, None

    if saw_weavon_alias:
        return (
            None,
            "pandoc on PATH/WEAVON_ORACLE_PANDOC is a Weavon alias; pass upstream Pandoc via --pandoc PATH",
        )
    return None, "pandoc not installed"


def dynamic_libs(binary: Path) -> list[str]:
    """List dynamically linked shared libraries on macOS (`otool -L`) or Linux (`ldd`)."""
    system = platform.system()
    if system == "Darwin" and shutil.which("otool"):
        proc = subprocess.run(
            ["otool", "-L", str(binary)],
            capture_output=True,
            text=True,
            check=False,
            timeout=15,
        )
        libs: list[str] = []
        for line in proc.stdout.splitlines()[1:]:
            stripped = line.strip()
            if not stripped:
                continue
            lib = stripped.split(" (", 1)[0].strip()
            if lib and lib != str(binary):
                libs.append(lib)
        return sorted(set(libs))
    if system == "Linux" and shutil.which("ldd"):
        proc = subprocess.run(
            ["ldd", str(binary)],
            capture_output=True,
            text=True,
            check=False,
            timeout=15,
        )
        libs = []
        for line in proc.stdout.splitlines():
            stripped = line.strip()
            if not stripped or "linux-vdso" in stripped or "statically linked" in stripped:
                continue
            if "=>" in stripped:
                rhs = stripped.split("=>", 1)[1].strip().split()[0]
                if rhs.startswith("/"):
                    libs.append(rhs)
            elif stripped.startswith("/"):
                libs.append(stripped.split()[0])
        return sorted(set(libs))
    return []


def count_pdf_pages(pdf_bytes: bytes) -> int | None:
    """Count PDF pages from raw bytes and compressed object streams."""
    page_re = re.compile(rb"/Type\s*/Page(?![A-Za-z])")
    total = len(page_re.findall(pdf_bytes))
    if total:
        return total
    # PDF 1.5+ object streams (/ObjStm) compress /Type /Page dictionaries with FlateDecode.
    for match in re.finditer(rb"stream\r?\n(.*?)\r?\nendstream", pdf_bytes, re.DOTALL):
        try:
            decoded = zlib.decompress(match.group(1))
        except zlib.error:
            continue
        total += len(page_re.findall(decoded))
    return total if total else None


def fmt_libs(count: int) -> str:
    return f"{count} shared lib" if count == 1 else f"{count} shared libs"


# ---------------------------------------------------------------------------
# Timing and RSS measurement


def percentile(values: list[float], pct: float) -> float:
    if not values:
        raise ValueError("percentile requires at least one value")
    ordered = sorted(values)
    if len(ordered) == 1:
        return ordered[0]
    rank = (pct / 100.0) * (len(ordered) - 1)
    low = math.floor(rank)
    high = math.ceil(rank)
    if low == high:
        return ordered[low]
    weight = rank - low
    return ordered[low] * (1.0 - weight) + ordered[high] * weight


def parse_rss_mib(stderr_text: str, system: str | None = None) -> float | None:
    marker = re.search(r"WEAVON_MAXRSS_KB=(\d+)", stderr_text)
    if marker:
        return int(marker.group(1)) / 1024.0
    os_name = system or platform.system()
    if os_name == "Darwin":
        match = re.search(r"^\s*(\d+)\s+maximum resident set size\b", stderr_text, re.MULTILINE)
        if match:
            return int(match.group(1)) / (1024.0 * 1024.0)
    else:
        match = re.search(r"Maximum resident set size \(kbytes\):\s*(\d+)", stderr_text)
        if match:
            return int(match.group(1)) / 1024.0
    return None


def _run_in_process_group(cmd: list[str], env: dict[str, str], timeout: int) -> tuple[int, bytes]:
    kwargs: dict = {
        "stdout": subprocess.DEVNULL,
        "stderr": subprocess.PIPE,
        "env": env,
    }
    if os.name == "posix":
        kwargs["start_new_session"] = True
    proc = subprocess.Popen(cmd, **kwargs)
    try:
        _, stderr = proc.communicate(timeout=timeout)
        return proc.returncode, stderr or b""
    except subprocess.TimeoutExpired:
        if os.name == "posix":
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        elif os.name == "nt":
            subprocess.run(
                ["taskkill", "/F", "/T", "/PID", str(proc.pid)],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=False,
            )
            proc.kill()
        else:
            proc.kill()
        try:
            proc.communicate(timeout=5)
        except Exception:
            proc.kill()
            proc.wait()
        raise


def measure_wall_ms(cmd: list[str], env: dict[str, str], timeout: int) -> float:
    start = time.perf_counter()
    returncode, stderr = _run_in_process_group(cmd, env, timeout)
    elapsed_ms = (time.perf_counter() - start) * 1000.0
    if returncode != 0:
        err = stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"command failed (exit {returncode}): {' '.join(cmd)}\n{err}")
    return elapsed_ms


def measure_rss_mib(cmd: list[str], env: dict[str, str], timeout: int) -> float | None:
    time_bin = Path("/usr/bin/time")
    if not time_bin.is_file():
        return None
    time_env = dict(env)
    time_env["LC_ALL"] = "C"
    if platform.system() == "Darwin":
        time_cmd = [str(time_bin), "-l", *cmd]
    else:
        time_cmd = [str(time_bin), "-f", "WEAVON_MAXRSS_KB=%M", *cmd]
    returncode, stderr = _run_in_process_group(time_cmd, time_env, timeout)
    stderr_text = stderr.decode("utf-8", errors="replace")
    if returncode != 0:
        raise RuntimeError(f"/usr/bin/time failed (exit {returncode}): {' '.join(cmd)}\n{stderr_text}")
    return parse_rss_mib(stderr_text)


# ---------------------------------------------------------------------------
# Engine matrix


def build_engines(args: argparse.Namespace) -> tuple[list[dict], list[dict]]:
    tools_dir = str(ROOT / "tools")
    if tools_dir not in sys.path:
        sys.path.insert(0, tools_dir)
    import paths as repo_paths
    weavon_path = find_executable(
        args.weavon,
        [
            repo_paths.cargo_binary("weavon", "dist", root=ROOT),
            repo_paths.cargo_binary("weavon", "release", root=ROOT),
            Path.home() / ".local" / "bin" / f"weavon{repo_paths.exe_suffix()}",
            "weavon",
        ],
        "weavon",
    )
    pandoc_path, pandoc_skip_reason = find_upstream_pandoc(args.pandoc)
    typst_path = find_executable(args.typst, ["typst"], "typst")
    tectonic_path = find_executable(args.tectonic, ["tectonic"], "tectonic")

    active: list[dict] = []
    skipped: list[dict] = []

    if weavon_path:
        libs = dynamic_libs(weavon_path)
        active.append(
            {
                "key": "weavon-embedded",
                "label": "Weavon (`--pdf-engine=embedded`)",
                "input_kind": "markdown",
                "binaries": [weavon_path],
                "version": version_line(weavon_path),
                "binary_bytes": weavon_path.stat().st_size,
                "shared_libs": libs,
                "external_engines": 0,
                "external_note": f"0 external engines, {fmt_libs(len(libs))}",
                "cmd_fn": lambda src, out, outdir, b=weavon_path: [
                    str(b),
                    str(src),
                    "--pdf-engine=embedded",
                    "-o",
                    str(out),
                ],
                "cold_cmd": [str(weavon_path), "--version"],
                "cold_note": "weavon --version",
            }
        )
    else:
        skipped.append({"key": "weavon-embedded", "label": "Weavon (`--pdf-engine=embedded`)", "reason": "weavon binary not found"})

    if typst_path:
        libs = dynamic_libs(typst_path)
        active.append(
            {
                "key": "typst",
                "label": "Typst (native `.typ`)",
                "input_kind": "typst",
                "binaries": [typst_path],
                "version": version_line(typst_path),
                "binary_bytes": typst_path.stat().st_size,
                "shared_libs": libs,
                "external_engines": 0,
                "external_note": f"0 external engines, {fmt_libs(len(libs))}",
                "cmd_fn": lambda src, out, outdir, b=typst_path: [str(b), "compile", str(src), str(out)],
                "cold_cmd": [str(typst_path), "--version"],
                "cold_note": "typst --version",
            }
        )
    else:
        skipped.append({"key": "typst", "label": "Typst (native `.typ`)", "reason": "typst not installed"})

    if tectonic_path:
        libs = dynamic_libs(tectonic_path)
        active.append(
            {
                "key": "tectonic",
                "label": "Tectonic (native `.tex`)",
                "input_kind": "latex",
                "binaries": [tectonic_path],
                "version": version_line(tectonic_path),
                "binary_bytes": tectonic_path.stat().st_size,
                "shared_libs": libs,
                "external_engines": 1,
                "external_note": f"TeX bundle cache, {fmt_libs(len(libs))}",
                "cmd_fn": lambda src, out, outdir, b=tectonic_path: [str(b), "-o", str(outdir), str(src)],
                "out_name_fn": lambda src: src.with_suffix(".pdf").name,
                "cold_cmd": [str(tectonic_path), "--version"],
                "cold_note": "tectonic --version",
            }
        )
    else:
        skipped.append({"key": "tectonic", "label": "Tectonic (native `.tex`)", "reason": "tectonic not installed"})

    if pandoc_path and typst_path:
        libs = sorted(set(dynamic_libs(pandoc_path) + dynamic_libs(typst_path)))
        active.append(
            {
                "key": "pandoc-typst",
                "label": "Pandoc (`--pdf-engine=typst`)",
                "input_kind": "markdown",
                "binaries": [pandoc_path, typst_path],
                "version": f"{version_line(pandoc_path)} + {version_line(typst_path)}",
                "binary_bytes": pandoc_path.stat().st_size + typst_path.stat().st_size,
                "shared_libs": libs,
                "external_engines": 1,
                "external_note": f"1 external engine (`typst`), {fmt_libs(len(libs))}",
                "cmd_fn": lambda src, out, outdir, p=pandoc_path, t=typst_path: [
                    str(p),
                    str(src),
                    f"--pdf-engine={t}",
                    "-o",
                    str(out),
                ],
                "cold_cmd": [str(pandoc_path), "--version"],
                "cold_note": "pandoc --version",
            }
        )
    else:
        reasons = []
        if not pandoc_path:
            reasons.append(pandoc_skip_reason or "pandoc not installed")
        if not typst_path:
            reasons.append("typst not installed")
        skipped.append(
            {
                "key": "pandoc-typst",
                "label": "Pandoc (`--pdf-engine=typst`)",
                "reason": "; ".join(reasons),
            }
        )

    if pandoc_path and tectonic_path:
        libs = sorted(set(dynamic_libs(pandoc_path) + dynamic_libs(tectonic_path)))
        active.append(
            {
                "key": "pandoc-tectonic",
                "label": "Pandoc (`--pdf-engine=tectonic`)",
                "input_kind": "markdown",
                "binaries": [pandoc_path, tectonic_path],
                "version": f"{version_line(pandoc_path)} + {version_line(tectonic_path)}",
                "binary_bytes": pandoc_path.stat().st_size + tectonic_path.stat().st_size,
                "shared_libs": libs,
                "external_engines": 2,
                "external_note": f"1 external engine (`tectonic`) + TeX bundle, {fmt_libs(len(libs))}",
                "cmd_fn": lambda src, out, outdir, p=pandoc_path, t=tectonic_path: [
                    str(p),
                    str(src),
                    f"--pdf-engine={t}",
                    "-o",
                    str(out),
                ],
                "cold_cmd": [str(pandoc_path), "--version"],
                "cold_note": "pandoc --version",
            }
        )
    else:
        reasons = []
        if not pandoc_path:
            reasons.append(pandoc_skip_reason or "pandoc not installed")
        if not tectonic_path:
            reasons.append("tectonic not installed")
        skipped.append(
            {
                "key": "pandoc-tectonic",
                "label": "Pandoc (`--pdf-engine=tectonic`)",
                "reason": "; ".join(reasons),
            }
        )

    return active, skipped


def run_benchmark(args: argparse.Namespace) -> dict:
    active, skipped = build_engines(args)
    if not active:
        raise SystemExit("No PDF engines found. Install weavon, typst, or tectonic, or pass --weavon PATH.")

    load_start = round(os.getloadavg()[0], 2) if hasattr(os, "getloadavg") else None

    extra_dirs = [bin_path.parent for eng in active for bin_path in eng["binaries"]]
    env = clean_env(extra_dirs)

    workloads = [
        {"key": "cold-start", "label": "Cold start (`--version`)", "kind": "cold"},
        {"key": "short-note", "label": "Short note (1 page)", "kind": "doc"},
        {"key": "tech-report", "label": "Technical report (8 sections, tables, code, math)", "kind": "doc"},
    ]

    with tempfile.TemporaryDirectory(prefix="weavon-pdf-bench-") as tmp_str:
        tmp = Path(tmp_str)
        inputs = {
            "short-note": {
                "markdown": tmp / "short-note.md",
                "latex": tmp / "short-note.tex",
                "typst": tmp / "short-note.typ",
            },
            "tech-report": {
                "markdown": tmp / "tech-report.md",
                "latex": tmp / "tech-report.tex",
                "typst": tmp / "tech-report.typ",
            },
        }
        inputs["short-note"]["markdown"].write_text(short_note_markdown(), encoding="utf-8")
        inputs["short-note"]["latex"].write_text(short_note_latex(), encoding="utf-8")
        inputs["short-note"]["typst"].write_text(short_note_typst(), encoding="utf-8")
        inputs["tech-report"]["markdown"].write_text(tech_report_markdown(), encoding="utf-8")
        inputs["tech-report"]["latex"].write_text(tech_report_latex(), encoding="utf-8")
        inputs["tech-report"]["typst"].write_text(tech_report_typst(), encoding="utf-8")

        input_sizes = {
            wl: {fmt: path.stat().st_size for fmt, path in fmt_map.items()}
            for wl, fmt_map in inputs.items()
        }

        results: dict[str, dict[str, dict]] = {wl["key"]: {} for wl in workloads}
        rss_runs = max(1, min(args.rss_runs, args.runs))

        for wl in workloads:
            wl_key = wl["key"]
            wall_samples: dict[str, list[float]] = {eng["key"]: [] for eng in active}
            rss_samples: dict[str, list[float]] = {eng["key"]: [] for eng in active}
            pdf_meta: dict[str, dict] = {}

            def invoke_info(eng: dict) -> tuple[list[str], Path | None]:
                if wl["kind"] == "cold":
                    return eng["cold_cmd"], None
                src = inputs[wl_key][eng["input_kind"]]
                outdir = tmp / "out" / wl_key / eng["key"]
                outdir.mkdir(parents=True, exist_ok=True)
                out_name = eng["out_name_fn"](src) if "out_name_fn" in eng else f"{wl_key}.pdf"
                out_path = outdir / out_name
                return eng["cmd_fn"](src, out_path, outdir), out_path

            def verify_pdf_output(eng_key: str, out_path: Path | None) -> None:
                if out_path is None:
                    return
                if not out_path.is_file():
                    raise RuntimeError(f"{eng_key} did not produce {out_path}")
                pdf_bytes = out_path.read_bytes()
                if not pdf_bytes.startswith(b"%PDF-"):
                    raise RuntimeError(f"{eng_key} output is not a PDF: {out_path}")
                if eng_key not in pdf_meta:
                    pdf_meta[eng_key] = {
                        "pdf_bytes": len(pdf_bytes),
                        "pdf_pages": count_pdf_pages(pdf_bytes),
                    }

            # Warm-up and output verification
            for eng in active:
                cmd, out_path = invoke_info(eng)
                for _ in range(args.warmup):
                    if out_path and out_path.exists():
                        out_path.unlink()
                    measure_wall_ms(cmd, env, args.timeout)
                    verify_pdf_output(eng["key"], out_path)

            # Interleaved wall-time rounds (rotating engine order each round)
            for round_idx in range(args.runs):
                order = active[round_idx % len(active) :] + active[: round_idx % len(active)]
                for eng in order:
                    cmd, out_path = invoke_info(eng)
                    if out_path and out_path.exists():
                        out_path.unlink()
                    wall_samples[eng["key"]].append(measure_wall_ms(cmd, env, args.timeout))
                    verify_pdf_output(eng["key"], out_path)

            # Separate interleaved peak RSS probes via /usr/bin/time (when available)
            if Path("/usr/bin/time").is_file():
                for round_idx in range(rss_runs):
                    order = active[round_idx % len(active) :] + active[: round_idx % len(active)]
                    for eng in order:
                        cmd, out_path = invoke_info(eng)
                        if out_path and out_path.exists():
                            out_path.unlink()
                        rss = measure_rss_mib(cmd, env, args.timeout)
                        verify_pdf_output(eng["key"], out_path)
                        if rss is not None:
                            rss_samples[eng["key"]].append(rss)

            for eng in active:
                ekey = eng["key"]
                ws = wall_samples[ekey]
                rs = rss_samples[ekey]
                entry = {
                    "runs": len(ws),
                    "min_ms": round(min(ws), 2),
                    "median_ms": round(statistics.median(ws), 2),
                    "p95_ms": round(percentile(ws, 95.0), 2),
                    "peak_rss_mib": round(statistics.median(rs), 1) if rs else None,
                    "wall_samples_ms": [round(x, 3) for x in ws],
                    "rss_samples_mib": [round(x, 2) for x in rs],
                }
                if ekey in pdf_meta:
                    entry.update(pdf_meta[ekey])
                results[wl_key][ekey] = entry

    cpu_model = platform.processor() or platform.machine()
    if platform.system() == "Darwin" and shutil.which("sysctl"):
        brand = subprocess.run(
            ["sysctl", "-n", "machdep.cpu.brand_string"],
            capture_output=True,
            text=True,
            check=False,
        ).stdout.strip()
        if brand:
            cpu_model = brand

    load_end = round(os.getloadavg()[0], 2) if hasattr(os, "getloadavg") else None

    return {
        "schema": 1,
        "measured_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "environment": {
            "os": f"{platform.system()} {platform.release()}",
            "machine": platform.machine(),
            "cpu": cpu_model,
            "python": platform.python_version(),
            "load_avg_1m_start": load_start,
            "load_avg_1m_end": load_end,
        },
        "settings": {
            "runs": args.runs,
            "warmup": args.warmup,
            "rss_runs": rss_runs,
            "timeout_s": args.timeout,
        },
        "inputs_bytes": input_sizes,
        "engines": [
            {
                "key": eng["key"],
                "label": eng["label"],
                "input_kind": eng["input_kind"],
                "version": eng["version"],
                "binary_bytes": eng["binary_bytes"],
                "binary_mb": round(eng["binary_bytes"] / 1e6, 2),
                "binary_mib": round(eng["binary_bytes"] / (1024.0 * 1024.0), 2),
                "shared_lib_count": len(eng["shared_libs"]),
                "shared_libs": eng["shared_libs"],
                "external_engines": eng["external_engines"],
                "external_note": eng["external_note"],
                "cold_note": eng["cold_note"],
            }
            for eng in active
        ],
        "skipped": skipped,
        "workloads": [{"key": wl["key"], "label": wl["label"]} for wl in workloads],
        "results": results,
    }


def format_markdown(report: dict) -> str:
    env = report["environment"]
    s = report["settings"]
    load_str = ""
    if env.get("load_avg_1m_start") is not None and env.get("load_avg_1m_end") is not None:
        load_str = f", 1m load {env['load_avg_1m_start']:.2f} to {env['load_avg_1m_end']:.2f}"
    lines = [
        "### PDF Engine Benchmark",
        "",
        f"Measured on {report['measured_utc'][:10]} ({env['cpu']}, {env['os']}, {env['machine']}{load_str}). "
        f"{s['warmup']} warm-up runs followed by {s['runs']} interleaved timed rounds per workload; "
        f"max single-process RSS is the median of {s['rss_runs']} `/usr/bin/time` runs "
        f"(largest individual process peak, not simultaneous parent+child sum). "
        f"Direct `.tex`/`.typ` runs and Markdown pipelines are separate end-to-end workflows.",
        "",
        "#### Installed engines and footprint",
        "",
        "| Engine | Version | Input | Binary size | External dependencies |",
        "| --- | --- | --- | ---: | --- |",
    ]
    for eng in report["engines"]:
        size_str = f"{eng['binary_bytes']:,} B ({eng['binary_mb']:.2f} MB, {eng['binary_mib']:.2f} MiB)"
        lines.append(
            f"| {eng['label']} | `{eng['version']}` | `{eng['input_kind']}` | {size_str} | {eng['external_note']} |"
        )

    if report["skipped"]:
        lines.append("")
        skipped_text = "; ".join(f"{item['label']} ({item['reason']})" for item in report["skipped"])
        lines.append(f"Not installed on this machine (skipped): {skipped_text}.")

    lines += [
        "",
        "#### Runtime and memory",
        "",
        "| Workload | Engine | Median wall (ms) | p95 wall (ms) | Max single-process RSS (MiB) | Output PDF |",
        "| --- | --- | ---: | ---: | ---: | ---: |",
    ]
    for wl in report["workloads"]:
        wl_key = wl["key"]
        for eng in report["engines"]:
            r = report["results"][wl_key][eng["key"]]
            rss = f"{r['peak_rss_mib']:.1f}" if r["peak_rss_mib"] is not None else "n/a"
            if "pdf_bytes" in r:
                pages = f", {r['pdf_pages']}p" if r.get("pdf_pages") else ""
                out_str = f"{r['pdf_bytes']:,} B{pages}"
            else:
                out_str = f"`{eng['cold_note']}`"
            lines.append(
                f"| {wl['label']} | {eng['label']} | {r['median_ms']:.2f} | {r['p95_ms']:.2f} | {rss} | {out_str} |"
            )

    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--weavon", help="Path to weavon binary (auto-detected if omitted)")
    parser.add_argument("--pandoc", help="Path to pandoc binary (auto-detected if omitted)")
    parser.add_argument("--typst", help="Path to typst binary (auto-detected if omitted)")
    parser.add_argument("--tectonic", help="Path to tectonic binary (auto-detected if omitted)")
    parser.add_argument("--runs", type=int, default=11, help="Timed rounds per workload (default: 11)")
    parser.add_argument("--warmup", type=int, default=2, help="Warm-up runs per engine (default: 2)")
    parser.add_argument("--rss-runs", type=int, default=3, help="/usr/bin/time RSS probes per workload (default: 3)")
    parser.add_argument("--timeout", type=int, default=60, help="Per-run timeout in seconds (default: 60)")
    parser.add_argument("--json", dest="json_out", help="Write JSON results to FILE (or '-' for stdout)")
    args = parser.parse_args(argv)

    if args.runs < 1:
        parser.error("--runs must be at least 1")
    if args.warmup < 0:
        parser.error("--warmup must be non-negative")
    if args.rss_runs < 1:
        parser.error("--rss-runs must be at least 1")
    if args.timeout < 1:
        parser.error("--timeout must be at least 1")

    report = run_benchmark(args)

    if args.json_out == "-":
        print(json.dumps(report, indent=2))
    else:
        if args.json_out:
            out_path = Path(args.json_out)
            out_path.parent.mkdir(parents=True, exist_ok=True)
            out_path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print(format_markdown(report), end="")
    return 0


if __name__ == "__main__":
    sys.exit(main())
