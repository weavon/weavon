"""Office edit, folder search, and PDF edit verification suites for Weavon."""

from __future__ import annotations

import hashlib
import json
import shutil
import subprocess
import zipfile
from collections.abc import Callable
from pathlib import Path
from typing import Any

from verify_lib import REPO_ROOT, SuiteRecorder, render_pages, run_cmd


CONTRACT_MD = """---
title: Service Contract
---

# Payment

Pay within 30 days.

Keep the signed copy.
"""

DECK_MD = "# Opening\n\nDraft agenda\n\n# Closing\n\nThank you\n"

XLSX_FIXTURE = REPO_ROOT / "conformance" / "fixtures" / "reader-baseline" / "xlsx-inline-cells.xlsx"


def _runner(rec: SuiteRecorder, bin_path: Path) -> Callable[..., subprocess.CompletedProcess[str]]:
    def weavon(*args: str, stdin: str | None = None) -> subprocess.CompletedProcess[str]:
        return run_cmd([str(bin_path), *args], cwd=rec.work_dir, stdin_text=stdin)

    return weavon


def _zip_part(path: Path, part: str) -> str:
    if not path.is_file():
        return ""
    with zipfile.ZipFile(path) as zf:
        return zf.read(part).decode("utf-8") if part in zf.namelist() else ""


