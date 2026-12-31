#!/usr/bin/env python3
"""Repeatable rival benchmark runner and honest comparison report generator.

Discovers locally installed document tools (`weavon`, `pandoc`, `soffice`,
`pdftotext`, `typst`, `tectonic`, `markitdown`, `docling`), skips absent tools
with recorded reasons, runs interleaved timed workloads with output and quality
checks, and writes one self-contained JSON record plus an optional Markdown
comparison report.

Usage:
    python3 tools/bench/rival_bench.py discover
    python3 tools/bench/rival_bench.py run --out FILE [--markdown-out FILE]
    python3 tools/bench/rival_bench.py render INPUT.json [--out FILE]
"""

from __future__ import annotations

import argparse
import dataclasses
import datetime
import hashlib
import importlib.util
import json
import os
import pathlib
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
from collections.abc import Callable
from typing import Literal

BENCH_DIR = pathlib.Path(__file__).resolve().parent
ROOT = BENCH_DIR.parents[1]
if str(BENCH_DIR) not in sys.path:
    sys.path.insert(0, str(BENCH_DIR))
if str(ROOT / "tools") not in sys.path:
    sys.path.insert(0, str(ROOT / "tools"))

import oracle as repo_oracle  # noqa: E402
import paths as repo_paths  # noqa: E402
import pdf_engines  # noqa: E402
import run as bench_run  # noqa: E402
import suite as bench_suite  # noqa: E402
import verify_results  # noqa: E402

SCHEMA_VERSION = 1
RESULT_KIND = "weavon-rival-benchmark"
MIN_RECOMMENDED_RUNS = 5
DEFAULT_RUNS = 7
DEFAULT_WARMUP = 2

MACOS_SOFFICE = pathlib.Path("/Applications/LibreOffice.app/Contents/MacOS/soffice")
WEAVON_SCAN_REFUSAL_MARKERS: tuple[str, ...] = (
    "the scan needs an ocr model.",
    "e_ocr_pack_missing",
)
WEAVON_SCAN_WARNING_MARKERS: tuple[str, ...] = (
    "w_pdf_scanned_page_needs_ocr",
    "scannedpageneedsocr",
)
PDF_WORKLOAD_IDS = frozenset({"docx-to-pdf", "md-to-pdf-report"})
WEAVON_TOOL_KEYS = frozenset({"weavon", "weavon-native", "weavon-compat"})
_QUOTED_TEXT_RE = re.compile(r"""(["'])([^"'\r\n]*)\1""")


def sanitize_diagnostic_text(text: str) -> str:
    """Strip local host, repository, home, and temp filesystem paths from public diagnostics."""
    cleaned = text.replace(str(ROOT), "<repo>")
    cleaned = _QUOTED_TEXT_RE.sub(
        lambda m: f"{m.group(1)}<path>{m.group(1)}" if verify_results.LOCAL_PATH_RE.search(m.group(2)) else m.group(0),
        cleaned,
    )
    cleaned = verify_results.LOCAL_PATH_RE.sub("<path>", cleaned)
    try:
        cleaned = cleaned.replace(str(pathlib.Path.home()), "<home>")
    except RuntimeError:
        pass
    return " ".join(cleaned.split())


@dataclasses.dataclass(frozen=True)
class RivalSpec:
    id: str
    label: str
    category: str
    executables: tuple[str, ...] = ()
    extra_paths: tuple[pathlib.Path, ...] = ()
    python_module: str | None = None
    version_args: tuple[str, ...] = ("--version",)


RIVALS: tuple[RivalSpec, ...] = (
    RivalSpec("weavon", "Weavon", "converter", ("weavon",)),
    RivalSpec("pandoc", "Pandoc", "markup", ("pandoc",)),
    RivalSpec("soffice", "LibreOffice", "office", ("soffice", "libreoffice"), (MACOS_SOFFICE,)),
    RivalSpec("pdftotext", "Poppler pdftotext", "pdf-extract", ("pdftotext",), version_args=("-v",)),
    RivalSpec("typst", "Typst", "pdf-generate", ("typst",)),
    RivalSpec("tectonic", "Tectonic", "pdf-generate", ("tectonic",)),
    RivalSpec("markitdown", "MarkItDown", "extract", ("markitdown",), python_module="markitdown"),
    RivalSpec("docling", "Docling", "extract-ocr", ("docling",), python_module="docling"),
)
RIVAL_BY_ID: dict[str, RivalSpec] = {spec.id: spec for spec in RIVALS}


@dataclasses.dataclass(frozen=True)
class DiscoveredRival:
    id: str
    label: str
    category: str
    status: str
    version: str | None = None
    reason: str | None = None
    argv_prefix: tuple[str, ...] = ()
    binary_path: pathlib.Path | None = None
    binary_bytes: int | None = None
    sha256: str | None = None
    invocation_kind: str = "absent"

    def to_record(self) -> dict[str, object]:
        rec: dict[str, object] = {
            "id": self.id,
            "label": self.label,
            "category": self.category,
            "status": self.status,
            "invocation_kind": self.invocation_kind,
            "version": self.version,
        }
        if self.reason is not None:
            rec["reason"] = self.reason
        if self.binary_bytes is not None:
            rec["binary_bytes"] = self.binary_bytes
        if self.sha256 is not None:
            rec["sha256"] = self.sha256
        return rec


@dataclasses.dataclass(frozen=True)
class VerificationResult:
    ok: bool
    notes: tuple[str, ...]
    quality: dict[str, object]


def _pdf_escape(text: str) -> str:
    return text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


def _assemble_pdf(objects: list[bytes]) -> bytes:
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = [0]
    for idx, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out.extend(f"{idx} 0 obj\n".encode("ascii"))
        out.extend(body)
        if not body.endswith(b"\n"):
            out.extend(b"\n")
        out.extend(b"endobj\n")
    xref_pos = len(out)
    out.extend(f"xref\n0 {len(objects) + 1}\n".encode("ascii"))
    out.extend(b"0000000000 65535 f \n")
    for off in offsets[1:]:
        out.extend(f"{off:010d} 00000 n \n".encode("ascii"))
    out.extend(
        (
            f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\n"
            f"startxref\n{xref_pos}\n%%EOF\n"
        ).encode("ascii")
    )
    return bytes(out)


def two_column_expected_phrases(pages: int = 4) -> list[str]:
    """Return ordered unique 6-word phrases expected when reading columns in order."""
    phrases: list[str] = []
    for page in range(1, pages + 1):
        for col_name in ("left", "right"):
            for para in range(1, 5):
                phrases.append(
                    f"page{page} {col_name} column paragraph{para} verifies order"
                )
    return phrases


def build_two_column_pdf(pages: int = 4) -> bytes:
    """Build a deterministic multi-page two-column PDF with zero external downloads."""
    page_refs = " ".join(f"{4 + i * 2} 0 R" for i in range(pages))
    objects: list[bytes] = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        f"<< /Type /Pages /Kids [{page_refs}] /Count {pages} >>".encode("ascii"),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    for page in range(1, pages + 1):
        page_obj_num = 4 + (page - 1) * 2
        content_obj_num = page_obj_num + 1
        lines: list[str] = []
        lines.append("BT /F1 13 Tf 1 0 0 1 54 748 Tm (Synthetic Two Column Benchmark Page " + str(page) + ") Tj ET")
        for col_idx, (col_name, x_pos) in enumerate((("left", 54), ("right", 324))):
            y_pos = 710
            for para in range(1, 5):
                phrase = f"page{page} {col_name} column paragraph{para} verifies order"
                detail = f"section {page}.{col_idx + 1}.{para} deterministic extraction marker."
                lines.append(f"BT /F1 10 Tf 1 0 0 1 {x_pos} {y_pos} Tm ({_pdf_escape(phrase)}) Tj ET")
                lines.append(f"BT /F1 10 Tf 1 0 0 1 {x_pos} {y_pos - 14} Tm ({_pdf_escape(detail)}) Tj ET")
                y_pos -= 48
        stream = ("\n".join(lines) + "\n").encode("ascii")
        objects.append(
            (
                f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
                f"/Resources << /Font << /F1 3 0 R >> >> /Contents {content_obj_num} 0 R >>"
            ).encode("ascii")
        )
        objects.append(
            f"<< /Length {len(stream)} >>\nstream\n".encode("ascii") + stream + b"endstream"
        )
    return _assemble_pdf(objects)


