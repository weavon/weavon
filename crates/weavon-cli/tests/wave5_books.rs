//! End-to-end integration tests for Wave 5C:
//! - Live data tables in `x_include` (`.csv`, `.tsv`, `.xlsx`, `.json`)
//! - Multi-target `weavon.yaml` book builds (`pdf`, `epub`, `docx`, `html` + `search.json`)
//! - `BatchCache` compiled template reuse
//! - `weavon init --template paper|resume|book|slides|invoice|report`
//! - <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> compat isolation for `build`, `init`, and `x_include`

#![allow(
    clippy::expect_used,
    reason = "integration test failures stop on unexpected I/O or process errors"
)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use weavon::ast::Block;
use weavon::cache::BatchCache;
use weavon::include::{IncludeOptions, expand_includes};
use weavon::{CompatMode, Context, PureHost, ReaderOptions, default_extensions, formats};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-wave5-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("clean old work dir");
        }
        std::fs::create_dir_all(dir.join(".git")).expect("create work dir");
        Work(dir)
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn write(&self, rel: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(&path, contents).expect("write fixture file");
        path
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

/// The trust folder of a run in `dir`: `.state` in the work folder that
/// holds `dir`, so the `Drop` of the work folder removes it.
fn trust_state(dir: &Path) -> PathBuf {
    let temp = std::env::temp_dir();
    dir.ancestors()
        .find(|folder| folder.parent() == Some(temp.as_path()))
        .unwrap_or(dir)
        .join(".state")
}

fn run_in(dir: &Path, args: &[&str]) -> Run {
    let output = Command::new(WEAVON)
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", dir.join(".home"))
        .env("XDG_STATE_HOME", trust_state(dir))
        .env("LOCALAPPDATA", trust_state(dir))
        .output()
        .expect("run weavon binary");
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn build_minimal_xlsx() -> Vec<u8> {
    const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

    let root_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
    );
    let workbook = format!(
        r#"<workbook xmlns="{S}" xmlns:r="{R}"><sheets><sheet name="Overview" r:id="rId1"/><sheet name="Quarterly" r:id="rId2"/></sheets></workbook>"#
    );
    let wb_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{R}/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#
    );
    let sheet1 = format!(
        r#"<worksheet xmlns="{S}"><sheetData><row><c r="A1" t="inlineStr"><is><t>Key</t></is></c><c r="B1" t="inlineStr"><is><t>Val</t></is></c></row><row><c r="A2" t="inlineStr"><is><t>Status</t></is></c><c r="B2" t="inlineStr"><is><t>OK</t></is></c></row></sheetData></worksheet>"#
    );
    let sheet2 = format!(
        r#"<worksheet xmlns="{S}"><sheetData>
<row><c r="A1" t="inlineStr"><is><t>Region</t></is></c><c r="B1" t="inlineStr"><is><t>Q1</t></is></c><c r="C1" t="inlineStr"><is><t>Q2</t></is></c><c r="D1" t="inlineStr"><is><t>Q3</t></is></c></row>
<row><c r="A2" t="inlineStr"><is><t>North</t></is></c><c r="B2"><v>120</v></c><c r="C2"><v>145</v></c><c r="D2"><v>160</v></c></row>
<row><c r="A3" t="inlineStr"><is><t>South</t></is></c><c r="B3"><v>95</v></c><c r="C3"><v>110</v></c><c r="D3"><v>130</v></c></row>
<row><c r="A4" t="inlineStr"><is><t>West</t></is></c><c r="B4"><v>210</v></c><c r="C4"><v>225</v></c><c r="D4"><v>240</v></c></row>
</sheetData></worksheet>"#
    );
    let mut zip = ArchiveWriter::new();
    for (name, body) in [
        ("_rels/.rels", root_rels),
        ("xl/workbook.xml", workbook),
        ("xl/_rels/workbook.xml.rels", wb_rels),
        ("xl/worksheets/sheet1.xml", sheet1),
        ("xl/worksheets/sheet2.xml", sheet2),
    ] {
        zip.write_deflated(name, body.as_bytes())
            .expect("write zip entry");
    }
    zip.finish().expect("finish xlsx zip")
}

