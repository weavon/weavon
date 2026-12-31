"""CLI, embedded PDF, and DOCX verification suites for Weavon."""

from __future__ import annotations

import json
import re
import zipfile
from pathlib import Path
from typing import Any

from verify_lib import SAMPLE_MD, SAMPLE_MD_V2, SuiteRecorder, render_pages, run_cmd


def suite_cli(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("cli", work_dir, evidence_dir)
    bin_path = paths["bin"]
    if not bin_path or not bin_path.is_file():
        rec.check("binary-exists", False, f"Weavon binary missing at {bin_path}")
        return rec.finalize()

    rec.reset_work_dir()
    sample = rec.work_dir / "sample.md"
    sample.write_text(SAMPLE_MD, encoding="utf-8")

    html_out = rec.work_dir / "sample.html"
    r = run_cmd([str(bin_path), str(sample), "-s", "-o", str(html_out)])
    html_text = html_out.read_text(encoding="utf-8") if html_out.is_file() else ""
    ev = rec.save_text("sample.html", html_text)
    ok = (
        r.returncode == 0
        and "<title>Verification Sample</title>" in html_text
        and "<em>Markdown</em>" in html_text
        and "<math" in html_text
    )
    rec.check(
        "convert-html-standalone",
        ok,
        f"exit={r.returncode}, bytes={len(html_text)}, has_mathml={'<math' in html_text}",
        command=f"{bin_path} sample.md -s -o sample.html",
        evidence=[ev],
    )

    pandoc_link = rec.work_dir / "pandoc"
    if pandoc_link.exists() or pandoc_link.is_symlink():
        pandoc_link.unlink()
    pandoc_link.symlink_to(bin_path)
    pv = run_cmd([str(pandoc_link), "--version"])
    pc = run_cmd([str(pandoc_link), "-f", "markdown", "-t", "html"], stdin_text="*compat*\n")
    help_texts = [run_cmd([str(bin_path), flag]) for flag in ("--help", "--help-all")]
    help_versions = [set(re.findall(r"(?i)\bpandoc (\d+\.\d+)", h.stdout)) for h in help_texts]
    ev_pv = rec.save_text("pandoc-compat.txt", pv.stdout + "\n---\n" + pc.stdout)
    ok = (
        pv.returncode == 0
        and pv.stdout.startswith("pandoc 3.15\n")
        and all(h.returncode == 0 for h in help_texts)
        and help_versions == [set(), {"3.15"}]
        and len(help_texts[0].stdout.splitlines()) == 23
        and max(map(len, help_texts[0].stdout.splitlines())) == 80
        and pc.returncode == 0
        and pc.stdout.strip() == "<p><em>compat</em></p>"
    )
    rec.check(
        "compat-pandoc-argv0",
        ok,
        f"version_first_line={pv.stdout.splitlines()[0] if pv.stdout else ''!r}, help_versions={help_versions}, html={pc.stdout.strip()!r}",
        command="pandoc --version && printf '*compat*\\n' | pandoc -f markdown -t html",
        evidence=[ev_pv],
    )

    lc = run_cmd([str(bin_path), "lint", str(sample), "--diagnostics", "json"])
    lb = run_cmd(
        [str(bin_path), "lint", "--diagnostics", "json", "--fail-on", "warning"],
        stdin_text="# Top\n\n### Skipped\n\n![](missing.png)\n",
    )
    ev_lint = rec.save_text("lint.json", lb.stdout)
    codes: list[str] = []
    try:
        findings = json.loads(lb.stdout)
        codes = [f.get("code", "") for f in findings]
    except Exception:
        codes = []
    ok = lc.returncode == 0 and lb.returncode == 1 and "W001" in codes and "W002" in codes
    rec.check(
        "lint-clean-and-findings",
        ok,
        f"clean_exit={lc.returncode}, bad_exit={lb.returncode}, codes={codes}",
        command="weavon lint --diagnostics json --fail-on warning",
        evidence=[ev_lint],
    )

    skipped = rec.work_dir / "skipped.md"
    skipped.write_text("# Top\n\n### Skipped\n", encoding="utf-8")
    kc = run_cmd([str(bin_path), "check", str(sample), "--checks", "lint,injection", "--fail-on", "any"])
    kb = run_cmd([str(bin_path), "check", str(skipped), "--checks", "lint", "--fail-on", "any", "--format", "json"])
    check_codes = [f["code"] for f in json.loads(kb.stdout)] if kb.stdout.startswith("[") else []
    rec.check(
        "check-clean-and-findings",
        kc.returncode == 0 and kb.returncode == 1 and check_codes == ["W001"],
        f"clean_exit={kc.returncode}, bad_exit={kb.returncode}, codes={check_codes}",
        command="weavon check skipped.md --checks lint --fail-on any --format json",
        evidence=[rec.save_text("check.json", kb.stdout)],
    )

    rf = run_cmd([str(bin_path), "fmt"], stdin_text="#  Title\n\n*   one\n*   two\n")
    ev_fmt = rec.save_text("fmt.md", rf.stdout)
    ok = rf.returncode == 0 and rf.stdout.strip() == "# Title\n\n- one\n- two"
    rec.check(
        "fmt-canonical",
        ok,
        f"exit={rf.returncode}, out={rf.stdout.strip()!r}",
        command="weavon fmt",
        evidence=[ev_fmt],
    )

    ra = run_cmd([str(bin_path), "audit", str(sample), "-t", "plain"])
    ra_never = run_cmd([str(bin_path), "audit", str(sample), "-t", "plain", "--fail-on=never"])
    combined_audit = ra.stdout + ra.stderr
    combined_never = ra_never.stdout + ra_never.stderr
    ev_audit = rec.save_text("audit.txt", combined_audit + "\n--- --fail-on=never ---\n" + combined_never)
    ok = (
        ra.returncode == 1
        and "math-degraded" in combined_audit
        and ra_never.returncode == 0
        and "math-degraded" in combined_never
    )
    rec.check(
        "audit-loss-report",
        ok,
        (
            f"default_exit={ra.returncode}, never_exit={ra_never.returncode}, "
            f"has_math_degraded={'math-degraded' in combined_audit and 'math-degraded' in combined_never}"
        ),
        command="weavon audit sample.md -t plain && weavon audit sample.md -t plain --fail-on=never",
        evidence=[ev_audit],
    )

    rc = run_cmd([str(bin_path), "chunk", str(sample), "--max-tokens", "64"])
    ev_chunk = rec.save_text("chunks.jsonl", rc.stdout)
    chunk_objs = [json.loads(line) for line in rc.stdout.splitlines() if line.strip()] if rc.returncode == 0 else []
    ok = (
        rc.returncode == 0
        and len(chunk_objs) >= 2
        and chunk_objs[0].get("heading_path") == ["Overview"]
        and chunk_objs[1].get("heading_path") == ["Overview", "Findings"]
    )
    rec.check(
        "chunk-jsonl",
        ok,
        f"exit={rc.returncode}, chunks={len(chunk_objs)}",
        command="weavon chunk sample.md --max-tokens 64",
        evidence=[ev_chunk],
    )

    rext = run_cmd([str(bin_path), "extract", str(html_out), "--clean"])
    ev_ext = rec.save_text("extract.md", rext.stdout)
    ok = rext.returncode == 0 and "Verification Sample" in rext.stdout and "98.50%" in rext.stdout
    rec.check(
        "extract-html",
        ok,
        f"exit={rext.returncode}, bytes={len(rext.stdout)}",
        command="weavon extract sample.html --clean",
        evidence=[ev_ext],
    )

    redacted_path = rec.work_dir / "redacted.md"
    rdry = run_cmd([str(bin_path), "redact", str(sample), "--dry-run", "--report", "json"])
    redact = [str(bin_path), "redact", str(sample), "-o", str(redacted_path), "--verify"]
    rred = run_cmd(redact)
    redacted = redacted_path.read_bytes() if redacted_path.is_file() else b""
    redacted_text = redacted.decode("utf-8")
    retry = run_cmd(redact)
    preserved = redacted_path.is_file() and redacted_path.read_bytes() == redacted
    ev_red = rec.save_text("redacted.md", rdry.stdout + "\n---\n" + rred.stdout + rred.stderr + "\n---\n" + redacted_text)
    dry_counts = json.loads(rdry.stdout).get("counts", {}) if rdry.returncode == 0 and rdry.stdout.strip() else {}
    ok = (
        rdry.returncode == 0
        and dry_counts.get("email") == 1
        and rred.returncode == 0
        and retry.returncode == 4
        and preserved
        and "alice@example.com" not in redacted_text
        and "REDACTED" in redacted_text
    )
    rec.check(
        "redact-dry-run-and-verify",
        ok,
        f"dry_counts={dry_counts}, verify_exit={rred.returncode}, retry_exit={retry.returncode}, preserved={preserved}, email_removed={'alice@example.com' not in redacted_text}",
        command="weavon redact sample.md -o redacted.md --verify",
        evidence=[ev_red],
    )

    proj_dir = rec.work_dir / "book-proj"
    proj_out = rec.work_dir / "book-out"
    state = rec.work_dir / "trust-state"
    trust_env = {"XDG_STATE_HOME": str(state), "LOCALAPPDATA": str(state)}
    ri = run_cmd(
        [str(bin_path), "init", "--template", "book", "--dir", str(proj_dir), "--force"],
        env=trust_env,
    )
    rb = run_cmd(
        [str(bin_path), "build", "--target", "html,pdf,docx", "--output-dir", str(proj_out)],
        cwd=proj_dir,
        env=trust_env,
    )
    ev_build = rec.save_text("build-book.txt", ri.stdout + "\n---\n" + rb.stdout + rb.stderr)
    ok = (
        ri.returncode == 0
        and rb.returncode == 0
        and (proj_out / "index.html").is_file()
        and (proj_out / "book.pdf").is_file()
        and (proj_out / "book.docx").is_file()
    )
    rec.check(
        "init-and-build-book",
        ok,
        f"init_exit={ri.returncode}, build_exit={rb.returncode}, outputs={[p.name for p in sorted(proj_out.iterdir())] if proj_out.is_dir() else []}",
        command="weavon init --template book && weavon build --target html,pdf,docx",
        evidence=[ev_build],
    )

    tpl = rec.work_dir / "letter.md"
    tpl.write_text("# Hello {{name}}\n\nTier: {{tier}}\n", encoding="utf-8")
    csv_file = rec.work_dir / "rows.csv"
    csv_file.write_text("name,tier\nAda,Pro\nGrace,Team\n", encoding="utf-8")
    merge_out = rec.work_dir / "merge-out"
    rm = run_cmd([
        str(bin_path),
        "merge",
        str(tpl),
        "--data",
        str(csv_file),
        "--output-dir",
        str(merge_out),
        "--filename",
        "{{name}}.html",
        "--json",
    ])
    ev_merge = rec.save_text("merge.json", rm.stdout + rm.stderr)
    ada_html = (merge_out / "Ada.html").read_text(encoding="utf-8") if (merge_out / "Ada.html").is_file() else ""
    ok = rm.returncode == 0 and (merge_out / "Grace.html").is_file() and "Hello Ada" in ada_html
    rec.check(
        "merge-csv-batch",
        ok,
        f"exit={rm.returncode}, files={[p.name for p in sorted(merge_out.iterdir())] if merge_out.is_dir() else []}",
        command="weavon merge letter.md --data rows.csv --output-dir merge-out --filename '{{name}}.html' --json",
        evidence=[ev_merge],
    )

    return rec.finalize()


def suite_pdf(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("pdf", work_dir, evidence_dir)
    bin_path = paths["bin"]
    if not bin_path or not bin_path.is_file():
        rec.check("binary-exists", False, f"Weavon binary missing at {bin_path}")
        return rec.finalize()

    sample = rec.work_dir / "sample.md"
    sample.write_text(SAMPLE_MD, encoding="utf-8")

    pdf_basic = rec.work_dir / "basic.pdf"
    r1 = run_cmd([str(bin_path), str(sample), "-o", str(pdf_basic)])
    raw1 = pdf_basic.read_bytes() if pdf_basic.is_file() else b""
    ev1 = rec.save_bytes("basic.pdf", raw1) if raw1 else ""
    ok = r1.returncode == 0 and raw1.startswith(b"%PDF-1.7") and b"%%EOF" in raw1[-64:]
    rec.check(
        "embedded-pdf-default",
        ok,
        f"exit={r1.returncode}, bytes={len(raw1)}, header={raw1[:8]!r}",
        command="weavon sample.md -o basic.pdf",
        evidence=[ev1] if ev1 else [],
    )

    pdf_a2u = rec.work_dir / "report-a2u.pdf"
    r2 = run_cmd([
        str(bin_path),
        str(sample),
        "--pdf-preset=report",
        "--pdf-standard=pdfa-2u",
        "--pdf-check=pdfa-2u",
        "-o",
        str(pdf_a2u),
    ])
    raw2 = pdf_a2u.read_bytes() if pdf_a2u.is_file() else b""
    ev2 = rec.save_text("pdfa-2u-check.txt", r2.stdout + r2.stderr)
    ok = r2.returncode == 0 and raw2.startswith(b"%PDF-1.7") and "PASS" in (r2.stdout + r2.stderr)
    rec.check(
        "embedded-pdf-a2u-check",
        ok,
        f"exit={r2.returncode}, bytes={len(raw2)}, pass_reported={'PASS' in (r2.stdout + r2.stderr)}",
        command="weavon sample.md --pdf-preset=report --pdf-standard=pdfa-2u --pdf-check=pdfa-2u -o report-a2u.pdf",
        evidence=[ev2],
    )

    pdf_ua1 = rec.work_dir / "stamped-ua1.pdf"
    r3 = run_cmd([
        str(bin_path),
        str(sample),
        "--pdf-watermark=DRAFT",
        "--pdf-bates=EX-0001",
        "--pdf-standard=pdfua-1",
        "--pdf-check=pdfua-1",
        "-o",
        str(pdf_ua1),
    ])
    raw3 = pdf_ua1.read_bytes() if pdf_ua1.is_file() else b""
    ev3 = rec.save_text("pdfua-1-check.txt", r3.stdout + r3.stderr)
    ok = (
        r3.returncode == 0
        and raw3.startswith(b"%PDF-1.7")
        and "PDF compliance check (pdfua-1): PASS" in (r3.stdout + r3.stderr)
    )
    rec.check(
        "embedded-pdf-ua1-watermark-bates",
        ok,
        f"exit={r3.returncode}, bytes={len(raw3)}",
        command="weavon sample.md --pdf-watermark=DRAFT --pdf-bates=EX-0001 --pdf-standard=pdfua-1 --pdf-check=pdfua-1 -o stamped-ua1.pdf",
        evidence=[ev3],
    )

    for name, pdf in (("basic", pdf_basic), ("stamped-ua1", pdf_ua1)):
        pages, pngs, note = render_pages(rec, pdf, name)
        ink = [sum(value < 128 for value in page.pixels) for page in pages]
        rec.check(
            f"render-{name}",
            bool(pngs) and all(ink),
            f"pages={len(pages)}, dark_pixels={ink} {note}",
            command=f"pdftoppm -r 100 -png {pdf.name} {name}",
            evidence=pngs,
        )

    pdf_compat = rec.work_dir / "compat.pdf"
    r4 = run_cmd(
        [str(bin_path), "--compat=pandoc", str(sample), "-o", str(pdf_compat)],
        env={"PATH": "/usr/bin:/bin"},
    )
    ev4 = rec.save_text("compat-pdf.txt", f"exit={r4.returncode}\n{r4.stdout}\n{r4.stderr}")
    ok = r4.returncode == 47 and "pdflatex" in (r4.stderr + r4.stdout) and not pdf_compat.exists()
    rec.check(
        "compat-mode-requires-external-pdf-engine",
        ok,
        f"exit={r4.returncode}, stderr={r4.stderr.strip()!r}",
        command="PATH=/usr/bin:/bin weavon --compat=pandoc sample.md -o compat.pdf",
        evidence=[ev4],
    )

    return rec.finalize()


def suite_docx(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("docx", work_dir, evidence_dir)
    bin_path = paths["bin"]
    if not bin_path or not bin_path.is_file():
        rec.check("binary-exists", False, f"Weavon binary missing at {bin_path}")
        return rec.finalize()

    v1_md = rec.work_dir / "v1.md"
    v2_md = rec.work_dir / "v2.md"
    v1_md.write_text(SAMPLE_MD, encoding="utf-8")
    v2_md.write_text(SAMPLE_MD_V2, encoding="utf-8")
    v1_docx = rec.work_dir / "v1.docx"
    v2_docx = rec.work_dir / "v2.docx"

    r1 = run_cmd([str(bin_path), str(v1_md), "-o", str(v1_docx)])
    r2 = run_cmd([str(bin_path), str(v2_md), "-o", str(v2_docx)])
    has_doc_xml = False
    entries: list[str] = []
    if v1_docx.is_file():
        with zipfile.ZipFile(v1_docx) as zf:
            entries = zf.namelist()
            has_doc_xml = "word/document.xml" in entries
    ok = r1.returncode == 0 and r2.returncode == 0 and has_doc_xml
    rec.check(
        "generate-docx-package",
        ok,
        f"exit1={r1.returncode}, exit2={r2.returncode}, entries={len(entries)}, has_document_xml={has_doc_xml}",
        command="weavon v1.md -o v1.docx",
    )

    rt = run_cmd([str(bin_path), str(v1_docx), "-t", "markdown"])
    ev_rt = rec.save_text("roundtrip.md", rt.stdout)
    ok = rt.returncode == 0 and "Overview" in rt.stdout and "98.50%" in rt.stdout and "alice@example.com" in rt.stdout
    rec.check(
        "docx-to-markdown-roundtrip",
        ok,
        f"exit={rt.returncode}, bytes={len(rt.stdout)}",
        command="weavon v1.docx -t markdown",
        evidence=[ev_rt],
    )

    redline = rec.work_dir / "redline.docx"
    rd = run_cmd([str(bin_path), "diff", str(v1_docx), str(v2_docx), "--author", "QA", "-o", str(redline)])
    doc_xml = ""
    if redline.is_file():
        with zipfile.ZipFile(redline) as zf:
            doc_xml = zf.read("word/document.xml").decode("utf-8", errors="replace")
    ev_xml = rec.save_text("redline-document.xml", doc_xml)
    acc = run_cmd([str(bin_path), str(redline), "--track-changes=accept", "-t", "plain"])
    rej = run_cmd([str(bin_path), str(redline), "--track-changes=reject", "-t", "plain"])
    accept_ok = "99.99%" in acc.stdout
    reject_ok = "98.50%" in rej.stdout
    ok = (
        rd.returncode == 0
        and "<w:ins" in doc_xml
        and "<w:del" in doc_xml
        and acc.returncode == 0
        and accept_ok
        and rej.returncode == 0
        and reject_ok
    )
    rec.check(
        "docx-semantic-redline",
        ok,
        f"exit={rd.returncode}, has_ins={'<w:ins' in doc_xml}, has_del={'<w:del' in doc_xml}, accept_ok={accept_ok}, reject_ok={reject_ok}",
        command="weavon diff v1.docx v2.docx --author QA -o redline.docx",
        evidence=[ev_xml],
    )

    rcm = run_cmd([str(bin_path), "diff", str(v1_md), str(v2_md), "-t", "criticmarkup"])
    ev_cm = rec.save_text("diff.criticmarkup.md", rcm.stdout)
    ok = rcm.returncode == 0 and "{~~98.50%~>99.99%~~}" in rcm.stdout
    rec.check(
        "criticmarkup-diff",
        ok,
        f"exit={rcm.returncode}, has_substitution={'{~~98.50%~>99.99%~~}' in rcm.stdout}",
        command="weavon diff v1.md v2.md -t criticmarkup",
        evidence=[ev_cm],
    )

    return rec.finalize()