def build_scanned_image_pdf() -> bytes:
    """Build a deterministic 1-page image-only PDF containing zero text operators."""
    width, height = 32, 32
    pixels = bytes(((x * 7 + y * 11) % 256) for y in range(height) for x in range(width))
    content = b"q\n400 0 0 400 100 200 cm\n/Im0 Do\nQ\n"
    objects: list[bytes] = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        (
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            b"/Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
        ),
        (
            f"<< /Type /XObject /Subtype /Image /Width {width} /Height {height} "
            f"/ColorSpace /DeviceGray /BitsPerComponent 8 /Length {len(pixels)} >>\nstream\n"
        ).encode("ascii")
        + pixels
        + b"\nendstream",
        f"<< /Length {len(content)} >>\nstream\n".encode("ascii") + content + b"endstream",
    ]
    return _assemble_pdf(objects)


def ordered_phrase_recall(text: str, phrases: list[str]) -> float:
    """Return fraction of `phrases` found in `text` in monotonically increasing order."""
    if not phrases:
        return 1.0
    normalized = " ".join(text.lower().split())
    positions: list[int] = []
    for phrase in phrases:
        pos = normalized.find(phrase.lower())
        if pos >= 0:
            positions.append(pos)
    if not positions:
        return 0.0
    lis_tails: list[int] = []
    for pos in positions:
        lo, hi = 0, len(lis_tails)
        while lo < hi:
            mid = (lo + hi) // 2
            if lis_tails[mid] < pos:
                lo = mid + 1
            else:
                hi = mid
        if lo == len(lis_tails):
            lis_tails.append(pos)
        else:
            lis_tails[lo] = pos
    return round(len(lis_tails) / len(phrases), 4)


def verify_html(raw: bytes) -> VerificationResult:
    if not raw.strip():
        return VerificationResult(False, ("output is empty",), {"non_empty": False})
    text = raw.decode("utf-8", errors="replace")
    has_heading = "<h1" in text.lower() or "<h2" in text.lower()
    has_table = "<table" in text.lower()
    ok = has_heading and has_table
    notes = () if ok else ("HTML missing expected heading or table markup",)
    return VerificationResult(
        ok,
        notes,
        {"non_empty": True, "has_heading": has_heading, "has_table": has_table},
    )


def verify_markdown_docx(raw: bytes) -> VerificationResult:
    if not raw.strip():
        return VerificationResult(False, ("output is empty",), {"non_empty": False})
    text = raw.decode("utf-8", errors="replace")
    markers = ["Part 1", "pump station", "Part 10", "Part 50"]
    recall = ordered_phrase_recall(text, markers)
    ok = recall >= 0.75
    notes = () if ok else (f"expected DOCX markers recall {recall:.2f} < 0.75",)
    return VerificationResult(
        ok,
        notes,
        {"non_empty": True, "marker_recall": recall},
    )


def verify_pdf_output(raw: bytes) -> VerificationResult:
    if not raw.startswith(b"%PDF-") or b"%%EOF" not in raw:
        return VerificationResult(False, ("output is not a valid PDF",), {"valid_pdf": False, "pdf_pages": 0})
    pages = pdf_engines.count_pdf_pages(raw) or 0
    ok = pages >= 1
    notes = () if ok else ("PDF contains 0 detectable pages",)
    return VerificationResult(ok, notes, {"valid_pdf": True, "pdf_pages": pages})


def verify_two_column_extraction(raw: bytes) -> VerificationResult:
    if not raw.strip():
        return VerificationResult(
            False,
            ("output is empty",),
            {"non_empty": False, "ordered_phrase_recall": 0.0},
        )
    text = raw.decode("utf-8", errors="replace")
    phrases = two_column_expected_phrases()
    recall = ordered_phrase_recall(text, phrases)
    found_any = sum(1 for p in phrases if p in " ".join(text.lower().split()))
    ok = found_any > 0
    notes = ()
    if recall < 0.9:
        notes = (f"ordered two-column phrase recall is {recall:.2f} ({found_any}/{len(phrases)} present)",)
    return VerificationResult(
        ok,
        notes,
        {
            "non_empty": True,
            "phrases_present": found_any,
            "phrases_total": len(phrases),
            "ordered_phrase_recall": recall,
        },
    )


def verify_scanned_extraction(
    raw: bytes,
    stderr_text: str,
    exit_code: int,
    *,
    rival_id: str = "weavon",
) -> VerificationResult:
    text = raw.decode("utf-8", errors="replace").strip()
    is_empty = len(text) == 0
    lower_err = stderr_text.lower()
    weavon_ocr_refusal = (
        rival_id == "weavon"
        and exit_code == 4
        and len(raw) == 0
        and any(marker in lower_err for marker in WEAVON_SCAN_REFUSAL_MARKERS)
    )

    if exit_code == 0:
        warned = any(
            marker in lower_err
            for marker in (
                *WEAVON_SCAN_REFUSAL_MARKERS,
                *WEAVON_SCAN_WARNING_MARKERS,
                "scanned",
                "no extractable text",
                "no text",
                "ocr",
            )
        )
        if is_empty and not warned:
            note = "returned empty text with exit 0 and no scan/OCR warning"
        elif is_empty:
            note = "reported empty or scan condition cleanly with exit 0"
        else:
            note = f"extracted {len(text)} chars from image-only page"
        return VerificationResult(
            True,
            (note,),
            {
                "extracted_chars": len(text),
                "empty_without_ocr": is_empty,
                "warned_on_scan": warned,
                "exit_code": exit_code,
            },
        )

    if weavon_ocr_refusal:
        return VerificationResult(
            True,
            ("reported missing OCR model cleanly (exit 4, E_OCR_PACK_MISSING)",),
            {
                "extracted_chars": 0,
                "empty_without_ocr": True,
                "warned_on_scan": True,
                "exit_code": exit_code,
            },
        )

    detail = sanitize_diagnostic_text(stderr_text)[:200]
    fail_note = f"unexpected exit {exit_code} on scanned PDF"
    if detail:
        fail_note = f"{fail_note}: {detail}"
    return VerificationResult(
        False,
        (fail_note,),
        {
            "extracted_chars": len(text),
            "empty_without_ocr": is_empty,
            "warned_on_scan": False,
            "exit_code": exit_code,
        },
    )


def classify_speed_verdict(candidate: dict, baseline: dict) -> tuple[str, bool]:
    """Classify candidate vs baseline speed using median and [min, max] noise floor."""
    if candidate.get("error_count", 0) > 0 or not candidate.get("verified", False):
        return "error", False
    if baseline.get("error_count", 0) > 0 or not baseline.get("verified", False):
        return "inconclusive", False
    c_spread = candidate["spread_ms"]
    b_spread = baseline["spread_ms"]
    overlap = not (c_spread["max"] < b_spread["min"] or b_spread["max"] < c_spread["min"])
    if overlap:
        return "tie", True
    if candidate["median_ms"] < baseline["median_ms"]:
        return "win", False
    return "loss", False