#[test]
fn live_data_table_includes_csv_tsv_xlsx_and_json() {
    let work = Work::new("live-tables");
    work.write(
        "data/people.csv",
        "Name,Role,Score\nAlice,Engineer,98\nBob,Designer,91\nCara,Ops,87\n",
    );
    work.write(
        "data/metrics.tsv",
        "Metric\tValue\nLatency\t14ms\nMemory\t32MB\n",
    );
    work.write("data/sales.xlsx", build_minimal_xlsx());
    work.write(
        "data/api.json",
        r#"{
  "data": {
    "items": [
      {"service": "pdf", "ms": 18, "ok": true},
      {"service": "epub", "ms": 11, "note": "v3"},
      {"service": "docx", "ms": 15}
    ]
  },
  "a/b": {
    "m~n": [
      ["Col1", "Col2"],
      ["X", "10"],
      ["Y", "20"]
    ]
  }
}"#,
    );
    work.write(
        "doc.md",
        "\
# Live Data Report

::: {.include file=\"data/people.csv\" columns=\"Score,Name\" limit=\"2\" caption=\"Top Two\"}
:::

!include data/people.csv header=false columns=1,2 limit=2

{{< include data/metrics.tsv caption=\"System Metrics\" >}}

::: {.include file=\"data/sales.xlsx\" sheet=\"Quarterly\" range=\"A1:C3\" caption=\"Quarterly Sales\"}
:::

::: {.include file=\"data/api.json\" pointer=\"/data/items\" columns=\"service,ms,note\" limit=\"2\" caption=\"API Timings\"}
:::

!include data/api.json pointer=\"/a~1b/m~0n\" header=true
",
    );

    let res = run_in(
        &work.0,
        &["-f", "markdown+x_include", "-t", "html", "doc.md"],
    );
    assert_eq!(res.code, 0, "stderr: {}", res.stderr);
    let html = &res.stdout;

    // CSV checks: reordered columns, limit=2 excludes Cara, caption present.
    assert!(html.contains("<caption>Top Two</caption>"), "{html}");
    assert!(html.contains("<th>Score</th>") && html.contains("<th>Name</th>"));
    assert!(html.contains("<td>98</td>") && html.contains("<td>Alice</td>"));
    assert!(html.contains("<td>Bob</td>"));
    assert!(!html.contains("Cara"), "limit=2 should exclude Cara");

    // TSV check.
    assert!(html.contains("<caption>System Metrics</caption>"), "{html}");
    assert!(html.contains("<td>14ms</td>") && html.contains("<td>32MB</td>"));

    // XLSX check: sheet="Quarterly", range="A1:C3" includes Region/Q1/Q2 + North/South, excludes Q3 & West.
    assert!(
        html.contains("<caption>Quarterly Sales</caption>"),
        "{html}"
    );
    assert!(html.contains("<th>Region</th>") && html.contains("<th>Q2</th>"));
    assert!(html.contains("<td>North</td>") && html.contains("<td>145.0</td>"));
    assert!(html.contains("<td>South</td>") && html.contains("<td>110.0</td>"));
    assert!(!html.contains("West"), "A1:C3 should exclude row 4 West");
    assert!(
        !html.contains("<th>Q3</th>"),
        "A1:C3 should exclude col D Q3"
    );

    // JSON object array + RFC 6901 pointer.
    assert!(html.contains("<caption>API Timings</caption>"), "{html}");
    assert!(html.contains("<th>service</th>") && html.contains("<th>note</th>"));
    assert!(html.contains("<td>pdf</td>") && html.contains("<td>v3</td>"));
    assert!(
        !html.contains("<td>docx</td>"),
        "limit=2 excludes third item"
    );

    // JSON array of arrays + RFC 6901 ~1 and ~0 unescaping.
    assert!(html.contains("<th>Col1</th>") && html.contains("<th>Col2</th>"));
    assert!(html.contains("<td>X</td>") && html.contains("<td>20</td>"));
}

#[test]
fn live_data_includes_enforce_security_jail_and_cell_limit() {
    let work = Work::new("live-security");
    work.write("outside.csv", "Secret,Val\nKey,12345\n");
    work.write("sub/doc.md", "!include ../outside.csv\n");

    let res = run_in(
        &work.0,
        &["-f", "markdown+x_include", "-t", "html", "sub/doc.md"],
    );
    assert_ne!(res.code, 0, "path traversal must fail");
    assert!(
        res.stderr.contains("E_INCLUDE_OUTSIDE_ROOT"),
        "expected E_INCLUDE_OUTSIDE_ROOT, got: {}",
        res.stderr
    );
    assert!(!res.stdout.contains("12345"));

    // Symlink escaping root must also fail with E_INCLUDE_OUTSIDE_ROOT.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(work.path("outside.csv"), work.path("sub/escape.csv"))
            .expect("create symlink");
        work.write("sub/link.md", "!include escape.csv\n");
        let link_res = run_in(
            &work.0,
            &["-f", "markdown+x_include", "-t", "html", "sub/link.md"],
        );
        assert_ne!(link_res.code, 0, "symlink escape must fail");
        assert!(
            link_res.stderr.contains("E_INCLUDE_OUTSIDE_ROOT"),
            "expected E_INCLUDE_OUTSIDE_ROOT for symlink, got: {}",
            link_res.stderr
        );
    }

    // Enforce max_table_cells budget via library Context limits.
    let mut host = PureHost::sandboxed();
    host.files.insert(
        "wide.csv".into(),
        b"A,B,C,D\n1,2,3,4\n5,6,7,8\n9,10,11,12\n".to_vec(),
    );
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    ctx.limits.max_table_cells = 8;
    let reader =
        formats::text_reader_with_mode("markdown", CompatMode::Native).expect("markdown reader");
    let mut ropts = ReaderOptions::default();
    ropts.extensions = default_extensions("markdown");
    let mut doc = reader
        .read(
            &weavon::Sources::from_text("!include wide.csv\n"),
            &ropts,
            &mut ctx,
        )
        .expect("read markdown");
    let err = expand_includes(
        &mut doc,
        &IncludeOptions {
            source_file: Some("main.md".to_owned()),
            ..IncludeOptions::default()
        },
        &mut ctx,
    );
    assert!(err.is_err(), "table exceeding max_table_cells must error");
    assert_eq!(ctx.diagnostics()[0].code, "E_INCLUDE_BUDGET");
}

#[test]
fn batch_cache_reuses_compiled_arc_template_across_threads() {
    let cache = BatchCache::new();
    let src = "<!doctype html><title>$title$</title><main>$body$</main>";
    let first = cache
        .get_or_compile_template_source("book.html", src, 64, &mut |_| {
            Err(weavon::Error::Template("none".into()))
        })
        .expect("compile template");
    assert_eq!(cache.stats().misses, 1);
    assert_eq!(cache.stats().hits, 0);

    let shared: Vec<_> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let cache = Arc::clone(&cache);
                scope.spawn(move || {
                    cache
                        .get_or_compile_template_source("book.html", src, 64, &mut |_| {
                            Err(weavon::Error::Template("none".into()))
                        })
                        .expect("cache hit")
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().expect("thread join"))
            .collect()
    });
    for tpl in &shared {
        assert!(Arc::ptr_eq(&first, tpl), "expected identical Arc<Template>");
    }
    let stats = cache.stats();
    assert_eq!(stats.misses, 1);
    assert_eq!(stats.hits, 4);
}

#[test]
fn init_all_six_templates_and_build_multi_target_book() {
    let work = Work::new("init-templates");
    let expected: &[(&str, &[&str])] = &[
        ("paper", &["weavon.yaml", "paper.md", "refs.bib"]),
        ("resume", &["weavon.yaml", "resume.md"]),
        (
            "book",
            &["weavon.yaml", "ch01.md", "ch02.md", "data/metrics.csv"],
        ),
        ("slides", &["weavon.yaml", "slides.md"]),
        ("invoice", &["weavon.yaml", "invoice.md", "items.csv"]),
        ("report", &["weavon.yaml", "report.md"]),
    ];

    for (name, files) in expected {
        let dir_rel = format!("tpl-{name}");
        let res = run_in(&work.0, &["init", "--template", name, "--dir", &dir_rel]);
        assert_eq!(res.code, 0, "{name}: {}", res.stderr);
        for file in *files {
            assert!(
                work.path(&format!("{dir_rel}/{file}")).is_file(),
                "{name}: missing {file}"
            );
        }

        // Refuses overwrite without --force and leaves existing file intact.
        let marker_path = work.path(&format!("{dir_rel}/weavon.yaml"));
        let original = std::fs::read_to_string(&marker_path).expect("read original yaml");
        std::fs::write(&marker_path, "title: Custom\n").expect("mutate yaml");
        let refused = run_in(&work.0, &["init", "--template", name, "--dir", &dir_rel]);
        assert_eq!(refused.code, 4, "{name}: expected refusal without --force");
        assert_eq!(
            std::fs::read_to_string(&marker_path).expect("read after refusal"),
            "title: Custom\n"
        );

        // Overwrites cleanly with --force.
        let forced = run_in(
            &work.0,
            &["init", "--template", name, "--dir", &dir_rel, "--force"],
        );
        assert_eq!(forced.code, 0, "{name}: {}", forced.stderr);
        assert_eq!(
            std::fs::read_to_string(&marker_path).expect("read after force"),
            original
        );

        let proj_dir = work.path(&dir_rel);
        let built = run_in(&proj_dir, &["build"]);
        assert_eq!(
            built.code, 0,
            "weavon build failed for template '{name}': {}",
            built.stderr
        );
        assert!(
            proj_dir.join("dist/index.html").is_file(),
            "{name}: missing dist/index.html"
        );
    }

    // M8: slides template hides `.notes` in HTML CSS and omits speaker notes from PDF.
    let slides_dir = work.path("tpl-slides");
    let slides_html =
        std::fs::read_to_string(slides_dir.join("dist/index.html")).expect("read slides html");
    assert!(
        slides_html.contains("div.notes { display: none; }"),
        "slides HTML must hide speaker notes via CSS: {slides_html}"
    );
    let slides_pdf_text = run_in(
        &slides_dir,
        &["-s", "-f", "pdf", "-t", "plain", "dist/slides.pdf"],
    );
    assert_eq!(
        slides_pdf_text.code, 0,
        "read slides.pdf: {}",
        slides_pdf_text.stderr
    );
    assert_eq!(
        slides_pdf_text
            .stdout
            .matches("Quarterly Architecture Review")
            .count(),
        1,
        "slides PDF must render title slide once: {}",
        slides_pdf_text.stdout
    );
    assert!(
        slides_pdf_text.stdout.contains("Agenda")
            && slides_pdf_text.stdout.contains("Pipeline Overview"),
        "slides PDF missing slide headings: {}",
        slides_pdf_text.stdout
    );
    assert!(
        !slides_pdf_text.stdout.contains("Welcome everyone")
            && !slides_pdf_text
                .stdout
                .contains("Highlight shared BatchCache"),
        "slides PDF must omit speaker notes: {}",
        slides_pdf_text.stdout
    );

    // L3: report template renders `> [!NOTE]` as a styled callout rather than literal `[!NOTE]`.
    let report_html =
        std::fs::read_to_string(work.path("tpl-report/dist/index.html")).expect("read report html");
    assert!(
        report_html.contains("callout") && !report_html.contains("[!NOTE]"),
        "report HTML must render styled callout instead of literal [!NOTE]: {report_html}"
    );

    // L4: paper template PDF renders math cleanly with zero `?` replacement glyphs.
    let paper_dir = work.path("tpl-paper");
    let paper_pdf_text = run_in(&paper_dir, &["-f", "pdf", "-t", "plain", "dist/paper.pdf"]);
    assert_eq!(
        paper_pdf_text.code, 0,
        "read paper.pdf: {}",
        paper_pdf_text.stderr
    );
    assert!(
        !paper_pdf_text.stdout.contains('?'),
        "paper PDF must not contain `?` replacement glyphs: {}",
        paper_pdf_text.stdout
    );
    assert!(
        paper_pdf_text.stdout.contains("Vance") && paper_pdf_text.stdout.contains("Methodology"),
        "paper PDF missing expected content: {}",
        paper_pdf_text.stdout
    );

    // Deep verification of the multi-target `book` template outputs.
    let book_dir = work.path("tpl-book");
    let pdf_bytes = std::fs::read(book_dir.join("dist/book.pdf")).expect("read book.pdf");
    assert!(
        pdf_bytes.starts_with(b"%PDF-1.7"),
        "book.pdf must be a valid PDF 1.7 file"
    );
    assert!(pdf_bytes.len() > 1000, "book.pdf unexpectedly small");

    let epub_bytes = std::fs::read(book_dir.join("dist/book.epub")).expect("read book.epub");
    let mut epub =
        Archive::open(&epub_bytes, ArchiveLimits::default()).expect("open book.epub zip");
    assert_eq!(
        epub.read("mimetype").expect("read mimetype").as_deref(),
        Some(b"application/epub+zip".as_slice())
    );
    let epub_entries = epub.entry_names().join("\n");
    assert!(
        epub_entries.contains("ch001.xhtml") && epub_entries.contains("ch002.xhtml"),
        "expected multi-chapter EPUB entries, got: {epub_entries}"
    );
    let ch1_xhtml = String::from_utf8(
        epub.read("EPUB/text/ch001.xhtml")
            .expect("read ch1")
            .expect("ch1 present"),
    )
    .expect("utf8 ch1");
    assert!(
        ch1_xhtml.contains("sec:metrics") && ch1_xhtml.contains("tbl:metrics"),
        "cross-chapter references must resolve in EPUB: {ch1_xhtml}"
    );

    let docx_bytes = std::fs::read(book_dir.join("dist/book.docx")).expect("read book.docx");
    let mut docx =
        Archive::open(&docx_bytes, ArchiveLimits::default()).expect("open book.docx zip");
    let doc_xml = String::from_utf8(
        docx.read("word/document.xml")
            .expect("read word/document.xml")
            .expect("document.xml present"),
    )
    .expect("utf8 document.xml");
    assert!(
        doc_xml.contains("Foundations")
            && doc_xml.contains("Benchmarks and Metrics")
            && doc_xml.contains("PDF 1.7"),
        "DOCX must contain assembled chapters and live CSV table"
    );

    let html = std::fs::read_to_string(book_dir.join("dist/index.html")).expect("read index.html");
    assert!(html.contains("<nav id=\"book-toc\""), "missing sidebar TOC");
    assert!(
        html.contains("id=\"chapter-1\"") && html.contains("id=\"chapter-2\""),
        "expected chapter sections"
    );
    assert!(
        html.contains("href=\"#sec:metrics\"")
            && html.contains("href=\"#tbl:metrics\"")
            && html.contains("href=\"#sec:foundations\""),
        "cross-chapter references must resolve in HTML: {html}"
    );
    assert!(
        html.contains("PDF 1.7") && html.contains("EPUB 3"),
        "live CSV metrics table must appear in HTML"
    );
    assert!(html.contains("<svg"), "Mermaid diagram must render to SVG");
    assert!(
        html.contains("search.json") && !html.contains("<script src="),
        "HTML must use self-contained inline search with zero external scripts"
    );
    assert!(
        !html.contains("@sec:metrics") && !html.contains("@tbl:metrics"),
        "no unresolved crossref syntax may remain"
    );

    let search_raw =
        std::fs::read_to_string(book_dir.join("dist/search.json")).expect("read search.json");
    let search_val: serde_json::Value =
        serde_json::from_str(&search_raw).expect("search.json is valid JSON");
    let arr = search_val.as_array().expect("search.json is array");
    assert!(arr.len() >= 2, "expected indexed sections: {search_raw}");
    assert!(
        search_raw.contains("sec:foundations") && search_raw.contains("sec:metrics"),
        "search.json must index chapter anchors: {search_raw}"
    );

    // Verify `--target pdf,html` subsetting builds only requested targets.
    let subset = run_in(
        &book_dir,
        &["build", "--target", "pdf,html", "--output-dir", "subset"],
    );
    assert_eq!(subset.code, 0, "subset build: {}", subset.stderr);
    assert!(book_dir.join("subset/book.pdf").is_file());
    assert!(book_dir.join("subset/index.html").is_file());
    assert!(book_dir.join("subset/search.json").is_file());
    // Verify `paper` rendered citations from refs.bib and `invoice` expanded live items.csv.
    let paper_html =
        std::fs::read_to_string(work.path("tpl-paper/dist/index.html")).expect("read paper html");
    assert!(
        paper_html.contains("Vance") && paper_html.contains("Structured Document Compilers"),
        "paper build must resolve BibTeX citations: {paper_html}"
    );
    let invoice_html = std::fs::read_to_string(work.path("tpl-invoice/dist/index.html"))
        .expect("read invoice html");
    assert!(
        invoice_html.contains("Architecture Design") && invoice_html.contains("$3600"),
        "invoice build must include live items.csv table: {invoice_html}"
    );

    // Verify map-style `targets:` with per-target PDF preset/standard and HTML search.
    let map_work = Work::new("map-targets");
    map_work.write(
        "weavon.yaml",
        "\
title: \"Map Target Book\"
author: \"Test Author\"
output-dir: out
chapters: [a.md, b.md]
number-sections: true
targets:
  pdf:
    preset: book
    standard: \"a-2u,ua-1\"
  html:
    search: true
  epub: {}
  docx: {}
",
    );
    map_work.write(
        "a.md",
        "# Chapter One {#sec:one}\n\nForward ref to @sec:two.\n",
    );
    map_work.write(
        "b.md",
        "# Chapter Two {#sec:two}\n\nBack ref to @sec:one.\n",
    );
    let map_res = run_in(
        &map_work.0,
        &["build", "--config", "weavon.yaml", "--target", "all"],
    );
    assert_eq!(map_res.code, 0, "map targets build: {}", map_res.stderr);
    assert!(map_work.path("out/book.pdf").is_file());
    assert!(map_work.path("out/book.epub").is_file());
    assert!(map_work.path("out/book.docx").is_file());
    assert!(map_work.path("out/index.html").is_file());
    assert!(map_work.path("out/search.json").is_file());
    let map_html = std::fs::read_to_string(map_work.path("out/index.html")).expect("read map html");
    assert!(
        map_html.contains("href=\"#sec:two\"") && map_html.contains("href=\"#sec:one\""),
        "cross-chapter links must resolve in map-target build: {map_html}"
    );
}

#[test]
fn compat_mode_isolates_build_init_and_x_include() {
    let work = Work::new("compat-isolation");
    for sub in ["build", "init"] {
        let res = run_in(&work.0, &["--compat=pandoc-3.14", sub]);
        assert_eq!(res.code, 1, "{sub}: {}", res.stderr);
        assert!(res.stdout.is_empty());
        assert!(
            res.stderr.contains("does not exist"),
            "{sub}: expected file-not-found in compat mode, got: {}",
            res.stderr
        );
    }

    work.write("a.md", "!include b.csv\n");
    work.write("b.csv", "A,B\n1,2\n");
    let res = run_in(
        &work.0,
        &["--compat=pandoc-3.14", "-f", "markdown+x_include", "a.md"],
    );
    assert_ne!(res.code, 0, "x_include must be rejected in compat mode");
    let _ = Block::HorizontalRule;
}

#[test]
fn book_build_enforces_trust_policy_and_canonical_path_containment() {
    let work = Work::new("book-trust-contain");
    work.write("secret.md", "# TOP SECRET\n\nLEAKED_DATA\n");
    work.write("secret.css", "body { background: magenta; }\n");
    work.write(
        "proj/ch1.md",
        "# Chapter One\n\n!include data.csv\n\nCite [@k1].\n",
    );
    work.write("proj/data.csv", "Key,Val\nIncluded,999\n");
    work.write(
        "proj/refs.bib",
        "@book{k1, author={Ada}, title={TrustedBook}, year={2026}}\n",
    );
    work.write("proj/custom.html", "<html>CUSTOM_TPL:$body$</html>");
    work.write("proj/local.css", "body { border: 7px solid green; }\n");
    work.write(
        "proj/weavon.yaml",
        "\
title: Untrusted Book
from: markdown+x_include
output-dir: custom-out
chapters: [ch1.md]
bibliography: refs.bib
citeproc: true
targets:
  html:
    output-file: renamed.html
    template: custom.html
    css: local.css
",
    );

    let proj = work.path("proj");
    let untrusted = run_in(&proj, &["build"]);
    assert_ne!(
        untrusted.code, 0,
        "untrusted build with skipped keys must fail non-zero, stderr: {}",
        untrusted.stderr
    );
    for key in [
        "output-dir",
        "output-file",
        "bibliography",
        "template",
        "css",
    ] {
        assert!(
            untrusted.stderr.contains(&format!("'{key}' needs trust")),
            "expected warning for {key}, got: {}",
            untrusted.stderr
        );
    }
    assert!(
        untrusted.stderr.contains("run 'weavon trust'"),
        "expected a 'weavon trust' hint, got: {}",
        untrusted.stderr
    );
    assert!(
        !proj.join("custom-out").exists(),
        "untrusted output-dir must not be created"
    );
    assert!(
        !proj.join("dist/renamed.html").exists(),
        "untrusted target output-file must not be used"
    );
    assert!(
        !proj.join("dist/index.html").exists(),
        "untrusted build must not write broken partial output"
    );

    let trust = run_in(&proj, &["trust"]);
    assert_eq!(trust.code, 0, "stderr: {}", trust.stderr);
    let trusted = run_in(&proj, &["build"]);
    assert_eq!(trusted.code, 0, "stderr: {}", trusted.stderr);
    let trusted_html = std::fs::read_to_string(proj.join("custom-out/renamed.html"))
        .expect("read custom-out/renamed.html");
    assert!(trusted_html.contains("CUSTOM_TPL:"), "{trusted_html}");
    assert!(trusted_html.contains("999"), "{trusted_html}");
    assert!(trusted_html.contains("TrustedBook"), "{trusted_html}");

    let escape_cases: &[(&str, &str)] = &[
        (
            "chapter-traversal",
            "chapters: [../secret.md]\ntargets: [html]\n",
        ),
        ("chapter-abs", "chapters: [/etc/hosts]\ntargets: [html]\n"),
        (
            "css-traversal",
            "chapters: [ch1.md]\ntargets:\n  html:\n    css: ../secret.css\n",
        ),
        (
            "template-traversal",
            "chapters: [ch1.md]\ntargets:\n  html:\n    template: ../secret.md\n",
        ),
        (
            "output-dir-traversal",
            "output-dir: ../escape-dir\nchapters: [ch1.md]\ntargets: [html]\n",
        ),
        (
            "target-output-file-traversal",
            "output-dir: dist\nchapters: [ch1.md]\ntargets:\n  html:\n    output-file: ../../escape.html\n",
        ),
        (
            "target-output-file-abs",
            "output-dir: dist\nchapters: [ch1.md]\ntargets:\n  html:\n    output-file: /tmp/weavon-escape.html\n",
        ),
    ];

    for (label, yaml) in escape_cases {
        let cfg_name = format!("bad-{label}.yaml");
        work.write(&format!("proj/{cfg_name}"), yaml);
        let res = run_in(&proj, &["build", "--config", &cfg_name]);
        assert_ne!(res.code, 0, "{label} must be rejected");
        assert!(
            !work.path("escape-dir").exists() && !work.path("escape.html").exists(),
            "{label} must not create escaped directories or files"
        );
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(work.path("secret.md"), proj.join("sym-chapter.md"))
            .expect("create chapter symlink");
        work.write(
            "proj/bad-sym-ch.yaml",
            "chapters: [sym-chapter.md]\ntargets: [html]\n",
        );
        let res = run_in(&proj, &["build", "--config", "bad-sym-ch.yaml"]);
        assert_ne!(res.code, 0, "symlink chapter escaping root must fail");

        let outside_dir = work.path("outside-out");
        std::fs::create_dir_all(&outside_dir).expect("create outside dir");
        std::os::unix::fs::symlink(&outside_dir, proj.join("sym-out"))
            .expect("create output-dir symlink");
        work.write(
            "proj/bad-sym-out.yaml",
            "output-dir: sym-out\nchapters: [ch1.md]\ntargets: [html]\n",
        );
        let res = run_in(&proj, &["build", "--config", "bad-sym-out.yaml"]);
        assert_ne!(res.code, 0, "symlink output-dir escaping root must fail");
        assert!(!outside_dir.join("index.html").exists());
    }

    let batch_work = Work::new("legacy-batch-trust");
    batch_work.write("weavon.yaml", "from: markdown+x_include\nto: plain\n");
    batch_work.write("docs/secret.txt", "BATCH_SECRET\n");
    batch_work.write("docs/a.md", "Hello\n\n!include secret.txt\n");

    let batch_untrusted = run_in(&batch_work.0, &["build", "docs", "--output-dir", "out-u"]);
    assert_eq!(
        batch_untrusted.code, 0,
        "stderr: {}",
        batch_untrusted.stderr
    );
    assert!(
        !batch_untrusted.stderr.contains("needs trust"),
        "an include inside the project needs no trust: {}",
        batch_untrusted.stderr
    );
    let out_u = std::fs::read_to_string(batch_work.path("out-u/a.txt")).expect("out-u/a.txt");
    assert!(
        out_u.contains("BATCH_SECRET"),
        "legacy batch without trust expands an include inside the project: {out_u}"
    );

    let batch_trusted = run_in(
        &batch_work.0,
        &[
            "build",
            "docs",
            "--output-dir",
            "out-t",
            "--config",
            "weavon.yaml",
        ],
    );
    assert_eq!(batch_trusted.code, 0, "stderr: {}", batch_trusted.stderr);
    let out_t = std::fs::read_to_string(batch_work.path("out-t/a.txt")).expect("out-t/a.txt");
    assert!(
        out_t.contains("BATCH_SECRET"),
        "legacy batch with --config must expand trusted x_include: {out_t}"
    );
}

#[test]
fn book_build_detects_collisions_unique_search_indices_style_escape_clean_and_yaml_bib() {
    let work = Work::new("book-hardening");
    work.write("a.md", "# Alpha {#sec:a}\n\nCiting [@yamlref].\n");
    work.write("b.md", "# Beta {#sec:b}\n\nRef to @sec:a.\n");
    work.write(
        "refs.yaml",
        "\
references:
  - id: yamlref
    type: article-journal
    author:
      - family: Hopper
        given: Grace
    title: \"Compilers in *Practice*\"
    issued:
      date-parts:
        - [1952]
",
    );

    // 1. M-5C-2: Colliding targets (`html` + `html5` both defaulting to index.html) must fail before building.
    work.write(
        "collide.yaml",
        "chapters: [a.md]\noutput-dir: collide-out\ntargets: [html, html5]\n",
    );
    let col = run_in(&work.0, &["build", "--config", "collide.yaml"]);
    assert_ne!(col.code, 0, "colliding html + html5 must fail");
    assert!(
        col.stderr.contains("colliding outputs"),
        "expected collision diagnostic, got: {}",
        col.stderr
    );
    assert!(
        !work.path("collide-out").exists(),
        "collision check must run before creating output-dir"
    );

    // 2. M-5C-2 + M-5C-3 + M-5C-4: Two HTML targets with distinct output-files, inline CSS
    //    `</style><script>` injection attempt, and CSL YAML bibliography.
    work.write(
        "multi-html.yaml",
        "\
title: Hardened Book
output-dir: dist
chapters: [a.md, b.md]
bibliography: refs.yaml
citeproc: true
targets:
  html:
    output-file: primary.html
    search: true
    css: \"body { color: #111; }</style><script>alert(1)</script></STYLE>\"
  html5:
    output-file: secondary.html
    search: true
",
    );
    // Drop a stale target output AND an unrelated asset in dist/ to test `--clean`.
    work.write("dist/primary.html", "stale-primary");
    work.write("dist/keep-asset.txt", "user-asset");
    let refused = run_in(
        &work.0,
        &["build", "--config", "multi-html.yaml", "--clean"],
    );
    assert_eq!(refused.code, 6, "stderr: {}", refused.stderr);
    assert_eq!(
        std::fs::read_to_string(work.path("dist/primary.html")).expect("keep primary"),
        "stale-primary",
        "--clean without --force must not delete or overwrite untracked files"
    );
    let ok = run_in(
        &work.0,
        &["build", "--config", "multi-html.yaml", "--clean", "--force"],
    );
    assert_eq!(ok.code, 0, "stderr: {}", ok.stderr);
    assert_eq!(
        std::fs::read_to_string(work.path("dist/keep-asset.txt")).expect("keep asset"),
        "user-asset",
        "--clean must not delete unrelated user assets inside dist/"
    );

    let primary = std::fs::read_to_string(work.path("dist/primary.html")).expect("primary.html");
    let secondary =
        std::fs::read_to_string(work.path("dist/secondary.html")).expect("secondary.html");
    assert!(work.path("dist/primary.search.json").is_file());
    assert!(work.path("dist/secondary.search.json").is_file());
    assert!(
        primary.contains("fetch('primary.search.json')"),
        "primary.html must fetch primary.search.json"
    );
    assert!(
        secondary.contains("fetch('secondary.search.json')"),
        "secondary.html must fetch secondary.search.json"
    );
    // M-5C-3: No raw `</style` breakout inside the style block.
    let style_end = primary.find("</style>").expect("closing style tag");
    let style_body = &primary[..style_end];
    assert!(
        style_body.contains("<\\/style><script>") && style_body.contains("<\\/STYLE>"),
        "custom CSS must escape </style case-insensitively: {style_body}"
    );
    // M-5C-4: CSL YAML bibliography resolved cleanly.
    assert!(
        primary.contains("Hopper") && primary.contains("Compilers in <em>Practice</em>"),
        "CSL YAML bibliography must resolve in book build: {primary}"
    );

    // M-5C-3 safety: `--clean` with `output-dir: .` removes only target outputs, never source files.
    work.write(
        "dot-out.yaml",
        "chapters: [a.md]\noutput-dir: .\ntargets: [html]\n",
    );
    work.write("index.html", "stale-index");
    let dot_refused = run_in(&work.0, &["build", "--config", "dot-out.yaml", "--clean"]);
    assert_eq!(dot_refused.code, 6, "stderr: {}", dot_refused.stderr);
    assert_eq!(
        std::fs::read_to_string(work.path("index.html")).expect("protected index"),
        "stale-index",
        "hand-written index.html must survive --clean without --force"
    );
    let dot_res = run_in(
        &work.0,
        &["build", "--config", "dot-out.yaml", "--clean", "--force"],
    );
    assert_eq!(dot_res.code, 0, "stderr: {}", dot_res.stderr);
    assert!(
        work.path("a.md").is_file(),
        "source file must survive --clean"
    );
    assert!(
        work.path("dot-out.yaml").is_file(),
        "config file must survive --clean"
    );
    let rebuilt = std::fs::read_to_string(work.path("index.html")).expect("rebuilt index.html");
    assert!(rebuilt.contains("Alpha"), "{rebuilt}");
}

#[test]
fn cli_handles_utf16_csv_ragged_csv_and_offset_xlsx_coordinates() {
    let work = Work::new("live-edge-cases");

    // L1: UTF-16LE BOM CSV
    let mut utf16 = vec![0xFF, 0xFE];
    for u in "Item,Count\nWidget,42\n".encode_utf16() {
        utf16.extend_from_slice(&u.to_le_bytes());
    }
    work.write("utf16.csv", &utf16);

    // L2: Ragged CSV with extra 4th column
    work.write("ragged.csv", "H1,H2,H3\n1,2,3\n3,4,5,6\n");

    // M-5C-1: XLSX whose only populated cells are C4:C5
    const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let mut zip = ArchiveWriter::new();
    for (name, body) in [
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/workbook.xml",
            format!(
                r#"<workbook xmlns="{S}" xmlns:r="{R}"><sheets><sheet name="OnlyOffset" r:id="rId1"/></sheets></workbook>"#
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!(
                r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/worksheets/sheet1.xml",
            format!(
                r#"<worksheet xmlns="{S}"><sheetData><row r="4"><c r="C4" t="inlineStr"><is><t>OffsetCol</t></is></c></row><row r="5"><c r="C5" t="inlineStr"><is><t>OffsetVal</t></is></c></row></sheetData></worksheet>"#
            ),
        ),
    ] {
        zip.write_deflated(name, body.as_bytes())
            .expect("zip entry");
    }
    work.write("offset.xlsx", zip.finish().expect("finish zip"));

    work.write(
        "doc.md",
        "\
!include utf16.csv

!include ragged.csv

!include offset.xlsx range=C4:C5

!include offset.xlsx range=A1:A2
",
    );
    let res = run_in(
        &work.0,
        &["-f", "markdown+x_include", "-t", "html", "doc.md"],
    );
    assert_eq!(res.code, 0, "stderr: {}", res.stderr);
    assert!(
        res.stdout.contains("<th>Item</th>") && res.stdout.contains("<td>Widget</td>"),
        "UTF-16 CSV must decode cleanly: {}",
        res.stdout
    );
    assert!(
        !res.stdout.contains('\0'),
        "UTF-16 CSV must not emit NUL bytes"
    );
    assert!(
        res.stdout.contains("<td>6</td>"),
        "ragged CSV column 4 must not be dropped: {}",
        res.stdout
    );
    assert!(
        res.stdout.contains("<th>OffsetCol</th>") && res.stdout.contains("<td>OffsetVal</td>"),
        "XLSX C4:C5 must extract C4:C5: {}",
        res.stdout
    );
    assert_eq!(
        res.stdout.matches("<table>").count(),
        3,
        "A1:A2 on C4:C5-only sheet must emit no 4th table: {}",
        res.stdout
    );
}

/// Regression: the HTML target wrote each chapter alone and numbered each
/// chapter "1", while the cross-references said "sec. 2".
#[test]
fn book_html_numbers_chapters_in_sequence() {
    let work = Work::new("book-numbers");
    let init = run_in(&work.0, &["init", "--template", "book", "--dir", "book"]);
    assert_eq!(init.code, 0, "{}", init.stderr);
    let book = work.path("book");
    std::fs::write(
        book.join("ch02.md"),
        "# Metrics {#sec:metrics}\n\nSee @sec:foundations.\n\n## Method {#sec:method}\n\nText.\n",
    )
    .expect("write chapter");
    let built = run_in(&book, &["build"]);
    assert_eq!(built.code, 0, "{}", built.stderr);
    let html = std::fs::read_to_string(book.join("dist/index.html")).expect("read html");
    for marker in [
        r#"<h1 data-number="1" id="sec:foundations">"#,
        r#"<h1 data-number="2" id="sec:metrics">"#,
        r#"<h2 data-number="2.1" id="sec:method">"#,
    ] {
        assert!(html.contains(marker), "missing {marker}: {html}");
    }
    assert!(!html.contains(r#"data-number="1" id="sec:metrics""#));
}

/// Regression for issue 187: with `number-sections: true` the headings of
/// the body had numbers, but the sidebar of the HTML target had none.
#[test]
fn book_html_sidebar_shows_the_section_numbers_of_the_body() {
    let work = Work::new("book-toc-numbers");
    work.write(
        "book/ch00.md",
        "# Preface {#preface .unnumbered}\n\nText.\n\n## Thanks {#thanks -}\n\nText.\n",
    );
    work.write(
        "book/ch01.md",
        "# Foundations {#sec:a}\n\n## Method {#sec:m}\n\n### Detail {#sec:d}\n\n\
         ## Note {#note .unnumbered}\n\nText.\n",
    );
    work.write(
        "book/ch02.md",
        "# Metrics {#sec:b}\n\n## Setup {#sec:s}\n\nText.\n",
    );
    let titles = [
        (1, "preface", None, "Preface"),
        (2, "thanks", None, "Thanks"),
        (1, "sec:a", Some("1"), "Foundations"),
        (2, "sec:m", Some("1.1"), "Method"),
        (3, "sec:d", Some("1.1.1"), "Detail"),
        (2, "note", None, "Note"),
        (1, "sec:b", Some("2"), "Metrics"),
        (2, "sec:s", Some("2.1"), "Setup"),
    ];
    for setting in ["number-sections: true\n", "number-sections: false\n", ""] {
        work.write(
            "book/weavon.yaml",
            format!("title: T\nchapters: [ch00.md, ch01.md, ch02.md]\ntargets: [html]\n{setting}"),
        );
        let built = run_in(&work.path("book"), &["build"]);
        assert_eq!(built.code, 0, "{setting}{}", built.stderr);
        let html = std::fs::read_to_string(work.path("book/dist/index.html")).expect("read html");
        let sidebar = html
            .split_once("<nav id=\"book-toc\"")
            .and_then(|(_, rest)| rest.split_once("</nav>"))
            .map(|(nav, _)| nav)
            .expect("sidebar TOC");
        let items: Vec<&str> = sidebar
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("<li"))
            .collect();
        let numbered = setting.contains("true");
        let expected: Vec<String> = titles
            .iter()
            .map(|(level, id, number, title)| match number.filter(|_| numbered) {
                Some(number) => format!(
                    r##"<li class="lvl-{level}"><a href="#{id}"><span class="toc-section-number">{number}</span> {title}</a></li>"##
                ),
                None => format!(r##"<li class="lvl-{level}"><a href="#{id}">{title}</a></li>"##),
            })
            .collect();
        assert_eq!(items, expected, "{setting}");
        for (level, id, number, _) in titles {
            let body_number = format!(
                r#"<h{level} data-number="{}" id="{id}""#,
                number.unwrap_or("")
            );
            assert_eq!(
                html.contains(&body_number),
                numbered && number.is_some(),
                "{setting}{id}"
            );
        }
        assert!(
            html.contains(
                "nav#book-toc .toc-section-number{color:var(--muted);margin-inline-end:.25rem}"
            ),
            "{setting}"
        );
    }
}

const CUSTOM_SYNTAX_XML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<language name="MyCustomLang" section="Sources" extensions="*.mcl" version="1" kateversion="5.0">
  <highlighting>
    <list name="keywords">
      <item>atomic_magic</item>
    </list>
    <contexts>
      <context name="Normal" attribute="Normal Text" lineEndContext="#stay">
        <keyword attribute="Keyword" context="#stay" String="keywords"/>
      </context>
    </contexts>
    <itemDatas>
      <itemData name="Normal Text" defStyleNum="dsNormal"/>
      <itemData name="Keyword" defStyleNum="dsKeyword"/>
    </itemDatas>
  </highlighting>
</language>
"##;

#[test]
fn book_build_supports_custom_syntax_definitions_and_html_columns_highlighting_css() {
    let work = Work::new("book-syntax-columns");
    work.write("syntax/mycustom.xml", CUSTOM_SYNTAX_XML);
    work.write(
        "weavon.yaml",
        "\
title: Concurrency Book
chapters:
  - ch01.md
syntax-definitions:
  - syntax/mycustom.xml
targets:
  html: {}
  pdf:
    preset: book
",
    );
    work.write(
        "ch01.md",
        "\
# Side by Side

::: {.columns}
::: {.column width=\"50%\"}
```mycustomlang
atomic_magic x = 1;
```
:::
::: {.column width=\"50%\"}
```c
int y = 2;
```
:::
:::
",
    );

    let built = run_in(&work.0, &["build", "--config", "weavon.yaml"]);
    assert_eq!(built.code, 0, "stderr: {}", built.stderr);

    let html = std::fs::read_to_string(work.path("dist/index.html")).expect("read index.html");
    // Custom syntax definition highlighted `atomic_magic` as a keyword token (`<span class="kw">`).
    assert!(
        html.contains(r#"<span class="kw">atomic_magic</span>"#),
        "custom syntax-definitions must highlight custom language in HTML book: {html}"
    );
    // Built-in syntax highlighting CSS must be emitted in the default book HTML stylesheet.
    assert!(
        html.contains("code span.kw") && html.contains("pre > code.sourceCode"),
        "default HTML book must include syntax-highlighting CSS: {html}"
    );
    // Flexbox `.columns` / `.column` CSS must be emitted for side-by-side layouts.
    assert!(
        html.contains(".columns{display:flex") && html.contains(".column{flex:1 1 0;min-width:0}"),
        "default HTML book must include .columns/.column flexbox CSS: {html}"
    );
    // Embedded PDF target must also build cleanly with custom syntax-definitions.
    let pdf = std::fs::read(work.path("dist/ch01.pdf")).expect("read ch01.pdf");
    assert!(pdf.starts_with(b"%PDF-"), "expected valid PDF output");

    // Verify custom HTML template receives `$highlighting-css$` and per-target `syntax_definitions` works.
    work.write(
        "custom.html",
        "<!DOCTYPE html><html><head><style>$highlighting-css$</style></head><body>$body$</body></html>",
    );
    work.write(
        "weavon-target.yaml",
        "\
title: Per Target Syntax
chapters:
  - ch01.md
targets:
  html:
    template: custom.html
    syntax_definitions: [syntax/mycustom.xml]
",
    );
    let custom_built = run_in(
        &work.0,
        &[
            "build",
            "--config",
            "weavon-target.yaml",
            "--output-dir",
            "dist-custom",
        ],
    );
    assert_eq!(custom_built.code, 0, "stderr: {}", custom_built.stderr);
    let custom_html = std::fs::read_to_string(work.path("dist-custom/index.html"))
        .expect("read dist-custom/index.html");
    assert!(
        custom_html.contains(r#"<span class="kw">atomic_magic</span>"#),
        "per-target syntax_definitions must highlight custom language: {custom_html}"
    );
    assert!(
        custom_html.contains("code span.kw"),
        "custom book HTML template must receive $highlighting-css$: {custom_html}"
    );
}

#[test]
fn lint_resolves_cross_chapter_targets_in_multi_file_and_book_projects() {
    // 1. Standalone file with broken @sec:missing MUST still report W008.
    let standalone = Work::new("lint-standalone");
    standalone.write(
        "solo.md",
        "# Solo\n\nSee @sec:missing and [bad](#missing).\n",
    );
    let res = run_in(&standalone.0, &["lint", "solo.md"]);
    assert_eq!(res.code, 1, "expected lint failure, stdout: {}", res.stdout);
    assert!(
        res.stdout.contains("W008") && res.stdout.contains("@sec:missing"),
        "standalone broken @sec:missing must emit W008: {}",
        res.stdout
    );
    assert!(
        res.stdout.contains("W005") && res.stdout.contains("#missing"),
        "standalone broken #missing must emit W005: {}",
        res.stdout
    );

    // 2. Multi-file `weavon lint ch1.md ch2.md` resolves cross-file targets cleanly.
    let multi = Work::new("lint-multi");
    multi.write(
        "ch1.md",
        "# Chapter 1\n\nSee @sec:intro, @tbl:perf, @eq:rate, and [overview](#overview).\n",
    );
    multi.write(
        "ch2.md",
        "\
# Introduction {#sec:intro}

## Overview

| Metric | Value |
| ------ | ----- |
| Speed  | Fast  |

: Performance {#tbl:perf}

$$R = n / t$$ {#eq:rate}
",
    );
    let multi_res = run_in(&multi.0, &["lint", "ch1.md", "ch2.md"]);
    assert_eq!(
        multi_res.code, 0,
        "multi-file cross-references must pass cleanly, stdout: {}, stderr: {}",
        multi_res.stdout, multi_res.stderr
    );
    assert!(
        multi_res.stdout.trim().is_empty(),
        "expected zero diagnostics: {}",
        multi_res.stdout
    );

    // 3. Single chapter inside a `weavon.yaml` book project resolves sibling chapter targets
    //    while still flagging genuinely nonexistent targets.
    let book = Work::new("lint-book");
    book.write(
        "weavon.yaml",
        "\
title: Concurrency Primer
chapters:
  - ch1.md
  - ch2.md
targets:
  html: {}
",
    );
    book.write(
        "ch1.md",
        "# Chapter 1\n\nSee @sec:intro and [overview](#overview).\n",
    );
    book.write(
        "ch2.md",
        "# Introduction {#sec:intro}\n\n## Overview\n\nBody text.\n",
    );
    let clean_book = run_in(&book.0, &["lint", "ch1.md"]);
    assert_eq!(
        clean_book.code, 0,
        "single chapter in book project must resolve sibling targets, stdout: {}, stderr: {}",
        clean_book.stdout, clean_book.stderr
    );

    // Adding a genuinely nonexistent reference must STILL be flagged.
    book.write(
        "ch1.md",
        "# Chapter 1\n\nSee @sec:intro, [overview](#overview), and @sec:nonexistent.\n",
    );
    let broken_book = run_in(&book.0, &["lint", "ch1.md"]);
    assert_eq!(
        broken_book.code, 1,
        "nonexistent @sec:nonexistent must fail lint: {}",
        broken_book.stdout
    );
    assert!(
        broken_book.stdout.contains("W008")
            && broken_book.stdout.contains("@sec:nonexistent")
            && !broken_book.stdout.contains("W005")
            && broken_book.stdout.matches("warning[").count() == 1,
        "must flag only @sec:nonexistent: {}",
        broken_book.stdout
    );

    // `--no-config` disables book-chapter discovery so sibling @sec:intro is flagged again.
    let no_cfg = run_in(&book.0, &["lint", "--no-config", "ch1.md"]);
    assert_eq!(no_cfg.code, 1);
    assert!(
        no_cfg.stdout.contains("@sec:intro") && no_cfg.stdout.contains("#overview"),
        "--no-config must disable sibling chapter lookup: {}",
        no_cfg.stdout
    );
}

#[test]
fn lint_gives_sibling_chapter_targets_only_to_a_chapter_of_the_book() {
    let book = Work::new("lint-book-scope");
    book.write("weavon.yaml", "chapters:\n  - a.md\n  - b.md\n");
    book.write("a.md", "# A\n\nSee [B](#other).\n");
    book.write("b.md", "# Other\n\nBody text.\n");
    book.write("unrelated.md", "# Unrelated\n\nSee [B](#other).\n");

    let chapter = run_in(&book.0, &["lint", "a.md"]);
    assert_eq!(
        chapter.code, 0,
        "a chapter resolves #other from b.md, stdout: {}, stderr: {}",
        chapter.stdout, chapter.stderr
    );

    let unrelated = run_in(&book.0, &["lint", "unrelated.md"]);
    assert_eq!(
        unrelated.code, 1,
        "a file outside the chapter list gets no sibling targets: {}",
        unrelated.stdout
    );
    assert!(
        unrelated.stdout.contains("W005") && unrelated.stdout.contains("#other"),
        "unrelated.md must report W005 for #other: {}",
        unrelated.stdout
    );
}

#[test]
fn lint_scans_4096_sibling_chapters_and_reports_the_rest() {
    let book = Work::new("lint-large-book");
    let config = |last: usize| {
        let mut yaml = String::from("title: Large\nchapters:\n  - ch0.md\n");
        for n in 1..=last {
            yaml.push_str(&format!("  - ch{n}.md\n"));
        }
        yaml
    };
    for n in 1..=4097 {
        book.write(
            &format!("ch{n}.md"),
            format!("# Chapter {n} {{#sec:c{n}}}\n"),
        );
    }

    book.write("weavon.yaml", config(300));
    book.write("ch0.md", "# Start\n\nSee @sec:c257.\n");
    let clean = run_in(&book.0, &["lint", "ch0.md"]);
    assert_eq!(
        (clean.code, clean.stdout.as_str()),
        (0, ""),
        "chapter 257 must resolve, stderr: {}",
        clean.stderr
    );

    book.write("weavon.yaml", config(4097));
    book.write(
        "ch0.md",
        "# Start\n\nSee @sec:c257, @sec:c4096 and @sec:c4097.\n",
    );
    let bound = run_in(&book.0, &["lint", "--diagnostics", "json", "ch0.md"]);
    assert_eq!(bound.code, 1, "stdout: {}", bound.stdout);
    let findings: serde_json::Value =
        serde_json::from_str(&bound.stdout).expect("lint JSON output is valid");
    let codes: Vec<(&str, &str)> = findings
        .as_array()
        .expect("lint JSON output is an array")
        .iter()
        .map(|finding| {
            (
                finding["code"].as_str().unwrap_or_default(),
                finding["message"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(codes.len(), 2, "{codes:?}");
    assert_eq!(codes[0].0, "W008");
    assert!(codes[0].1.contains("@sec:c4097"), "{codes:?}");
    assert_eq!(codes[1].0, "I_BOOK_SCAN");
    assert!(
        codes[1].1.starts_with("1 book chapter was not scanned"),
        "{codes:?}"
    );
    assert!(
        findings[1]["help"]
            .as_str()
            .is_some_and(|help| help.contains("ch4097.md")),
        "{findings}"
    );
}

#[test]
fn lint_reads_no_file_outside_the_project_through_a_sibling_chapter() {
    let outside = Work::new("lint-outside");
    let secret = outside.write("secret.tex", "\\section{Leak}\\label{leak}\n");
    let book = Work::new("lint-sibling-input");
    book.write(
        "weavon.yaml",
        "title: Book\nchapters:\n  - ch0.md\n  - ch1.tex\n",
    );
    book.write("ch1.tex", format!("\\input{{{}}}\n", secret.display()));
    book.write("ch0.md", "# Start\n\nSee [the leak](#leak).\n");
    let res = run_in(&book.0, &["lint", "ch0.md"]);
    assert_eq!(
        res.code, 1,
        "stdout: {}, stderr: {}",
        res.stdout, res.stderr
    );
    assert!(
        res.stdout.contains("W005") && res.stdout.contains("#leak"),
        "{}",
        res.stdout
    );
}

#[test]
fn fmt_and_fmt_check_handle_grid_tables_with_code_blocks() {
    let work = Work::new("fmt-grid-code");
    work.write(
        "chapter.md",
        "\
# Concurrency Examples

+----------------------------------------------+----------------------------------------------+
| ```c                                         | See [docs][ref] and [@smith2020, p. 3].      |
| int very_long_variable_name = compute(a, b); |                                              |
| ```                                          |                                              |
+----------------------------------------------+----------------------------------------------+

[ref]: https://example.com
",
    );

    let write_res = run_in(&work.0, &["fmt", "--write", "chapter.md"]);
    assert_eq!(
        write_res.code, 0,
        "weavon fmt --write failed: stdout={} stderr={}",
        write_res.stdout, write_res.stderr
    );
    let check_res = run_in(&work.0, &["fmt", "--check", "chapter.md"]);
    assert_eq!(
        check_res.code, 0,
        "weavon fmt --check must succeed after formatting: stdout={} stderr={}",
        check_res.stdout, check_res.stderr
    );
    let formatted = std::fs::read_to_string(work.path("chapter.md")).expect("read formatted");
    assert!(
        formatted.contains("int very_long_variable_name = compute(a, b);"),
        "code block content must be preserved: {formatted}"
    );
    assert!(
        formatted.contains("[docs](https://example.com)"),
        "reference link must be resolved cleanly: {formatted}"
    );
}

#[test]
fn a_style_sheet_with_a_brace_in_its_name_is_a_file_inside_the_project() {
    let work = Work::new("css-brace");
    let config = |css: &str, pdf_css: &str| {
        format!(
            "title: Book\nchapters: [ch1.md]\ncss: {css:?}\nmetadata:\n  pdf-css: {pdf_css:?}\ntargets: [html]\n"
        )
    };
    let inside = "body { border: 7px solid green; }";
    work.write("outside{1}.css", "body { color: magenta; }\n");
    work.write("proj/ch1.md", "# Chapter One\n\nBody.\n");
    work.write("proj/theme{1}.css", format!("{inside}\n"));
    let proj = work.path("proj");
    let build = |css: &str, pdf_css: &str| {
        work.write("proj/weavon.yaml", config(css, pdf_css));
        let trust = run_in(&proj, &["trust"]);
        assert_eq!(trust.code, 0, "{}", trust.stderr);
        run_in(&proj, &["build", "--force"])
    };
    let html = || std::fs::read_to_string(proj.join("dist/index.html")).expect("read the book");

    let file = build("theme{1}.css", "");
    assert_eq!(file.code, 0, "{}", file.stderr);
    assert!(html().contains(inside), "{}", html());
    assert!(!html().contains("theme{1}.css"), "{}", html());

    let text = build("p { color: teal; }", "");
    assert_eq!(text.code, 0, "{}", text.stderr);
    assert!(html().contains("p { color: teal; }"), "{}", html());

    let absolute = work.path("outside{1}.css").display().to_string();
    for (css, pdf_css) in [
        ("../outside{1}.css", ""),
        (absolute.as_str(), ""),
        ("", "../outside{1}.css"),
    ] {
        let run = build(css, pdf_css);
        assert_eq!(run.code, 6, "{css} {pdf_css}: {}", run.stderr);
        assert!(
            run.stderr.contains("resolves outside allowed root"),
            "{css} {pdf_css}: {}",
            run.stderr
        );
    }
}

#[test]
fn the_pdf_style_sheet_of_a_book_can_have_a_brace_in_its_name() {
    let work = Work::new("pdf-css-brace");
    work.write("ch1.md", "# Chapter One\n\nBody.\n");
    work.write("page{a5}.css", "@page { size: a5; }\n");
    for key in ["css: ", "metadata:\n  pdf-css: ", "variables:\n  pdf-css: "] {
        work.write(
            "weavon.yaml",
            format!("title: Book\nchapters: [ch1.md]\n{key}\"page{{a5}}.css\"\ntargets: [pdf]\n"),
        );
        let trust = run_in(&work.0, &["trust"]);
        assert_eq!(trust.code, 0, "{}", trust.stderr);
        let run = run_in(&work.0, &["build", "--force"]);
        assert_eq!(run.code, 0, "{}", run.stderr);
        let pdf = std::fs::read(work.path("dist/ch1.pdf")).expect("read the PDF");
        assert!(
            String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 419."),
            "{key}: {}",
            run.stderr
        );
    }
}

#[cfg(unix)]
#[test]
fn a_style_sheet_outside_the_project_is_not_read() {
    let work = Work::new("css-outside");
    let css = "@page { size: a5; } p { color: magenta; }\n";
    work.write("outside.css", css);
    work.write("proj/ch1.md", "# Chapter One\n\nBody.\n");
    work.write("proj/name.css", "../outside.css\n");
    work.write("proj/ab:/x", "");
    let proj = work.path("proj");
    for link in ["link.css", "a{1}.txt"] {
        std::os::unix::fs::symlink("../outside.css", proj.join(link)).expect("make the link");
    }
    for (value, target, code) in [
        ("link.css ", "pdf", 0),
        ("name.css", "pdf", 0),
        ("ab://../../outside.css", "html", 6),
        ("ab://../../outside.css", "pdf", 6),
        ("a{1}.txt", "epub", 1),
    ] {
        work.write(
            "proj/weavon.yaml",
            format!("title: Book\nchapters: [ch1.md]\ncss: {value:?}\ntargets: [{target}]\n"),
        );
        let trust = run_in(&proj, &["trust"]);
        assert_eq!(trust.code, 0, "{}", trust.stderr);
        let run = run_in(&proj, &["build", "--force"]);
        assert_eq!(run.code, code, "{value} {target}: {}", run.stderr);
        if target == "pdf" && code == 0 {
            let pdf = std::fs::read(proj.join("dist/ch1.pdf")).expect("read the PDF");
            assert!(
                !String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 419."),
                "{value}"
            );
        }
    }
}

fn epub_holds(path: &Path, text: &[u8]) -> bool {
    let bytes = std::fs::read(path).expect("read the EPUB");
    let mut zip = Archive::open(&bytes, ArchiveLimits::default()).expect("open the EPUB");
    let names: Vec<String> = zip.entry_names().into_iter().map(str::to_owned).collect();
    names.iter().any(|name| {
        let part = zip.read(name).expect("read a part").expect("a part");
        part.windows(text.len()).any(|window| window == text)
    })
}

#[test]
fn the_front_matter_of_a_chapter_names_only_style_sheets_in_the_project() {
    const OUTSIDE: &str = "resolves outside allowed root";
    let work = Work::new("front-matter-css");
    let css = "@page { size: a5; } p { color: magenta; }\n";
    for name in [
        "outside.txt",
        "outside.css",
        "outside{1}.css",
        "proj/theme.css",
        "proj/theme{1}.css",
    ] {
        work.write(name, css);
    }
    let proj = work.path("proj");
    let chapter = |key: &str, value: &str| {
        work.write(
            "proj/ch1.md",
            format!("---\n{key}: {value:?}\n---\n\n# Chapter One\n\nBody.\n"),
        );
    };
    let book = |target: &str| {
        work.write(
            "proj/weavon.yaml",
            format!("title: Book\nchapters: [ch1.md]\ntargets: [{target}]\n"),
        );
        let trust = run_in(&proj, &["trust"]);
        assert_eq!(trust.code, 0, "{}", trust.stderr);
        run_in(&proj, &["build", "--force", "--no-cache"])
    };
    let folder = |target: &str, more: &[&str]| {
        let _ = std::fs::remove_file(proj.join("weavon.yaml"));
        let args = ["build", "ch1.md", "--force", "--no-cache", "-t", target];
        run_in(&proj, &[&args[..], more].concat())
    };
    let clean = || {
        let _ = std::fs::remove_dir_all(proj.join("dist"));
    };
    let has_style = |target: &str| {
        let path = proj.join(format!("dist/ch1.{target}"));
        match target {
            "epub" => epub_holds(&path, b"magenta"),
            _ => String::from_utf8_lossy(&std::fs::read(path).expect("read the PDF"))
                .contains("/MediaBox [0 0 419."),
        }
    };

    let absolute = work.path("outside.css").display().to_string();
    for (key, target) in [("pdf-css", "pdf"), ("css", "epub")] {
        for value in ["../outside.css", "../outside{1}.css", absolute.as_str()] {
            chapter(key, value);
            for (run, code) in [(book(target), 6), (folder(target, &[]), 1)] {
                assert_eq!(run.code, code, "{key} {value}: {}", run.stderr);
                assert!(
                    run.stderr.contains(OUTSIDE),
                    "{key} {value}: {}",
                    run.stderr
                );
                assert!(!proj.join(format!("dist/ch1.{target}")).exists());
                clean();
            }
        }
        for value in ["theme.css", "theme{1}.css"] {
            chapter(key, value);
            let run = book(target);
            assert_eq!(run.code, 0, "{key} {value}: {}", run.stderr);
            assert!(has_style(target), "{key} {value}: {}", run.stderr);
            clean();
        }
        chapter(key, "theme.css");
        let run = folder(target, &[]);
        assert_eq!(run.code, 0, "{key}: {}", run.stderr);
        assert!(has_style(target), "{key}: {}", run.stderr);
        clean();
    }

    chapter("css", "../outside.txt");
    for (run, code) in [
        (book("epub"), 6),
        (folder("epub", &[]), 1),
        (folder("html", &["-s", "--embed-resources"]), 1),
    ] {
        assert_eq!(run.code, code, "{}", run.stderr);
        assert!(run.stderr.contains(OUTSIDE), "{}", run.stderr);
    }

    work.write("proj/part/ch2.md", "---\ncss: ../theme.css\n---\n\n# Two\n");
    let part = || {
        let args = "build part/ch2.md --force --no-cache -t html -s --embed-resources";
        run_in(&proj, &args.split(' ').collect::<Vec<_>>())
    };
    let run = part();
    assert_eq!(run.code, 0, "{}", run.stderr);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&absolute, proj.join("part/link.css")).expect("make a link");
    for value in [
        #[cfg(unix)]
        "link.css",
        "%2e%2e/../outside.css",
        "../../outside.css?v=1",
        "../../outside.css#v",
        "file:../../outside.css",
    ] {
        work.write(
            "proj/part/ch2.md",
            format!("---\ncss: {value:?}\n---\n\n# Two\n"),
        );
        let run = part();
        assert_eq!(run.code, 1, "{value}: {}", run.stderr);
        assert!(run.stderr.contains(OUTSIDE), "{value}: {}", run.stderr);
    }

    chapter("css", "");
    let run = folder("epub", &[]);
    assert!(!run.stderr.contains("empty path"), "{}", run.stderr);

    chapter("css", "../outside.css");
    let run = book("html");
    assert_eq!(run.code, 0, "{}", run.stderr);
    chapter("title", "A");
    let run = folder("epub", &["-M", "css=../outside.css"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(has_style("epub"), "{}", run.stderr);
}

#[cfg(unix)]
#[test]
fn a_backslash_in_the_front_matter_does_not_hide_a_style_sheet() {
    let work = Work::new("front-matter-backslash");
    work.write("outside.css", "@page { size: a5; } p { color: magenta; }\n");
    let proj = work.path("proj");
    work.write("proj/inside\\theme.css", "@page { size: a5; }\n");
    std::os::unix::fs::symlink("../outside.css", proj.join("link\\theme.css"))
        .expect("make the link");
    for (key, target) in [("pdf-css", "pdf"), ("css", "epub")] {
        for (value, outside) in [("link\\theme.css", true), ("inside\\theme.css", false)] {
            work.write(
                "proj/ch1.md",
                format!("---\n{key}: {value:?}\n---\n\n# Chapter One\n\nBody.\n"),
            );
            work.write(
                "proj/weavon.yaml",
                format!("title: Book\nchapters: [ch1.md]\ntargets: [{target}]\n"),
            );
            let trust = run_in(&proj, &["trust"]);
            assert_eq!(trust.code, 0, "{}", trust.stderr);
            let book = run_in(&proj, &["build", "--force", "--no-cache"]);
            std::fs::remove_file(proj.join("weavon.yaml")).expect("remove the configuration");
            let args = ["build", "ch1.md", "--force", "--no-cache", "-t", target];
            let folder = run_in(&proj, &args);
            for (run, code) in [(book, 6), (folder, 1)] {
                let label = format!("{key} {value}: {}", run.stderr);
                assert_eq!(run.code, if outside { code } else { 0 }, "{label}");
                assert_eq!(
                    run.stderr.contains("resolves outside allowed root"),
                    outside,
                    "{label}"
                );
                assert!(!run.stderr.contains("cannot read"), "{label}");
            }
        }
    }
}

#[test]
fn a_book_takes_images_only_from_the_project() {
    let work = Work::new("image-roots");
    work.write("outside.gif", b"GIF89a outside");
    work.write("proj/inside.gif", b"GIF89a inside");
    work.write(
        "proj/ch1.md",
        "# Chapter One\n\n![a](../outside.gif) ![b](inside.gif)\n",
    );
    work.write(
        "proj/weavon.yaml",
        "title: Book\nchapters: [ch1.md]\ntargets: [epub]\n",
    );
    let proj = work.path("proj");
    let trust = run_in(&proj, &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    let run = run_in(&proj, &["build", "--force"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let book = proj.join("dist/ch1.epub");
    assert!(epub_holds(&book, b"GIF89a inside"), "{}", run.stderr);
    assert!(!epub_holds(&book, b"GIF89a outside"), "{}", run.stderr);
}

#[test]
fn a_folder_build_embeds_only_files_of_the_project() {
    let work = Work::new("folder-embed");
    work.write("outside.gif", b"GIF89a outside");
    work.write("outside.css", "p { color: magenta; }\n");
    work.write("proj/inside.gif", b"GIF89a inside");
    work.write("proj/inside.css", "p { color: teal; }\n");
    work.write(
        "proj/ch1.md",
        concat!(
            "---\nheader-includes: |\n  <style>@import \"inside.css\"; @import \"../outside.css\";",
            " b { background: url(../outside.gif) }</style>\n---\n\n",
            "# Chapter One\n\n![a](../outside.gif) ![b](inside.gif)\n",
        ),
    );
    let proj = work.path("proj");
    let build = |target: &str, more: &[&str]| {
        let args = ["build", "ch1.md", "--force", "--no-cache", "-t", target];
        let run = run_in(&proj, &[&args[..], more].concat());
        assert_eq!(run.code, 0, "{target} {more:?}: {}", run.stderr);
        (proj.join(format!("dist/ch1.{target}")), run.stderr)
    };

    for target in ["epub", "docx"] {
        let (output, stderr) = build(target, &[]);
        assert!(epub_holds(&output, b"GIF89a inside"), "{target}: {stderr}");
        assert!(
            !epub_holds(&output, b"GIF89a outside"),
            "{target}: {stderr}"
        );
    }

    let embed = ["-s", "--embed-resources"];
    let gif = |bytes: &[u8]| weavon_archive::media::base64_encode(bytes);
    let page = |more: &[&str]| {
        let (output, stderr) = build("html", &[&embed[..], more].concat());
        let html = std::fs::read_to_string(output).expect("read the page");
        assert!(html.contains("color: teal"), "{stderr}");
        assert!(html.contains(&gif(b"GIF89a inside")), "{stderr}");
        (html, stderr)
    };
    let (html, stderr) = page(&[]);
    assert!(!html.contains("magenta"), "{html}");
    assert!(!html.contains(&gif(b"GIF89a outside")), "{html}");
    assert!(stderr.contains("outside.gif"), "{stderr}");

    let (html, _) = page(&["--css", "../outside.css"]);
    assert!(html.contains("magenta"), "{html}");
    assert!(!html.contains(&gif(b"GIF89a outside")), "{html}");
    let folders = if cfg!(windows) { ".;.." } else { ".:.." };
    let (html, _) = page(&["--resource-path", folders]);
    assert!(html.contains(&gif(b"GIF89a outside")), "{html}");
}

#[test]
fn a_chapter_style_sheet_is_relative_to_the_project_from_each_folder() {
    let work = Work::new("front-matter-css-folder");
    let parent = work.path("");
    let outside = "p { color: teal; }\n";
    work.write("outside.css", outside);
    work.write(
        "proj/theme.css",
        "@page { size: a5; } p { color: magenta; }\n",
    );
    for (key, target) in [("pdf-css", "pdf"), ("css", "epub")] {
        work.write(
            "proj/weavon.yaml",
            format!("title: Book\nchapters: [ch1.md]\ntargets: [{target}]\n"),
        );
        let trust = run_in(&work.path("proj"), &["trust"]);
        assert_eq!(trust.code, 0, "{}", trust.stderr);
        let output = work.path(&format!("proj/dist/ch1.{target}"));
        let build = |value: &str| {
            let _ = std::fs::remove_file(&output);
            work.write(
                "proj/ch1.md",
                format!("---\n{key}: {value:?}\n---\n\n# Chapter One\n\nBody.\n"),
            );
            let args = "build --force --no-cache --config proj/weavon.yaml";
            run_in(&parent, &args.split(' ').collect::<Vec<_>>())
        };
        for other_theme in [false, true] {
            if other_theme {
                work.write("theme.css", outside);
            }
            for value in ["theme.css", "proj/theme.css"] {
                let run = build(value);
                assert_eq!(run.code, 0, "{key} {value}: {}", run.stderr);
                let styled = match target {
                    "epub" => epub_holds(&output, b"magenta"),
                    _ => String::from_utf8_lossy(&std::fs::read(&output).expect("read the PDF"))
                        .contains("/MediaBox [0 0 419."),
                };
                assert!(styled, "{key} {value}: {}", run.stderr);
            }
        }
        std::fs::remove_file(work.path("theme.css")).expect("remove the style sheet");
        for value in ["../outside.css", "%2e%2e/outside.css", "outside.css"] {
            let run = build(value);
            assert_eq!(run.code, 6, "{key} {value}: {}", run.stderr);
            assert!(
                run.stderr.contains("resolves outside allowed root"),
                "{key} {value}: {}",
                run.stderr
            );
            assert!(!output.exists(), "{key} {value}");
        }
    }
}

#[test]
fn each_file_of_a_build_uses_the_style_sheet_in_its_own_folder() {
    let work = Work::new("pdf-css-folder");
    work.write("a.md", "# A\n");
    work.write("sub/b.md", "---\npdf-css: s.css\n---\n\n# B\n");
    work.write("sub/s.css", "@page { size: A5 }");
    let args = "build a.md sub/b.md --force --no-cache -t pdf";
    let run = run_in(&work.0, &args.split(' ').collect::<Vec<_>>());
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        !run.stderr.contains("W_PDF_CSS_UNAVAILABLE"),
        "{}",
        run.stderr
    );
    let is_a5 = |name: &str| {
        let pdf = std::fs::read(work.path(name)).expect("read the PDF");
        String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 419.")
    };
    assert!(is_a5("dist/sub/b.pdf"));
    assert!(!is_a5("dist/a.pdf"));
}

#[test]
fn a_conversion_uses_the_style_sheet_beside_its_first_input() {
    let work = Work::new("pdf-css-first-input");
    work.write("inside.css", "@page { size: 310pt 400pt }");
    work.write("sub/inside.css", "@page { size: A5 }");
    work.write("a.md", "---\npdf-css: inside.css\n---\n\n# A\n");
    work.write("sub/in.md", "---\npdf-css: inside.css\n---\n\n# In\n");
    let convert = |args: &str| {
        let run = run_in(&work.0, &args.split(' ').collect::<Vec<_>>());
        assert_eq!(run.code, 0, "{args}: {}", run.stderr);
        let pdf = std::fs::read(work.path("out.pdf")).expect("read the PDF");
        let pdf = String::from_utf8_lossy(&pdf);
        let width = pdf.split("/MediaBox [0 0 ").nth(1).unwrap_or_default();
        (
            width.split(' ').next().unwrap_or_default().to_owned(),
            run.stderr,
        )
    };
    assert_eq!(convert("sub/in.md -o out.pdf").0, "419.53");
    std::fs::remove_file(work.path("inside.css")).expect("remove the style sheet");
    let (width, stderr) = convert("a.md sub/in.md -o out.pdf");
    assert_eq!(width, "612", "{stderr}");
    assert!(stderr.contains("W_PDF_CSS_UNAVAILABLE"), "{stderr}");
}