def suite_office_edit(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("office-edit", work_dir, evidence_dir)
    bin_path = paths["bin"]
    if not bin_path or not bin_path.is_file():
        rec.check("binary-exists", False, f"Weavon binary missing at {bin_path}")
        return rec.finalize()
    rec.reset_work_dir()
    weavon = _runner(rec, bin_path)
    contract = rec.work_dir / "contract.docx"
    made = weavon("-f", "markdown", "-o", contract.name, stdin=CONTRACT_MD)
    if not rec.check("make-docx-input", made.returncode == 0 and contract.is_file(), f"exit={made.returncode} {made.stderr.strip()}"):
        return rec.finalize()
    source = contract.read_bytes()

    r = weavon(
        "edit", "replace-text", "contract.docx", "--find", "30 days", "--replace", "45 days",
        "--track-changes", "--author", "QA", "-o", "tracked.docx",
    )
    xml = _zip_part(rec.work_dir / "tracked.docx", "word/document.xml")
    accepted = weavon("tracked.docx", "-t", "plain", "--track-changes=accept").stdout
    rejected = weavon("tracked.docx", "-t", "plain", "--track-changes=reject").stdout
    rec.check(
        "docx-tracked-replace",
        r.returncode == 0
        and "<w:del " in xml
        and "<w:ins " in xml
        and 'w:author="QA"' in xml
        and "Pay within 45 days." in accepted
        and "Pay within 30 days." in rejected
        and contract.read_bytes() == source,
        f"exit={r.returncode}, accepted_new={'45 days' in accepted}, rejected_old={'30 days' in rejected}, source_unchanged={contract.read_bytes() == source}",
        command="weavon edit replace-text contract.docx --find '30 days' --replace '45 days' --track-changes --author QA -o tracked.docx",
        evidence=[rec.save_text("tracked-document.xml", xml)],
    )

    r = weavon(
        "edit", "comment", "contract.docx", "--text", "Confirm the period", "--author", "QA",
        "--find", "30 days", "-o", "commented.docx",
    )
    comments = _zip_part(rec.work_dir / "commented.docx", "word/comments.xml")
    anchored = "<w:commentRangeStart " in _zip_part(rec.work_dir / "commented.docx", "word/document.xml")
    rec.check(
        "docx-comment",
        r.returncode == 0 and "Confirm the period" in comments and anchored,
        f"exit={r.returncode}, comment_text={'Confirm the period' in comments}, anchored={anchored}",
        command="weavon edit comment contract.docx --text 'Confirm the period' --author QA --find '30 days' -o commented.docx",
        evidence=[rec.save_text("comments.xml", comments)],
    )

    shutil.copyfile(contract, rec.work_dir / "live.docx")
    live = rec.work_dir / "live.docx"
    digest = hashlib.sha256(source).hexdigest()
    in_place = ["edit", "replace-text", "live.docx", "--find", "30 days", "--replace", "60 days", "--in-place"]
    no_hash = weavon(*in_place)
    kept = live.read_bytes() == source
    edited = weavon(*in_place, "--expect-sha256", digest)
    after = live.read_bytes()
    undo = rec.work_dir / f"live.{digest}.undo"
    undo_ok = undo.is_file() and undo.read_bytes() == source
    text = weavon("read", "live.docx").stdout
    stale = weavon(
        "edit", "replace-text", "live.docx", "--find", "60 days", "--replace", "90 days",
        "--in-place", "--expect-sha256", digest,
    )
    rec.check(
        "in-place-needs-current-hash",
        no_hash.returncode == 6
        and kept
        and edited.returncode == 0
        and "60 days" in text
        and undo_ok
        and stale.returncode == 4
        and live.read_bytes() == after,
        f"no_hash_exit={no_hash.returncode}, edit_exit={edited.returncode}, undo_matches_source={undo_ok}, stale_hash_exit={stale.returncode}, stale_kept_file={live.read_bytes() == after}",
        command="weavon edit replace-text live.docx --find '30 days' --replace '60 days' --in-place --expect-sha256 HASH",
        evidence=[rec.save_text("in-place.txt", f"{no_hash.stderr}\n---\n{text}\n---\n{stale.stderr}")],
    )

    ops = [
        {"op": "replace-text", "find": "30 days", "replace": "9 days"},
        {"op": "replace-text", "find": "absent words", "replace": "x"},
    ]
    r = weavon("edit", "contract.docx", "--ops", "-", "-o", "batch.docx", stdin=json.dumps(ops))
    written = (rec.work_dir / "batch.docx").exists()
    rec.check(
        "failed-batch-writes-no-file",
        r.returncode == 4 and "Operation 2" in r.stderr and not written,
        f"exit={r.returncode}, file_written={written}, stderr={r.stderr.strip()!r}",
        command="weavon edit contract.docx --ops - -o batch.docx",
    )

    shutil.copyfile(XLSX_FIXTURE, rec.work_dir / "stock.xlsx")
    before = weavon("read", "stock.xlsx#Stock/A2:B2")
    r = weavon("edit", "set-cell", "stock.xlsx", "--at", "Stock/B2", "--value", "42", "-o", "stock-new.xlsx")
    cells = weavon("read", "stock-new.xlsx#Stock/A2:B2")
    wrong_sheet = weavon("edit", "set-cell", "stock.xlsx", "--at", "Missing/B2", "--value", "42", "-o", "stock-bad.xlsx")
    rec.check(
        "xlsx-set-cell",
        r.returncode == 0
        and before.stdout.split() == ["Washer", "12"]
        and cells.stdout.split() == ["Washer", "42"]
        and wrong_sheet.returncode == 4
        and not (rec.work_dir / "stock-bad.xlsx").exists(),
        f"exit={r.returncode}, before={before.stdout.split()}, after={cells.stdout.split()}, wrong_sheet_exit={wrong_sheet.returncode}",
        command="weavon edit set-cell stock.xlsx --at Stock/B2 --value 42 -o stock-new.xlsx",
    )

    weavon("-f", "markdown", "-o", "deck.pptx", stdin=DECK_MD)
    r = weavon("edit", "replace-text", "deck.pptx", "--find", "Draft agenda", "--replace", "Final agenda", "--at", "p1", "-o", "deck-text.pptx")
    ri = weavon("edit", "insert-slide", "deck-text.pptx", "--slide", "2", "--title", "Budget", "--body", "Two teams", "-o", "deck-new.pptx")
    slides = [weavon("read", f"deck-new.pptx#p{n}").stdout for n in (1, 2, 3)]
    ok = (
        r.returncode == 0
        and ri.returncode == 0
        and "Final agenda" in slides[0]
        and "Budget" in slides[1]
        and "Two teams" in slides[1]
        and "Closing" in slides[2]
    )
    rec.check(
        "pptx-replace-and-insert-slide",
        ok,
        f"replace_exit={r.returncode}, insert_exit={ri.returncode}, slides={slides}",
        command="weavon edit insert-slide deck-text.pptx --slide 2 --title Budget --body 'Two teams' -o deck-new.pptx",
        evidence=[rec.save_text("deck.txt", "\n---\n".join(slides))],
    )

    return rec.finalize()


def suite_search(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("search", work_dir, evidence_dir)
    bin_path = paths["bin"]
    if not bin_path or not bin_path.is_file():
        rec.check("binary-exists", False, f"Weavon binary missing at {bin_path}")
        return rec.finalize()
    rec.reset_work_dir()
    weavon = _runner(rec, bin_path)
    docs = rec.work_dir / "library"
    docs.mkdir()
    report = docs / "report.md"
    report.write_text("# Report\n\nThe quarterly revenue rose.\n", encoding="utf-8")
    paragraphs = "\n".join(f"Paragraph {n} opens here. It goes on with more words.\n" for n in range(30))
    (docs / "long.md").write_text(f"# Long\n\n{paragraphs}", encoding="utf-8")
    weavon("-f", "markdown", "-o", "library/contract.docx", stdin=CONTRACT_MD)

    hit = weavon("grep", "quarterly revenue", "library", "--json")
    addresses = [h["address"] for h in json.loads(hit.stdout)["hits"]] if hit.returncode == 0 else []
    miss = weavon("grep", "zebra", "library")
    rec.check(
        "grep-reads-files",
        addresses == ["library/report.md#b2"] and miss.returncode == 1 and miss.stdout == "",
        f"exit={hit.returncode}, addresses={addresses}, no_match_exit={miss.returncode}",
        command="weavon grep 'quarterly revenue' library --json",
        evidence=[rec.save_text("grep.json", hit.stdout)],
    )

    no_index = weavon("grep", "30 days", "library", "--index")
    first = weavon("index", "library", "--json")
    indexed = weavon("grep", "30 days", "library", "--index")
    second = weavon("index", "library", "--json")
    report.write_text("# Report\n\nThe annual margin fell after a long winter.\n", encoding="utf-8")
    third = weavon("index", "library", "--json")
    new_words = weavon("grep", "annual margin", "library", "--index")
    old_words = weavon("grep", "quarterly revenue", "library", "--index")
    runs = [json.loads(r.stdout) if r.returncode == 0 else {} for r in (first, second, third)]
    counts = [(s.get("added"), s.get("changed"), s.get("unchanged")) for s in runs]
    rec.check(
        "index-updates-only-changed-files",
        no_index.returncode == 6
        and counts == [(3, 0, 0), (0, 0, 3), (0, 1, 2)]
        and indexed.stdout.startswith("library/contract.docx#b2\t")
        and new_words.stdout.startswith("library/report.md#b2\t")
        and old_words.returncode == 1,
        f"no_index_exit={no_index.returncode}, added_changed_unchanged={counts}, docx_hit={indexed.stdout.strip()!r}, old_words_exit={old_words.returncode}",
        command="weavon index library --json && weavon grep '30 days' library --index",
        evidence=[rec.save_text("index.jsonl", first.stdout + second.stdout + third.stdout)],
    )

    part = weavon("read", "library/contract.docx#b2")
    missing = weavon("read", "library/contract.docx#b99")
    rec.check(
        "read-address-of-grep",
        part.stdout == "Pay within 30 days.\n" and missing.returncode == 6 and missing.stdout == "",
        f"exit={part.returncode}, text={part.stdout.strip()!r}, missing_part_exit={missing.returncode}",
        command="weavon read 'library/contract.docx#b2'",
    )

    short = weavon("read", "library/long.md", "--max-tokens", "60")
    full = weavon("read", "library/long.md")
    rec.check(
        "read-token-limit-names-omitted-parts",
        short.returncode == 0
        and "blocks omitted -> read library/long.md#b" in short.stdout
        and "Paragraph 29" not in short.stdout
        and "Paragraph 29" in full.stdout,
        f"exit={short.returncode}, short_bytes={len(short.stdout)}, full_bytes={len(full.stdout)}",
        command="weavon read library/long.md --max-tokens 60",
        evidence=[rec.save_text("read-limited.txt", short.stdout)],
    )

    return rec.finalize()


def suite_pdf_edit(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("pdf-edit", work_dir, evidence_dir)
    bin_path = paths["bin"]
    if not bin_path or not bin_path.is_file():
        rec.check("binary-exists", False, f"Weavon binary missing at {bin_path}")
        return rec.finalize()
    rec.reset_work_dir()
    weavon = _runner(rec, bin_path)
    made = [
        weavon("-f", "markdown", "-o", "contract.pdf", stdin=CONTRACT_MD),
        weavon("-f", "markdown", "-o", "annex.pdf", stdin="# Annex\n\nSecond file.\n"),
    ]
    if not rec.check("make-pdf-inputs", all(r.returncode == 0 for r in made), f"exits={[r.returncode for r in made]}"):
        return rec.finalize()

    merged = weavon("pdf", "merge", "contract.pdf", "annex.pdf", "-o", "merged.pdf")
    info = weavon("pdf", "info", "merged.pdf")
    swapped = weavon("pdf", "reorder", "merged.pdf", "2,1", "-o", "swapped.pdf")
    first_page = weavon("read", "swapped.pdf#p1").stdout

    def merged_state() -> tuple[int, int, bytes] | None:
        path = rec.work_dir / "merged.pdf"
        if not path.is_file():
            return None
        stat = path.stat()
        return stat.st_ino, stat.st_mtime_ns, path.read_bytes()

    original = merged_state()
    again = weavon("pdf", "merge", "contract.pdf", "annex.pdf", "-o", "merged.pdf")
    retried = merged_state()
    conflict = weavon("pdf", "merge", "annex.pdf", "contract.pdf", "-o", "merged.pdf")
    unchanged = original is not None and original == retried == merged_state()
    rec.check(
        "merge-and-reorder",
        merged.returncode == 0
        and "Pages: 2\n" in info.stdout
        and swapped.returncode == 0
        and "Second file." in first_page
        and "30 days" not in first_page
        and again.returncode == 0
        and conflict.returncode == 4
        and unchanged,
        f"merge_exit={merged.returncode}, reorder_exit={swapped.returncode}, first_page={first_page!r}, "
        f"retry_exit={again.returncode}, conflict_exit={conflict.returncode}, unchanged={unchanged}",
        command="weavon pdf merge contract.pdf annex.pdf -o merged.pdf && weavon pdf reorder merged.pdf 2,1 -o swapped.pdf",
        evidence=[rec.save_text("info.txt", info.stdout)],
    )

    rotated = weavon("pdf", "rotate", "merged.pdf", "90", "--pages", "2", "-o", "rotated.pdf")
    bad_angle = weavon("pdf", "rotate", "merged.pdf", "45", "-o", "bad-angle.pdf")
    pages, pngs, note = render_pages(rec, rec.work_dir / "rotated.pdf", "rotated")
    upright = [page.height > page.width for page in pages]
    rec.check(
        "rotate-one-page",
        rotated.returncode == 0
        and upright == [True, False]
        and bad_angle.returncode == 6
        and not (rec.work_dir / "bad-angle.pdf").exists(),
        f"exit={rotated.returncode}, sizes={[(p.width, p.height) for p in pages]}, bad_angle_exit={bad_angle.returncode} {note}",
        command="weavon pdf rotate merged.pdf 90 --pages 2 -o rotated.pdf",
        evidence=pngs,
    )

    stamped = weavon("pdf", "stamp", "contract.pdf", "--text", "DRAFT", "-o", "stamped.pdf")
    plain, _, _ = render_pages(rec, rec.work_dir / "contract.pdf", "contract")
    marked, pngs, note = render_pages(rec, rec.work_dir / "stamped.pdf", "stamped")
    visible = bool(plain and marked) and plain[0].pixels != marked[0].pixels
    rec.check(
        "stamp-shows-on-page",
        stamped.returncode == 0 and visible,
        f"exit={stamped.returncode}, page_changed={visible} {note}",
        command="weavon pdf stamp contract.pdf --text DRAFT -o stamped.pdf",
        evidence=pngs,
    )

    redacted = weavon("pdf", "redact", "contract.pdf", "--term", "30 days", "-o", "redacted.pdf")
    clean = weavon("pdf", "verify-redaction", "redacted.pdf", "--term", "30 days")
    leak = weavon("pdf", "verify-redaction", "contract.pdf", "--term", "30 days")
    left = weavon("read", "redacted.pdf").stdout
    _, pngs, note = render_pages(rec, rec.work_dir / "redacted.pdf", "redacted")
    rec.check(
        "redact-and-verify",
        redacted.returncode == 0
        and clean.returncode == 0
        and leak.returncode == 4
        and "30 days" not in left
        and "Keep the signed copy." in left
        and bool(pngs),
        f"redact_exit={redacted.returncode}, verify_exit={clean.returncode}, unredacted_verify_exit={leak.returncode} {note}",
        command="weavon pdf redact contract.pdf --term '30 days' -o redacted.pdf && weavon pdf verify-redaction redacted.pdf --term '30 days'",
        evidence=[rec.save_text("verify-redaction.txt", clean.stdout + clean.stderr + leak.stdout + leak.stderr), *pngs],
    )

    preflight = weavon("check", "--preflight", "contract.pdf", "--json", "--overlay", "overlay/")
    overlay = rec.work_dir / "overlay" / "page-1.png"
    (rec.work_dir / "broken.pdf").write_bytes(b"%PDF-1.4 no objects")
    broken = weavon("check", "broken.pdf")
    rec.check(
        "check-preflight",
        preflight.returncode == 0
        and json.loads(preflight.stdout or "null") == []
        and overlay.is_file()
        and broken.returncode == 1,
        f"exit={preflight.returncode}, findings={preflight.stdout.strip()}, overlay={overlay.is_file()}, broken_pdf_exit={broken.returncode}",
        command="weavon check --preflight contract.pdf --json --overlay overlay/",
        evidence=[rec.save_text("check-broken.txt", broken.stdout + broken.stderr)],
    )

    return rec.finalize()