def compare_rival_entries(
    workload_id: str,
    candidate: dict,
    baseline: dict,
    *,
    candidate_key: str,
    baseline_key: str,
    check_output_equal: bool,
    tradeoff_loss: bool = False,
) -> dict[str, object]:
    """Build a complete speed, RSS, and quality comparison record."""
    eps = 1e-6
    speed_verdict, noise_overlap = classify_speed_verdict(candidate, baseline)
    speedup = None
    rss_ratio = None
    if candidate.get("samples_ms") and baseline.get("samples_ms"):
        speedup = round(max(baseline["median_ms"], eps) / max(candidate["median_ms"], eps), 3)
        c_rss = candidate.get("peak_memory_bytes")
        b_rss = baseline.get("peak_memory_bytes")
        if isinstance(c_rss, int) and isinstance(b_rss, int) and c_rss > 0 and b_rss > 0:
            rss_ratio = round(b_rss / c_rss, 3)

    both_verified = (
        bool(candidate.get("verified", False))
        and bool(baseline.get("verified", False))
        and candidate.get("error_count", 0) == 0
        and baseline.get("error_count", 0) == 0
    )
    output_equal = None
    if check_output_equal and both_verified and candidate.get("output_sha256") and baseline.get("output_sha256"):
        output_equal = candidate["output_sha256"] == baseline["output_sha256"]

    notes: list[str] = []
    quality_verdict = "comparable"
    if speed_verdict == "error":
        quality_verdict = "error"
        notes.append(f"{candidate_key} failed verification or exited non-zero")
    elif speed_verdict == "inconclusive":
        quality_verdict = "inconclusive"
        notes.append(f"{baseline_key} failed verification or exited non-zero")
    elif workload_id == "pdf-extract-two-column":
        c_rec = float((candidate.get("quality") or {}).get("ordered_phrase_recall", 0.0))
        b_rec = float((baseline.get("quality") or {}).get("ordered_phrase_recall", 0.0))
        if c_rec + 0.02 < b_rec:
            quality_verdict = "loss"
            notes.append(f"lower ordered phrase recall ({c_rec:.2f} vs {b_rec:.2f})")
        elif c_rec > b_rec + 0.02:
            quality_verdict = "win"
            notes.append(f"higher ordered phrase recall ({c_rec:.2f} vs {b_rec:.2f})")
    elif tradeoff_loss:
        quality_verdict = "tradeoff"
        notes.append("rival targets richer Word layout, native TeX packages, or OCR transcription that Weavon trades for speed and small size")

    if noise_overlap:
        notes.append("run ranges overlap so speed difference is within the noise floor")

    overall = speed_verdict
    if quality_verdict == "loss" and overall == "win":
        overall = "tradeoff"
    elif quality_verdict == "tradeoff" and overall == "win":
        overall = "tradeoff"

    result: dict[str, object] = {
        "candidate": candidate_key,
        "baseline": baseline_key,
        "speedup_median": speedup,
        "output_equal": output_equal,
        "speed_verdict": speed_verdict,
        "quality_verdict": quality_verdict,
        "overall_verdict": overall,
        "noise_floor_overlap": noise_overlap,
        "notes": notes,
    }
    if rss_ratio is not None:
        result["rss_ratio"] = rss_ratio
    return result


def _read_version_line(argv: list[str], env: dict[str, str]) -> str:
    try:
        proc = subprocess.run(argv, capture_output=True, text=True, env=env, timeout=15, check=False)
    except (OSError, subprocess.SubprocessError):
        return "unknown"
    text = (proc.stdout or proc.stderr or "").strip()
    if not text:
        return "unknown"
    lines = bench_run.public_version(text)
    first = lines[0] if lines else text.splitlines()[0]
    return sanitize_diagnostic_text(first)


def _sanitized_explicit_reason(spec_id: str, err: BaseException) -> str:
    msg = str(err)
    if "reports Weavon in --version" in msg:
        return f"explicit --{spec_id} path points to a Weavon binary, not upstream Pandoc"
    if "not an executable file" in msg:
        return f"explicit --{spec_id} path is not an executable file"
    return sanitize_diagnostic_text(msg) or f"invalid --{spec_id} path"


def discover_rival(
    spec: RivalSpec,
    *,
    explicit: str | None = None,
    env: dict[str, str] | None = None,
    root: pathlib.Path = ROOT,
) -> DiscoveredRival:
    """Discover one rival binary or Python module without downloading anything."""
    run_env = bench_suite.clean_env() if env is None else env

    if spec.id == "pandoc":
        try:
            path, reason = pdf_engines.find_upstream_pandoc(explicit)
        except SystemExit as err:
            return DiscoveredRival(
                spec.id,
                spec.label,
                spec.category,
                "absent",
                reason=_sanitized_explicit_reason(spec.id, err),
            )
        if path is None:
            return DiscoveredRival(
                spec.id,
                spec.label,
                spec.category,
                "absent",
                reason=sanitize_diagnostic_text(reason or "not installed"),
            )
        return DiscoveredRival(
            id=spec.id,
            label=spec.label,
            category=spec.category,
            status="installed",
            version=_read_version_line([str(path), *spec.version_args], run_env),
            argv_prefix=(str(path),),
            binary_path=path,
            binary_bytes=path.stat().st_size,
            sha256=bench_run.file_sha256(path),
            invocation_kind="binary",
        )

    candidates: list[pathlib.Path | str] = []
    if spec.id == "weavon":
        candidates.extend(
            [
                repo_paths.cargo_binary("weavon", "dist", root=root),
                repo_paths.cargo_binary("weavon", "release", root=root),
                "weavon",
            ]
        )
    else:
        candidates.extend(spec.executables)
        candidates.extend(spec.extra_paths)

    found: pathlib.Path | None = None
    if explicit:
        try:
            found = pdf_engines.find_executable(explicit, [], spec.id)
        except SystemExit as err:
            return DiscoveredRival(
                spec.id,
                spec.label,
                spec.category,
                "absent",
                reason=_sanitized_explicit_reason(spec.id, err),
            )
    else:
        found = pdf_engines.find_executable(None, candidates, spec.id)

    if found is not None:
        return DiscoveredRival(
            id=spec.id,
            label=spec.label,
            category=spec.category,
            status="installed",
            version=_read_version_line([str(found), *spec.version_args], run_env),
            argv_prefix=(str(found),),
            binary_path=found,
            binary_bytes=found.stat().st_size,
            sha256=bench_run.file_sha256(found),
            invocation_kind="binary",
        )

    if spec.python_module and importlib.util.find_spec(spec.python_module) is not None:
        ver_cmd = [sys.executable, "-m", spec.python_module, *spec.version_args]
        return DiscoveredRival(
            id=spec.id,
            label=spec.label,
            category=spec.category,
            status="installed",
            version=_read_version_line(ver_cmd, run_env),
            argv_prefix=(sys.executable, "-m", spec.python_module),
            invocation_kind="python-module",
        )

    return DiscoveredRival(
        id=spec.id,
        label=spec.label,
        category=spec.category,
        status="absent",
        reason="not installed on PATH or standard application paths",
    )


def discover_all_rivals(
    overrides: dict[str, str | None] | None = None,
    *,
    env: dict[str, str] | None = None,
    root: pathlib.Path = ROOT,
) -> dict[str, DiscoveredRival]:
    ov = overrides or {}
    return {
        spec.id: discover_rival(spec, explicit=ov.get(spec.id), env=env, root=root)
        for spec in RIVALS
    }


@dataclasses.dataclass(frozen=True)
class ParticipantCommand:
    key: str
    rival_id: str
    mode: str
    argv: list[str]
    display_cmd: list[str]
    output_mode: Literal["stdout", "file"]
    output_path: pathlib.Path | None = None


@dataclasses.dataclass(frozen=True)
class WorkloadDef:
    id: str
    category: str
    label: str
    description: str
    participants: tuple[str, ...]
    known_tradeoffs: tuple[str, ...]
    tradeoff_rivals: frozenset[str] = frozenset()
    allow_empty_output: bool = False


WORKLOADS: tuple[WorkloadDef, ...] = (
    WorkloadDef(
        id="md-to-html-1m",
        category="markup",
        label="Markdown to HTML (suite-1m.md)",
        description="Converts the synthetic Markdown suite document to HTML in native and Pandoc-compatible modes.",
        participants=("weavon-native", "weavon-compat", "pandoc"),
        known_tradeoffs=(
            "Compat mode checks byte-identical output against Pandoc; native mode may emit Weavon extensions.",
        ),
    ),
    WorkloadDef(
        id="docx-to-md",
        category="office",
        label="DOCX to Markdown (suite-106k.docx)",
        description="Extracts Markdown from the suite DOCX document across converter and extraction rivals.",
        participants=("weavon-native", "weavon-compat", "pandoc", "markitdown", "docling"),
        known_tradeoffs=(
            "Markdown conventions differ across Pandoc, MarkItDown, and Docling; verification checks structural text recall.",
        ),
    ),
    WorkloadDef(
        id="docx-to-pdf",
        category="office",
        label="DOCX to PDF (suite-106k.docx)",
        description="Renders the suite DOCX document to PDF comparing Weavon embedded PDF with LibreOffice.",
        participants=("weavon-native", "soffice"),
        known_tradeoffs=(
            "Weavon converts DOCX through its document model for speed and small size; LibreOffice renders Word page geometry, headers, and line breaks closer to Microsoft Word.",
        ),
        tradeoff_rivals=frozenset({"soffice"}),
    ),
    WorkloadDef(
        id="md-to-pdf-report",
        category="pdf-generate",
        label="Technical report to PDF (8 sections)",
        description="Compiles an 8-section technical report with tables, code, and math to PDF.",
        participants=("weavon-native", "typst", "tectonic", "pandoc-typst", "pandoc-tectonic"),
        known_tradeoffs=(
            "Typst and Tectonic compile native .typ and .tex sources with full native package ecosystems; Weavon compiles Markdown in one offline binary.",
        ),
        tradeoff_rivals=frozenset({"typst", "tectonic", "pandoc-typst", "pandoc-tectonic"}),
    ),
    WorkloadDef(
        id="pdf-extract-two-column",
        category="pdf-extract",
        label="Two-column PDF text extraction (4 pages)",
        description="Extracts text from a deterministic 4-page two-column PDF and scores ordered phrase recall.",
        participants=("weavon-native", "pdftotext", "markitdown", "docling"),
        known_tradeoffs=(
            "Speed alone does not prove extraction quality; ordered phrase recall measures whether left and right columns stay in reading order.",
        ),
    ),
    WorkloadDef(
        id="pdf-extract-scanned",
        category="pdf-scanned",
        label="Image-only scanned PDF handling (1 page)",
        description="Runs against a deterministic 1-page image-only PDF with zero text layer to surface OCR limits.",
        participants=("weavon-native", "pdftotext", "markitdown", "docling"),
        known_tradeoffs=(
            "Without OCR enabled, Weavon and pdftotext cannot transcribe rasterized pages; OCR-capable rivals such as Docling win on scanned PDFs at higher time and memory cost.",
        ),
        tradeoff_rivals=frozenset({"docling"}),
        allow_empty_output=True,
    ),
)
WORKLOAD_BY_ID: dict[str, WorkloadDef] = {w.id: w for w in WORKLOADS}


def _prepare_fixture(
    workload_id: str,
    scratch: pathlib.Path,
    root: pathlib.Path,
) -> tuple[pathlib.Path, dict[str, object], dict[str, pathlib.Path]]:
    """Return (primary_input_path, input_metadata, extra_format_paths)."""
    if workload_id == "md-to-html-1m":
        rel = "benchmarks/inputs/suite-1m.md"
        meta = bench_suite.input_metadata(rel, root)
        return root / rel, {**meta, "synthetic": False}, {}
    if workload_id in ("docx-to-md", "docx-to-pdf"):
        rel = "benchmarks/inputs/suite-106k.docx"
        meta = bench_suite.input_metadata(rel, root)
        return root / rel, {**meta, "synthetic": False}, {}
    if workload_id == "md-to-pdf-report":
        md_rel = "benchmarks/inputs/pdf/tech-report.md"
        typ_rel = "benchmarks/inputs/pdf/tech-report.typ"
        tex_rel = "benchmarks/inputs/pdf/tech-report.tex"
        meta = bench_suite.input_metadata(md_rel, root)
        return (
            root / md_rel,
            {**meta, "synthetic": False},
            {"typst": root / typ_rel, "latex": root / tex_rel},
        )
    if workload_id == "pdf-extract-two-column":
        raw = build_two_column_pdf()
        path = scratch / "synthetic-two-column.pdf"
        path.write_bytes(raw)
        return (
            path,
            {
                "path": "synthetic:two-column-4p.pdf",
                "bytes": len(raw),
                "sha256": hashlib.sha256(raw).hexdigest(),
                "synthetic": True,
            },
            {},
        )
    if workload_id == "pdf-extract-scanned":
        raw = build_scanned_image_pdf()
        path = scratch / "synthetic-scanned-1p.pdf"
        path.write_bytes(raw)
        return (
            path,
            {
                "path": "synthetic:scanned-image-1p.pdf",
                "bytes": len(raw),
                "sha256": hashlib.sha256(raw).hexdigest(),
                "synthetic": True,
            },
            {},
        )
    raise ValueError(f"Unknown workload id: {workload_id}")


def _build_participant_commands(
    wl: WorkloadDef,
    rivals: dict[str, DiscoveredRival],
    exec_weavon: pathlib.Path,
    primary_input: pathlib.Path,
    input_label: str,
    extra_inputs: dict[str, pathlib.Path],
    outdir: pathlib.Path,
) -> tuple[list[ParticipantCommand], list[dict[str, str]]]:
    """Build runnable command specs for installed participants and skip records for absent ones."""
    compat_flag = f"--compat=pandoc-{repo_oracle.declared_number()}"
    active: list[ParticipantCommand] = []
    skipped: list[dict[str, str]] = []

    for part in wl.participants:
        if part in ("weavon-native", "weavon-compat"):
            r_weavon = rivals["weavon"]
            if r_weavon.status != "installed":
                skipped.append({"rival": part, "reason": r_weavon.reason or "absent"})
                continue
            is_compat = part == "weavon-compat"
            mode = "compat" if is_compat else "native"
            prefix = [str(exec_weavon), *([compat_flag] if is_compat else [])]
            disp_prefix = ["weavon", *([compat_flag] if is_compat else [])]
            if wl.id == "md-to-html-1m":
                active.append(
                    ParticipantCommand(
                        part,
                        "weavon",
                        mode,
                        [*prefix, "-f", "markdown", "-t", "html", str(primary_input)],
                        [*disp_prefix, "-f", "markdown", "-t", "html", input_label],
                        "stdout",
                    )
                )
            elif wl.id == "docx-to-md":
                active.append(
                    ParticipantCommand(
                        part,
                        "weavon",
                        mode,
                        [*prefix, "-f", "docx", "-t", "markdown", str(primary_input)],
                        [*disp_prefix, "-f", "docx", "-t", "markdown", input_label],
                        "stdout",
                    )
                )
            elif wl.id in ("docx-to-pdf", "md-to-pdf-report"):
                out_pdf = outdir / f"{wl.id}-{part}.pdf"
                active.append(
                    ParticipantCommand(
                        part,
                        "weavon",
                        mode,
                        [*prefix, str(primary_input), "--pdf-engine=embedded", "-o", str(out_pdf)],
                        [*disp_prefix, input_label, "--pdf-engine=embedded", "-o", "<out.pdf>"],
                        "file",
                        out_pdf,
                    )
                )
            elif wl.id in ("pdf-extract-two-column", "pdf-extract-scanned"):
                active.append(
                    ParticipantCommand(
                        part,
                        "weavon",
                        mode,
                        [*prefix, "-f", "pdf", "-t", "plain", str(primary_input)],
                        [*disp_prefix, "-f", "pdf", "-t", "plain", input_label],
                        "stdout",
                    )
                )
            continue

        if part == "pandoc":
            r = rivals["pandoc"]
            if r.status != "installed":
                skipped.append({"rival": part, "reason": r.reason or "absent"})
                continue
            fmt_args = ["-f", "markdown", "-t", "html"] if wl.id == "md-to-html-1m" else ["-f", "docx", "-t", "markdown"]
            active.append(
                ParticipantCommand(
                    part,
                    "pandoc",
                    "rival",
                    [*r.argv_prefix, *fmt_args, str(primary_input)],
                    ["pandoc", *fmt_args, input_label],
                    "stdout",
                )
            )
        elif part == "soffice":
            r = rivals["soffice"]
            if r.status != "installed":
                skipped.append({"rival": part, "reason": r.reason or "absent"})
                continue
            lo_out = outdir / "soffice"
            lo_out.mkdir(parents=True, exist_ok=True)
            lo_profile = outdir / "lo-profile"
            lo_profile.mkdir(parents=True, exist_ok=True)
            out_pdf = lo_out / primary_input.with_suffix(".pdf").name
            active.append(
                ParticipantCommand(
                    part,
                    "soffice",
                    "rival",
                    [
                        *r.argv_prefix,
                        f"-env:UserInstallation={lo_profile.as_uri()}",
                        "--headless",
                        "--convert-to",
                        "pdf",
                        "--outdir",
                        str(lo_out),
                        str(primary_input),
                    ],
                    ["soffice", "--headless", "--convert-to", "pdf", "--outdir", "<outdir>", input_label],
                    "file",
                    out_pdf,
                )
            )
        elif part == "pdftotext":
            r = rivals["pdftotext"]
            if r.status != "installed":
                skipped.append({"rival": part, "reason": r.reason or "absent"})
                continue
            active.append(
                ParticipantCommand(
                    part,
                    "pdftotext",
                    "rival",
                    [*r.argv_prefix, str(primary_input), "-"],
                    ["pdftotext", input_label, "-"],
                    "stdout",
                )
            )
        elif part == "typst":
            r = rivals["typst"]
            if r.status != "installed":
                skipped.append({"rival": part, "reason": r.reason or "absent"})
                continue
            src = extra_inputs["typst"]
            out_pdf = outdir / f"{wl.id}-typst.pdf"
            active.append(
                ParticipantCommand(
                    part,
                    "typst",
                    "rival",
                    [*r.argv_prefix, "compile", str(src), str(out_pdf)],
                    ["typst", "compile", "benchmarks/inputs/pdf/tech-report.typ", "<out.pdf>"],
                    "file",
                    out_pdf,
                )
            )
        elif part == "tectonic":
            r = rivals["tectonic"]
            if r.status != "installed":
                skipped.append({"rival": part, "reason": r.reason or "absent"})
                continue
            src = extra_inputs["latex"]
            tec_dir = outdir / "tectonic"
            tec_dir.mkdir(parents=True, exist_ok=True)
            out_pdf = tec_dir / src.with_suffix(".pdf").name
            active.append(
                ParticipantCommand(
                    part,
                    "tectonic",
                    "rival",
                    [*r.argv_prefix, "-o", str(tec_dir), str(src)],
                    ["tectonic", "-o", "<outdir>", "benchmarks/inputs/pdf/tech-report.tex"],
                    "file",
                    out_pdf,
                )
            )
        elif part in ("pandoc-typst", "pandoc-tectonic"):
            eng_name = part.split("-", 1)[1]
            rp = rivals["pandoc"]
            re_eng = rivals[eng_name]
            if rp.status != "installed" or re_eng.status != "installed":
                missing = [k for k, v in (("pandoc", rp), (eng_name, re_eng)) if v.status != "installed"]
                skipped.append({"rival": part, "reason": f"missing {', '.join(missing)}"})
                continue
            out_pdf = outdir / f"{wl.id}-{part}.pdf"
            active.append(
                ParticipantCommand(
                    part,
                    "pandoc",
                    "rival",
                    [*rp.argv_prefix, str(primary_input), f"--pdf-engine={re_eng.argv_prefix[0]}", "-o", str(out_pdf)],
                    ["pandoc", input_label, f"--pdf-engine={eng_name}", "-o", "<out.pdf>"],
                    "file",
                    out_pdf,
                )
            )
        elif part == "markitdown":
            r = rivals["markitdown"]
            if r.status != "installed":
                skipped.append({"rival": part, "reason": r.reason or "absent"})
                continue
            active.append(
                ParticipantCommand(
                    part,
                    "markitdown",
                    "rival",
                    [*r.argv_prefix, str(primary_input)],
                    ["markitdown", input_label],
                    "stdout",
                )
            )
        elif part == "docling":
            r = rivals["docling"]
            if r.status != "installed":
                skipped.append({"rival": part, "reason": r.reason or "absent"})
                continue
            doc_dir = outdir / "docling"
            doc_dir.mkdir(parents=True, exist_ok=True)
            out_md = doc_dir / f"{primary_input.stem}.md"
            active.append(
                ParticipantCommand(
                    part,
                    "docling",
                    "rival",
                    [*r.argv_prefix, "--to", "md", "--output", str(doc_dir), str(primary_input)],
                    ["docling", "--to", "md", "--output", "<outdir>", input_label],
                    "file",
                    out_md,
                )
            )

    return active, skipped


def _run_one_sample(
    cmd: ParticipantCommand,
    env: dict[str, str],
    stdout_file: pathlib.Path,
    stderr_file: pathlib.Path,
    timeout: float,
) -> tuple[int, bench_run.Sample | None, str]:
    if cmd.output_mode == "file" and cmd.output_path is not None and cmd.output_path.exists():
        cmd.output_path.unlink()
    stdout_file.unlink(missing_ok=True)
    stderr_file.unlink(missing_ok=True)
    try:
        if os.name == "nt":
            code, sample = bench_suite._run_once_windows(
                cmd.argv,
                env=env,
                stdout_path=stdout_file if cmd.output_mode == "stdout" else os.devnull,
                stderr_path=stderr_file,
                timeout=timeout,
            )
        else:
            code, sample = bench_run.run_once(
                cmd.argv,
                os.devnull,
                stdout_path=str(stdout_file) if cmd.output_mode == "stdout" else os.devnull,
                stderr_path=str(stderr_file),
                timeout=timeout,
                env=env,
            )
    except subprocess.TimeoutExpired:
        return 124, None, f"timed out after {timeout}s"
    except OSError as err:
        return 127, None, sanitize_diagnostic_text(str(err))
    err_text = stderr_file.read_text(encoding="utf-8", errors="replace")[:1000] if stderr_file.is_file() else ""
    return code, sample, err_text


def _verify_workload_output(
    workload_id: str,
    raw: bytes,
    stderr_text: str,
    exit_code: int,
    *,
    rival_id: str = "weavon",
) -> VerificationResult:
    if workload_id == "md-to-html-1m":
        return verify_html(raw)
    if workload_id == "docx-to-md":
        return verify_markdown_docx(raw)
    if workload_id in PDF_WORKLOAD_IDS:
        return verify_pdf_output(raw)
    if workload_id == "pdf-extract-two-column":
        return verify_two_column_extraction(raw)
    if workload_id == "pdf-extract-scanned":
        return verify_scanned_extraction(raw, stderr_text, exit_code, rival_id=rival_id)
    raise ValueError(f"No verifier for workload {workload_id}")


def _verify_timed_sample(
    workload_id: str,
    cmd: ParticipantCommand,
    raw: bytes,
    stderr_text: str,
    exit_code: int,
    probe: dict[str, object],
) -> tuple[bool, str | None]:
    """Verify a timed run's output outside the timer against format rules and the probe output."""
    if workload_id != "pdf-extract-scanned" and exit_code != 0:
        detail = sanitize_diagnostic_text(stderr_text)[:200]
        msg = f"timed run exited with code {exit_code}"
        return False, f"{msg}: {detail}" if detail else msg

    ver = _verify_workload_output(workload_id, raw, stderr_text, exit_code, rival_id=cmd.rival_id)
    if not ver.ok:
        note = "; ".join(ver.notes) if ver.notes else "timed output failed verification"
        return False, sanitize_diagnostic_text(note)

    probe_bytes = int(probe["output_bytes"])
    probe_sha = probe["output_sha256"]
    actual_sha = hashlib.sha256(raw).hexdigest() if raw else None

    if workload_id in PDF_WORKLOAD_IDS:
        probe_pages = (probe.get("quality") or {}).get("pdf_pages")
        actual_pages = ver.quality.get("pdf_pages")
        if actual_pages != probe_pages:
            return False, f"timed PDF page count differed from probe ({actual_pages} vs {probe_pages})"
        size_tol = max(512, int(probe_bytes * 0.05))
        if abs(len(raw) - probe_bytes) > size_tol:
            return False, f"timed PDF size differed from probe ({len(raw)} B vs {probe_bytes} B)"
        return True, None

    if workload_id == "pdf-extract-scanned":
        if exit_code != probe["exit_code"]:
            return False, f"timed scan exit code differed from probe ({exit_code} vs {probe['exit_code']})"
        if cmd.rival_id == "docling" and int((probe.get("quality") or {}).get("extracted_chars", 0)) > 0:
            if int(ver.quality.get("extracted_chars", 0)) == 0:
                return False, "timed OCR output became empty relative to probe"
            return True, None
        if len(raw) != probe_bytes or actual_sha != probe_sha:
            return False, f"timed scan output differed from probe ({len(raw)} B vs {probe_bytes} B)"
        return True, None

    if len(raw) != probe_bytes or actual_sha != probe_sha:
        return False, f"timed run output differed from probe ({len(raw)} B vs {probe_bytes} B)"
    return True, None


def run_workload(
    wl: WorkloadDef,
    rivals: dict[str, DiscoveredRival],
    exec_weavon: pathlib.Path,
    *,
    runs: int,
    warmup: int,
    timeout: float,
    env: dict[str, str],
    root: pathlib.Path = ROOT,
    progress: Callable[[str], None] | None = None,
) -> dict[str, object]:
    """Execute one workload with interleaved warmup + timed runs and full verification."""
    if progress:
        progress(f"workload: {wl.id}")
    with tempfile.TemporaryDirectory(prefix=f"weavon-rival-{wl.id}-") as tmp_str:
        tmp = pathlib.Path(tmp_str)
        primary_input, input_meta, extra_inputs = _prepare_fixture(wl.id, tmp, root)
        outdir = tmp / "out"
        outdir.mkdir(parents=True, exist_ok=True)
        active, skipped = _build_participant_commands(
            wl,
            rivals,
            exec_weavon,
            primary_input,
            str(input_meta["path"]),
            extra_inputs,
            outdir,
        )

        probe_results: dict[str, dict[str, object]] = {}
        runnable: list[ParticipantCommand] = []
        for cmd in active:
            stdout_file = tmp / f"probe-{cmd.key}.out"
            stderr_file = tmp / f"probe-{cmd.key}.err"
            code, _, err_text = _run_one_sample(cmd, env, stdout_file, stderr_file, max(timeout, 180.0))
            out_path = cmd.output_path if cmd.output_mode == "file" else stdout_file
            raw = out_path.read_bytes() if out_path is not None and out_path.is_file() else b""
            if code != 0 and wl.id != "pdf-extract-scanned":
                detail = sanitize_diagnostic_text(err_text)[:200]
                probe_results[cmd.key] = {
                    "exit_code": code,
                    "error_count": 1,
                    "verified": False,
                    "verification_notes": [f"probe exited with code {code}: {detail}" if detail else f"probe exited with code {code}"],
                    "output_bytes": len(raw),
                    "output_sha256": hashlib.sha256(raw).hexdigest() if raw else None,
                    "quality": {},
                }
                continue
            ver = _verify_workload_output(wl.id, raw, err_text, code, rival_id=cmd.rival_id)
            probe_results[cmd.key] = {
                "exit_code": code,
                "error_count": 0 if ver.ok else 1,
                "verified": ver.ok,
                "verification_notes": [sanitize_diagnostic_text(n) for n in ver.notes],
                "output_bytes": len(raw),
                "output_sha256": hashlib.sha256(raw).hexdigest() if raw else None,
                "quality": ver.quality,
            }
            if ver.ok:
                runnable.append(cmd)

        n_run = len(runnable)
        if n_run > 0:
            for r in range(warmup):
                order = runnable[r % n_run :] + runnable[: r % n_run]
                for cmd in order:
                    _run_one_sample(
                        cmd,
                        env,
                        tmp / f"warm-{cmd.key}.out",
                        tmp / f"warm-{cmd.key}.err",
                        max(timeout, 180.0),
                    )

        wall_ms: dict[str, list[float]] = {cmd.key: [] for cmd in active}
        cpu_ms: dict[str, list[float]] = {cmd.key: [] for cmd in active}
        rss_b: dict[str, list[int]] = {cmd.key: [] for cmd in active}
        run_errors: dict[str, int] = {cmd.key: int(probe_results[cmd.key]["error_count"]) for cmd in active}
        timed_notes: dict[str, list[str]] = {cmd.key: [] for cmd in active}
        timed_mismatch_meta: dict[str, tuple[int, str | None] | None] = {cmd.key: None for cmd in active}
        use_linux_time = bench_suite._use_linux_time_rss()
        rss_method = "gnu-time" if use_linux_time else ("win32-working-set" if os.name == "nt" else "wait4")

        if n_run > 0:
            for r in range(runs):
                order = runnable[r % n_run :] + runnable[: r % n_run]
                for cmd in order:
                    stdout_file = tmp / f"run-{cmd.key}.out"
                    stderr_file = tmp / f"run-{cmd.key}.err"
                    code, sample, err_text = _run_one_sample(cmd, env, stdout_file, stderr_file, timeout)
                    out_path = cmd.output_path if cmd.output_mode == "file" else stdout_file
                    raw = out_path.read_bytes() if out_path is not None and out_path.is_file() else b""
                    if sample is None:
                        run_errors[cmd.key] += 1
                        note = sanitize_diagnostic_text(err_text) or "timed run failed to execute"
                        if note not in timed_notes[cmd.key]:
                            timed_notes[cmd.key].append(note)
                        continue
                    ok_timed, mismatch_note = _verify_timed_sample(
                        wl.id, cmd, raw, err_text, code, probe_results[cmd.key]
                    )
                    if not ok_timed:
                        run_errors[cmd.key] += 1
                        timed_mismatch_meta[cmd.key] = (
                            len(raw),
                            hashlib.sha256(raw).hexdigest() if raw else None,
                        )
                        if mismatch_note and mismatch_note not in timed_notes[cmd.key]:
                            timed_notes[cmd.key].append(mismatch_note)
                        continue
                    wall_ms[cmd.key].append(sample.wall * 1000.0)
                    cpu_ms[cmd.key].append(sample.cpu * 1000.0)
                    if not use_linux_time and sample.maxrss > 0:
                        rss_b[cmd.key].append(sample.maxrss)

            if use_linux_time:
                for r in range(min(runs, 3)):
                    order = runnable[r % n_run :] + runnable[: r % n_run]
                    for cmd in order:
                        try:
                            measured = bench_suite._measure_linux_rss_bytes(cmd.argv, env, timeout)
                        except RuntimeError:
                            measured = None
                        if measured is not None and measured > 0:
                            rss_b[cmd.key].append(measured)

        tools_out: dict[str, dict[str, object]] = {}
        for cmd in active:
            probe = probe_results[cmd.key]
            rival_rec = rivals[cmd.rival_id]
            ver_str = rival_rec.version or "unknown"
            if cmd.key in ("pandoc-typst", "pandoc-tectonic"):
                eng = cmd.key.split("-", 1)[1]
                ver_str = f"{ver_str} + {rivals[eng].version or 'unknown'}"

            notes = list(probe["verification_notes"])
            for note in timed_notes[cmd.key]:
                if note not in notes:
                    notes.append(note)
            mismatch = timed_mismatch_meta[cmd.key]
            reported_bytes = mismatch[0] if mismatch is not None else int(probe["output_bytes"])
            reported_sha = mismatch[1] if mismatch is not None else probe["output_sha256"]
            verified = bool(probe["verified"]) and run_errors[cmd.key] == 0 and len(wall_ms[cmd.key]) == runs

            if wall_ms[cmd.key]:
                rss_samples = rss_b[cmd.key]
                entry_rss_method = rss_method if rss_samples else "unavailable"
                entry = bench_suite.build_tool_metrics(
                    tool=cmd.key,
                    version=ver_str,
                    command=cmd.display_cmd,
                    input_record=dict(input_meta),
                    warmup=warmup,
                    samples_ms=wall_ms[cmd.key],
                    cpu_samples_ms=cpu_ms[cmd.key],
                    peak_memory_samples_bytes=rss_samples,
                    output_bytes=reported_bytes,
                    output_sha256=reported_sha,
                    extra={
                        "rival": cmd.rival_id,
                        "mode": cmd.mode,
                        "exit_code": probe["exit_code"],
                        "error_count": run_errors[cmd.key],
                        "verified": verified,
                        "verification_notes": notes,
                        "quality": probe["quality"],
                        "peak_memory_method": entry_rss_method,
                    },
                )
            else:
                entry = {
                    "tool": cmd.key,
                    "rival": cmd.rival_id,
                    "mode": cmd.mode,
                    "version": ver_str,
                    "command": list(cmd.display_cmd),
                    "input": dict(input_meta),
                    "runs": 0,
                    "warmup": warmup,
                    "samples_ms": [],
                    "median_ms": None,
                    "spread_ms": None,
                    "peak_memory_bytes": None,
                    "peak_memory_mib": None,
                    "peak_memory_max_bytes": None,
                    "peak_memory_samples_bytes": [],
                    "peak_memory_method": "unavailable",
                    "exit_code": probe["exit_code"],
                    "error_count": run_errors[cmd.key],
                    "verified": False,
                    "verification_notes": notes,
                    "output_bytes": reported_bytes,
                    "output_sha256": reported_sha,
                    "quality": probe["quality"],
                }
            tools_out[cmd.key] = entry

        comparisons: dict[str, dict[str, object]] = {}
        primary_weavon = "weavon-native" if "weavon-native" in tools_out else ("weavon-compat" if "weavon-compat" in tools_out else None)
        if primary_weavon is not None:
            for other_key, other_entry in tools_out.items():
                if other_key == primary_weavon:
                    continue
                if other_key == "weavon-compat":
                    comparisons[other_key] = compare_rival_entries(
                        wl.id,
                        tools_out[primary_weavon],
                        other_entry,
                        candidate_key=primary_weavon,
                        baseline_key=other_key,
                        check_output_equal=True,
                    )
                    continue
                comparisons[other_key] = compare_rival_entries(
                    wl.id,
                    tools_out[primary_weavon],
                    other_entry,
                    candidate_key=primary_weavon,
                    baseline_key=other_key,
                    check_output_equal=(wl.id == "md-to-html-1m"),
                    tradeoff_loss=(other_key in wl.tradeoff_rivals),
                )
        if "weavon-compat" in tools_out and "pandoc" in tools_out:
            comparisons["compat-vs-pandoc"] = compare_rival_entries(
                wl.id,
                tools_out["weavon-compat"],
                tools_out["pandoc"],
                candidate_key="weavon-compat",
                baseline_key="pandoc",
                check_output_equal=True,
            )

        return {
            "id": wl.id,
            "category": wl.category,
            "label": wl.label,
            "description": wl.description,
            "interleaved": True,
            "input": input_meta,
            "known_tradeoffs": list(wl.known_tradeoffs),
            "tools": tools_out,
            "skipped_rivals": skipped,
            "comparisons": comparisons,
        }


def summarize_results(record: dict[str, object]) -> dict[str, object]:
    """Compute top-level summary counts directly from recorded rivals and workloads."""
    rivals_map = record["rivals"]
    assert isinstance(rivals_map, dict)
    installed = sorted(k for k, v in rivals_map.items() if v["status"] == "installed")
    absent = sorted(k for k, v in rivals_map.items() if v["status"] != "installed")
    workloads = record["workloads"]
    assert isinstance(workloads, list)

    speed_wins = 0
    speed_losses = 0
    speed_ties = 0
    quality_tradeoffs = 0
    errors = 0
    external_comparisons = 0
    rivals_compared: set[str] = set()
    missing_rss = False
    for wl in workloads:
        for tkey, entry in wl["tools"].items():
            if entry.get("error_count", 0) > 0 or not entry.get("verified", False):
                errors += 1
            if entry.get("runs", 0) > 0 and entry.get("peak_memory_bytes") is None:
                missing_rss = True
        for key, comp in wl["comparisons"].items():
            if key == "weavon-compat":
                continue
            baseline_key = comp.get("baseline")
            if baseline_key not in WEAVON_TOOL_KEYS:
                base_entry = wl["tools"].get(baseline_key)
                if (
                    isinstance(base_entry, dict)
                    and base_entry.get("runs", 0) > 0
                    and base_entry.get("verified", False)
                    and base_entry.get("error_count", 0) == 0
                ):
                    external_comparisons += 1
                    rival_name = base_entry.get("rival") or baseline_key
                    if isinstance(rival_name, str):
                        rivals_compared.add(rival_name)
            sv = comp.get("speed_verdict")
            if sv == "win":
                speed_wins += 1
            elif sv == "loss":
                speed_losses += 1
            elif sv == "tie":
                speed_ties += 1
            if comp.get("quality_verdict") in ("loss", "tradeoff"):
                quality_tradeoffs += 1

    machine = record["machine"]
    settings = record["settings"]
    busy_host = machine.get("busy_host")
    ballpark = settings.get("ballpark")
    ghcrts_unset = settings.get("ghcrts_unset")
    arena_eligible = settings.get("arena_eligible_name")
    publishable = (
        (busy_host is False)
        and (ballpark is False)
        and errors == 0
        and external_comparisons > 0
        and (not missing_rss)
        and (ghcrts_unset is True)
        and (arena_eligible is True)
    )
    return {
        "installed_rivals": installed,
        "absent_rivals": absent,
        "rivals_compared": sorted(rivals_compared),
        "external_comparisons": external_comparisons,
        "workloads_run": len(workloads),
        "speed_wins": speed_wins,
        "speed_losses": speed_losses,
        "speed_ties": speed_ties,
        "quality_tradeoffs": quality_tradeoffs,
        "errors": errors,
        "rss_complete": not missing_rss,
        "busy_host": busy_host is True,
        "publishable": publishable,
    }


def render_markdown(record: dict[str, object]) -> str:
    """Render an honest, sample-derived Markdown comparison report from a JSON record."""
    machine = record["machine"]
    settings = record["settings"]
    summary = record["summary"]
    lines: list[str] = [
        "# Rival benchmark comparison report",
        "",
        f"Measured at `{record['measured_utc']}` on `{record['platform_id']}` "
        f"({machine['cpu_model']}, {machine['core_count']} cores, {machine['os']}).",
        "",
    ]

    if not summary.get("publishable", False):
        reasons = []
        if summary["busy_host"]:
            reasons.append(
                f"host load was elevated (start {machine.get('load_avg_start')}, end {machine.get('load_avg_end')})"
            )
        if settings.get("ballpark"):
            reasons.append(f"short run count ({settings['runs']} < {MIN_RECOMMENDED_RUNS})")
        if summary.get("errors", 0) > 0:
            reasons.append(f"{summary['errors']} tool verification or runtime error(s)")
        if summary.get("external_comparisons", 0) == 0:
            reasons.append("no external rival completed verified runs")
        if summary.get("rss_complete") is False:
            reasons.append("peak RSS telemetry was unavailable")
        if not reasons:
            reasons.append("benchmark environment guards were disabled")
        lines.append(
            f"> Not publishable as final release numbers because {'; '.join(reasons)}."
        )
        lines.append("")

    lines.extend(
        [
            "## Environment and settings",
            "",
            "| Field | Value |",
            "| --- | --- |",
            f"| Machine | {machine['cpu_model']} ({machine['core_count']} cores) |",
            f"| OS | {machine['os']} |",
            f"| Load average (start / end) | `{machine.get('load_avg_start')}` / `{machine.get('load_avg_end')}` |",
            f"| Interleaved runs / warmup | {settings['runs']} / {settings['warmup']} |",
            f"| `GHCRTS` unset | `{settings['ghcrts_unset']}` |",
            f"| Executable name (`arena_eligible`) | `{settings['executable_name']}` (`{settings['arena_eligible_name']}`) |",
            f"| Publishable | `{summary['publishable']}` |",
            "",
            "## Rival discovery",
            "",
            "| Rival | Category | Status | Version or reason |",
            "| --- | --- | --- | --- |",
        ]
    )
    for rec in record["rivals"].values():
        detail = rec["version"] if rec["status"] == "installed" else (rec.get("reason") or "absent")
        lines.append(f"| `{rec['id']}` ({rec['label']}) | {rec['category']} | {rec['status']} | {detail} |")
    lines.append("")

    lines.extend(["## Workload results", ""])
    for wl in record["workloads"]:
        lines.extend(
            [
                f"### {wl['label']} (`{wl['id']}`)",
                "",
                wl["description"],
                "",
                "| Tool | Median (ms) | Range min..max (ms) | Peak RSS (MiB) | Exit / Errors | Verified | Quality |",
                "| --- | ---: | ---: | ---: | ---: | --- | --- |",
            ]
        )
        for tkey, entry in wl["tools"].items():
            med = f"{entry['median_ms']:.2f}" if entry["median_ms"] is not None else "n/a"
            sp = entry.get("spread_ms")
            rng = f"{sp['min']:.2f}..{sp['max']:.2f}" if sp else "n/a"
            rss = f"{entry['peak_memory_mib']:.1f}" if entry.get("peak_memory_mib") is not None else "n/a"
            q_parts = [f"{k}={v}" for k, v in (entry.get("quality") or {}).items()]
            q_str = ", ".join(q_parts) if q_parts else "none"
            lines.append(
                f"| `{tkey}` | {med} | {rng} | {rss} | {entry['exit_code']} / {entry['error_count']} | "
                f"{'yes' if entry['verified'] else 'no'} | {q_str} |"
            )
        lines.append("")
        if wl["comparisons"]:
            lines.extend(
                [
                    "| Comparison | Speedup | RSS ratio | Output equal | Verdict | Notes |",
                    "| --- | ---: | ---: | --- | --- | --- |",
                ]
            )
            for ckey, comp in wl["comparisons"].items():
                sp_str = f"{comp['speedup_median']:.2f}x" if comp["speedup_median"] is not None else "n/a"
                rss_val = comp.get("rss_ratio")
                rss_str = f"{rss_val:.2f}x" if rss_val is not None else "n/a"
                eq_str = "n/a" if comp["output_equal"] is None else ("yes" if comp["output_equal"] else "no")
                note_str = "; ".join(comp["notes"]) if comp["notes"] else "none"
                lines.append(
                    f"| `{comp['candidate']}` vs `{comp['baseline']}` ({ckey}) | {sp_str} | {rss_str} | "
                    f"{eq_str} | {comp['overall_verdict']} | {note_str} |"
                )
            lines.append("")
        if wl["skipped_rivals"]:
            skipped_str = ", ".join(f"`{s['rival']}` ({s['reason']})" for s in wl["skipped_rivals"])
            lines.append(f"Skipped rivals on this host: {skipped_str}.")
            lines.append("")
        if wl["known_tradeoffs"]:
            lines.append("Honest limits and tradeoffs:")
            for note in wl["known_tradeoffs"]:
                lines.append(f"- {note}")
            lines.append("")

    return "\n".join(lines).rstrip() + "\n"


def parse_workload_selection(raw: str | None) -> tuple[WorkloadDef, ...]:
    if raw is None or raw.strip().lower() == "all":
        return WORKLOADS
    chosen = tuple(dict.fromkeys(part.strip() for part in raw.split(",") if part.strip()))
    unknown = set(chosen) - set(WORKLOAD_BY_ID)
    if unknown:
        raise ValueError(f"Unknown workloads: {', '.join(sorted(unknown))}. Valid: {', '.join(WORKLOAD_BY_ID)}")
    return tuple(WORKLOAD_BY_ID[wid] for wid in chosen)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)

    def add_override_flags(p: argparse.ArgumentParser) -> None:
        for spec in RIVALS:
            p.add_argument(f"--{spec.id}", dest=f"override_{spec.id}", help=f"explicit path to {spec.label}")

    p_disc = sub.add_parser("discover", help="discover installed and absent rivals on this host")
    add_override_flags(p_disc)

    p_run = sub.add_parser("run", help="run interleaved rival benchmarks and write JSON (+ optional Markdown)")
    p_run.add_argument("--out", required=True, type=pathlib.Path, help="output JSON path")
    p_run.add_argument("--markdown-out", type=pathlib.Path, help="optional Markdown report output path")
    p_run.add_argument("--workloads", default="all", help="comma-separated workload ids or 'all'")
    p_run.add_argument("--runs", type=int, default=DEFAULT_RUNS, help=f"measured runs per tool (default {DEFAULT_RUNS}, >= {MIN_RECOMMENDED_RUNS})")
    p_run.add_argument("--warmup", type=int, default=DEFAULT_WARMUP, help=f"warmup rounds (default {DEFAULT_WARMUP})")
    p_run.add_argument("--timeout", type=float, default=120.0, help="per-run timeout in seconds")
    p_run.add_argument("--keep-ghcrts", action="store_true", help="keep GHCRTS instead of unsetting it")
    p_run.add_argument("--keep-binary-name", action="store_true", help="do not stage a 'weavon' symlink for renamed binaries")
    p_run.add_argument(
        "--allow-short-runs",
        action="store_true",
        help=f"allow --runs < {MIN_RECOMMENDED_RUNS} for quick smoke checks (marks report non-publishable)",
    )
    add_override_flags(p_run)

    p_render = sub.add_parser("render", help="render a Markdown comparison report from a saved JSON record")
    p_render.add_argument("input", type=pathlib.Path, help="saved rival benchmark JSON file")
    p_render.add_argument("--out", type=pathlib.Path, help="write Markdown to this file instead of stdout")

    args = parser.parse_args(argv)

    if args.command == "render":
        record = json.loads(args.input.read_text(encoding="utf-8"))
        md = render_markdown(record)
        if args.out:
            args.out.parent.mkdir(parents=True, exist_ok=True)
            args.out.write_text(md, encoding="utf-8")
        else:
            sys.stdout.write(md)
        return 0

    overrides = {spec.id: getattr(args, f"override_{spec.id}", None) for spec in RIVALS}
    env = bench_suite.clean_env(keep_ghcrts=getattr(args, "keep_ghcrts", False))
    rivals = discover_all_rivals(overrides, env=env, root=ROOT)

    if args.command == "discover":
        print(json.dumps({k: v.to_record() for k, v in rivals.items()}, indent=2))
        return 0

    if args.runs < 1:
        parser.error("--runs must be >= 1")
    if args.runs < MIN_RECOMMENDED_RUNS and not args.allow_short_runs:
        parser.error(f"--runs must be >= {MIN_RECOMMENDED_RUNS} (or pass --allow-short-runs for a smoke check)")
    if args.warmup < 0:
        parser.error("--warmup must be >= 0")

    try:
        selected = parse_workload_selection(args.workloads)
    except ValueError as err:
        parser.error(str(err))

    weavon_rival = rivals["weavon"]
    if weavon_rival.status != "installed" or weavon_rival.binary_path is None:
        parser.error(f"weavon binary not found ({weavon_rival.reason}); pass --weavon PATH")

    def progress(msg: str) -> None:
        print(f"[rival-bench] {msg}", file=sys.stderr, flush=True)

    platform_id, _, _ = bench_suite.normalized_platform_id()
    machine = bench_suite.collect_machine_info()

    with bench_suite.staged_weavon_binary(
        weavon_rival.binary_path,
        keep_binary_name=args.keep_binary_name,
    ) as (exec_weavon, staging_meta):
        extra_dirs = [
            p.parent
            for p in (exec_weavon, *(r.binary_path for r in rivals.values() if r.binary_path is not None))
        ]
        run_env = bench_suite.clean_env(extra_dirs, keep_ghcrts=args.keep_ghcrts)
        if staging_meta["staged_symlink"]:
            rivals["weavon"] = dataclasses.replace(
                weavon_rival,
                version=_read_version_line([str(exec_weavon), "--version"], run_env),
            )
        workloads_out = [
            run_workload(
                wl,
                rivals,
                exec_weavon,
                runs=args.runs,
                warmup=args.warmup,
                timeout=args.timeout,
                env=run_env,
                root=ROOT,
                progress=progress,
            )
            for wl in selected
        ]

    machine["load_avg_end"] = [round(x, 3) for x in os.getloadavg()] if hasattr(os, "getloadavg") else []
    machine["runner_class"] = "ci" if machine.get("ci_runner") else "desktop"
    machine["busy_host"] = bench_suite.is_busy_host(
        machine.get("load_avg_start", []),
        machine.get("load_avg_end", []),
        int(machine.get("core_count") or 1),
    )

    record: dict[str, object] = {
        "schema_version": SCHEMA_VERSION,
        "kind": RESULT_KIND,
        "measured_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platform_id": platform_id,
        "machine": machine,
        "settings": {
            "runs": args.runs,
            "warmup": args.warmup,
            "interleaved": True,
            "timeout_seconds": args.timeout,
            "ghcrts_unset": not args.keep_ghcrts,
            "executable_name": staging_meta["executable_name"],
            "arena_eligible_name": staging_meta["arena_eligible_name"],
            "staged_symlink": staging_meta["staged_symlink"],
            "workloads": [w.id for w in selected],
            "ballpark": args.runs < MIN_RECOMMENDED_RUNS,
            "command": f"python3 tools/bench/rival_bench.py run --runs {args.runs} --warmup {args.warmup}",
        },
        "rivals": {k: v.to_record() for k, v in rivals.items()},
        "workloads": workloads_out,
    }
    record["summary"] = summarize_results(record)

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
    progress(f"wrote {args.out}")
    if args.markdown_out:
        args.markdown_out.parent.mkdir(parents=True, exist_ok=True)
        args.markdown_out.write_text(render_markdown(record), encoding="utf-8")
        progress(f"wrote {args.markdown_out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
