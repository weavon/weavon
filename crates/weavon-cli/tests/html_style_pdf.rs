//! Integration tests for HTML inline `<style>` blocks rendered to embedded PDF
//! across the CLI and library entry points.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "integration test failures stop on unexpected I/O or process errors"
)]

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use flate2::read::ZlibDecoder;
use serde_json::Value;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-html-style-pdf-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("clean old work dir");
        }
        std::fs::create_dir_all(&dir).expect("create work dir");
        Work(dir)
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn write(&self, rel: &str, contents: impl AsRef<[u8]>) {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(&path, contents).expect("write fixture");
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(WEAVON)
            .args(args)
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG")
            .env("WEAVON_NO_SYSTEM_FONTS", "1")
            .output()
            .expect("run weavon binary")
    }

    fn run_with_stdin(&self, args: &[&str], stdin: &[u8]) -> Output {
        let mut child = Command::new(WEAVON)
            .args(args)
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG")
            .env("WEAVON_NO_SYSTEM_FONTS", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn weavon binary");
        child
            .stdin
            .take()
            .expect("piped stdin")
            .write_all(stdin)
            .expect("write stdin");
        child.wait_with_output().expect("wait for weavon binary")
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Inflates every zlib stream in a PDF into one searchable UTF-8 string.
fn inflate_pdf_streams(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut pos = 0usize;
    while let Some(rel) = find_subslice(&pdf[pos..], b"stream") {
        let after = pos + rel + b"stream".len();
        let data_start = if pdf.get(after..after + 2) == Some(b"\r\n") {
            after + 2
        } else if pdf.get(after) == Some(&b'\n') {
            after + 1
        } else {
            pos = after;
            continue;
        };
        let Some(end_rel) = find_subslice(&pdf[data_start..], b"endstream") else {
            break;
        };
        let raw = &pdf[data_start..data_start + end_rel];
        let trimmed = raw
            .strip_suffix(b"\r\n")
            .or_else(|| raw.strip_suffix(b"\n"))
            .unwrap_or(raw);
        let mut decoder = ZlibDecoder::new(trimmed);
        let mut inflated = Vec::new();
        if decoder.read_to_end(&mut inflated).is_ok() {
            out.push_str(&String::from_utf8_lossy(&inflated));
            out.push('\n');
        } else {
            out.push_str(&String::from_utf8_lossy(trimmed));
            out.push('\n');
        }
        pos = data_start + end_rel + b"endstream".len();
    }
    out
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn mcid_xy(stream: &str, tag: &str, mcid: usize) -> Option<(f64, f64)> {
    let marker = format!("/{tag} <</MCID {mcid}>> BDC");
    let mut active = false;
    for line in stream.lines() {
        if line.contains(&marker) {
            active = true;
            continue;
        }
        if active {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if let Some(pos) = tokens.iter().position(|&t| t == "Td")
                && pos >= 2
                && let (Ok(x), Ok(y)) = (
                    tokens[pos - 2].parse::<f64>(),
                    tokens[pos - 1].parse::<f64>(),
                )
            {
                return Some((x, y));
            }
            if line.trim() == "EMC" {
                active = false;
            }
        }
    }
    None
}

fn render_first_page_png(pdf_path: &Path, prefix: &Path) -> Option<Vec<u8>> {
    let status = Command::new("pdftoppm")
        .args(["-r", "100", "-png", "-f", "1", "-l", "1"])
        .arg(pdf_path)
        .arg(prefix)
        .status()
        .ok()?;
    if !status.success() {
        return None;
    }
    let png = PathBuf::from(format!("{}-1.png", prefix.display()));
    std::fs::read(png).ok()
}

const INVOICE_BODY: &str = r#"<body>
  <h1>Acme Corp Invoice 1042</h1>
  <div class="summary">
    <p>Bill to Northwind Traders</p>
  </div>
  <table>
    <thead>
      <tr><th>Description</th><th class="amount">Amount</th></tr>
    </thead>
    <tbody>
      <tr><td>Design Audit</td><td class="amount">1200.00</td></tr>
      <tr class="total"><td>Total Due</td><td class="amount">1200.00</td></tr>
    </tbody>
  </table>
</body>"#;

fn styled_invoice_html() -> String {
    format!(
        r#"<!DOCTYPE html>
<html>
<head>
  <meta charset="utf-8">
  <title>Invoice 1042</title>
  <style>
    @page {{ size: A4; margin: 18mm; }}
    body {{ font-size: 10pt; color: #1f2937; }}
    h1 {{ color: #0f4c81; font-size: 22pt; margin-bottom: 6pt; }}
    .summary {{ background: #eef4fb; border-left: 3pt solid #0f4c81; padding: 10pt 14pt; }}
    th {{ background: #0f4c81; color: #ffffff; padding: 10pt 12pt; text-align: left; }}
    td {{ padding: 10pt 12pt; border-bottom: 2pt solid #cc0000; }}
    td.amount {{ text-align: right; }}
    .total {{ background: #dbeafe; font-weight: bold; }}
    @media screen {{ h1 {{ color: #ff0000; }} }}
  </style>
  <style media="screen">
    h1 {{ color: #ff0000; }}
    body {{ font-size: 40pt; }}
  </style>
  <style media="print">
    h1 {{ font-size: 24pt; }}
  </style>
</head>
{INVOICE_BODY}
</html>
"#
    )
}

fn unstyled_invoice_html() -> String {
    format!(
        r#"<!DOCTYPE html>
<html>
<head>
  <meta charset="utf-8">
  <title>Invoice 1042</title>
</head>
{INVOICE_BODY}
</html>
"#
    )
}

#[test]
fn html_head_style_invoice_renders_styled_pdf_without_css_flag() {
    let work = Work::new("invoice");
    work.write("styled.html", styled_invoice_html());
    work.write("unstyled.html", unstyled_invoice_html());

    let styled_out = work.run(&["styled.html", "-o", "styled.pdf"]);
    let styled_stderr = String::from_utf8_lossy(&styled_out.stderr);
    assert!(
        styled_out.status.success(),
        "styled conversion failed: {styled_stderr}"
    );
    assert!(
        !styled_stderr.contains("W_PDF_CSS_IGNORED"),
        "supported invoice CSS emitted unexpected warnings: {styled_stderr}"
    );

    let unstyled_out = work.run(&["unstyled.html", "-o", "unstyled.pdf"]);
    assert!(
        unstyled_out.status.success(),
        "unstyled conversion failed: {}",
        String::from_utf8_lossy(&unstyled_out.stderr)
    );

    let styled_pdf = std::fs::read(work.path("styled.pdf")).expect("read styled.pdf");
    let unstyled_pdf = std::fs::read(work.path("unstyled.pdf")).expect("read unstyled.pdf");

    let styled_raw = String::from_utf8_lossy(&styled_pdf);
    let unstyled_raw = String::from_utf8_lossy(&unstyled_pdf);
    assert!(
        styled_raw.contains("/MediaBox [0 0 595."),
        "expected A4 MediaBox from <head><style> @page rule"
    );
    assert!(
        unstyled_raw.contains("/MediaBox [0 0 612 "),
        "unstyled PDF should keep Letter MediaBox"
    );

    let styled_stream = inflate_pdf_streams(&styled_pdf);
    let unstyled_stream = inflate_pdf_streams(&unstyled_pdf);

    assert!(
        styled_stream.contains("24 Tf"),
        "expected 24pt heading from <style media=\"print\">:\n{styled_stream}"
    );
    assert!(
        !styled_stream.contains("40 Tf"),
        "screen-only <style media=\"screen\"> must not apply to PDF"
    );
    assert!(
        !styled_stream.contains("1 0 0 rg"),
        "screen-only red color must not apply to PDF"
    );

    assert!(
        styled_stream.contains("0.06 0.3 0.51 rg"),
        "missing #0f4c81 fill/text color in styled PDF"
    );
    assert!(
        styled_stream.contains("0.06 0.3 0.51 RG 3 w"),
        "missing #0f4c81 3pt left border on .summary"
    );
    assert!(
        styled_stream.contains("0.86 0.92 1 rg"),
        "missing #dbeafe background fill on .total row"
    );
    assert!(
        styled_stream.contains("0.8 0 0 RG 2 w"),
        "missing #cc0000 custom cell bottom border stroke in styled PDF"
    );

    let (_, styled_audit_y) = mcid_xy(&styled_stream, "TD", 5).expect("TD MCID 5 in styled PDF");
    let (_, styled_total_y) = mcid_xy(&styled_stream, "TD", 7).expect("TD MCID 7 in styled PDF");
    let (_, unstyled_audit_y) =
        mcid_xy(&unstyled_stream, "TD", 5).expect("TD MCID 5 in unstyled PDF");
    let (_, unstyled_total_y) =
        mcid_xy(&unstyled_stream, "TD", 7).expect("TD MCID 7 in unstyled PDF");
    let styled_row_gap = styled_audit_y - styled_total_y;
    let unstyled_row_gap = unstyled_audit_y - unstyled_total_y;
    assert!(
        styled_row_gap > unstyled_row_gap + 6.0,
        "10pt cell padding should increase row height: styled={styled_row_gap}, unstyled={unstyled_row_gap}"
    );

    let (styled_amt_x, _) = mcid_xy(&styled_stream, "TD", 6).expect("TD MCID 6 in styled PDF");
    let (unstyled_amt_x, _) =
        mcid_xy(&unstyled_stream, "TD", 6).expect("TD MCID 6 in unstyled PDF");
    assert!(
        styled_amt_x > unstyled_amt_x + 40.0,
        "td.amount text-align:right should shift x right: styled={styled_amt_x}, unstyled={unstyled_amt_x}"
    );

    if let (Some(styled_png), Some(unstyled_png)) = (
        render_first_page_png(&work.path("styled.pdf"), &work.path("styled-page")),
        render_first_page_png(&work.path("unstyled.pdf"), &work.path("unstyled-page")),
    ) {
        assert_ne!(
            styled_png, unstyled_png,
            "rendered PNG of styled invoice must differ visibly from unstyled PDF"
        );
    }
}

#[test]
fn explicit_css_flag_overrides_head_and_body_inline_styles() {
    let work = Work::new("override");
    work.write(
        "doc.html",
        r#"<!DOCTYPE html>
<html>
<head>
  <style>
    @page { size: A4; }
    h1 { color: #0f4c81; font-size: 22pt; }
  </style>
</head>
<body>
  <style>
    h1 { color: #008000; }
  </style>
  <h1>Cascade Check</h1>
  <p>Body paragraph.</p>
</body>
</html>
"#,
    );
    work.write(
        "override.css",
        "@page { size: A5; }\nh1 { color: #cc0000; font-size: 30pt; }\n",
    );

    let base_out = work.run(&["doc.html", "-o", "base.pdf"]);
    assert!(
        base_out.status.success(),
        "{}",
        String::from_utf8_lossy(&base_out.stderr)
    );
    let base_pdf = std::fs::read(work.path("base.pdf")).expect("read base.pdf");
    assert!(String::from_utf8_lossy(&base_pdf).contains("/MediaBox [0 0 595."));
    let base_stream = inflate_pdf_streams(&base_pdf);
    assert!(
        base_stream.contains("0 0.5 0 rg"),
        "body <style> green (#008000) should override head <style> blue"
    );

    let over_out = work.run(&["doc.html", "--css", "override.css", "-o", "override.pdf"]);
    assert!(
        over_out.status.success(),
        "{}",
        String::from_utf8_lossy(&over_out.stderr)
    );
    let over_pdf = std::fs::read(work.path("override.pdf")).expect("read override.pdf");
    assert!(
        String::from_utf8_lossy(&over_pdf).contains("/MediaBox [0 0 419."),
        "explicit --css @page size: A5 must override inline <style> @page size: A4"
    );
    let over_stream = inflate_pdf_streams(&over_pdf);
    assert!(
        over_stream.contains("30 Tf"),
        "explicit --css font-size: 30pt must override inline <style>:\n{over_stream}"
    );
    assert!(
        over_stream.contains("0.8 0 0 rg"),
        "explicit --css color #cc0000 must override both <head> and <body> <style>:\n{over_stream}"
    );
}

#[test]
fn unsupported_css_in_html_style_emits_structured_warnings_and_preserves_valid_styles() {
    let work = Work::new("warnings");
    work.write(
        "warn.html",
        r#"<!DOCTYPE html>
<html>
<head>
  <style>
    h1 { color: #0f4c81; box-shadow: 0 2px 4px #000; }
    .card { position: sticky; }
    p::first-line { color: red; }
  </style>
  <style media="(max-width: 600px)">
    h1 { color: #ff0000; }
  </style>
</head>
<body>
  <h1>Styled Heading</h1>
  <div class="card"><p>Card content.</p></div>
</body>
</html>
"#,
    );

    let out = work.run(&["warn.html", "--diagnostics=json", "-o", "warn.pdf"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "conversion should succeed: {stderr}");

    let diagnostics: Vec<Value> = serde_json::from_str(&stderr)
        .unwrap_or_else(|err| panic!("expected JSON diagnostics array ({err}): {stderr}"));
    let css_warnings: Vec<&Value> = diagnostics
        .iter()
        .filter(|d| d["code"] == "W_PDF_CSS_IGNORED")
        .collect();
    assert!(
        css_warnings.len() >= 4,
        "expected >=4 W_PDF_CSS_IGNORED diagnostics, got {diagnostics:?}"
    );
    let joined: String = css_warnings
        .iter()
        .filter_map(|d| d["message"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    for needle in [
        "box-shadow",
        "position",
        "p::first-line",
        "@media (max-width: 600px)",
    ] {
        assert!(
            joined.contains(needle),
            "missing '{needle}' in W_PDF_CSS_IGNORED messages:\n{joined}"
        );
    }

    let pdf = std::fs::read(work.path("warn.pdf")).expect("read warn.pdf");
    let stream = inflate_pdf_streams(&pdf);
    assert!(
        stream.contains("0.06 0.3 0.51 rg"),
        "valid h1 color (#0f4c81) should still apply alongside unsupported properties"
    );

    let strict = work.run(&["warn.html", "-V", "pdf-css-strict=true", "-o", "strict.pdf"]);
    assert!(
        !strict.status.success(),
        "pdf-css-strict=true should fail on unsupported inline <style> CSS"
    );
    let strict_stderr = String::from_utf8_lossy(&strict.stderr);
    assert!(
        strict_stderr.contains("E_PDF_CSS_IGNORED"),
        "strict mode should emit E_PDF_CSS_IGNORED: {strict_stderr}"
    );
}

#[test]
fn compat_pandoc_html_to_other_formats_is_unchanged_by_head_style() {
    let work = Work::new("compat");
    work.write("styled.html", styled_invoice_html());
    work.write("unstyled.html", unstyled_invoice_html());

    for target in ["markdown", "json", "html"] {
        let a = work.run(&["--compat=pandoc", "-f", "html", "-t", target, "styled.html"]);
        let b = work.run(&[
            "--compat=pandoc",
            "-f",
            "html",
            "-t",
            target,
            "unstyled.html",
        ]);
        assert!(
            a.status.success(),
            "{target}: {}",
            String::from_utf8_lossy(&a.stderr)
        );
        assert!(
            b.status.success(),
            "{target}: {}",
            String::from_utf8_lossy(&b.stderr)
        );
        assert_eq!(
            a.stdout, b.stdout,
            "compat mode HTML -> {target} must not change due to <head><style>"
        );
    }
}

#[test]
fn library_read_bytes_and_write_embedded_pdf_apply_html_head_styles() {
    let html = styled_invoice_html();
    let mut ctx = weavon::Context::pure().with_compat(weavon::CompatMode::Native);
    let read = weavon::pipeline::read_bytes(
        html.as_bytes(),
        "invoice.html",
        Some("html"),
        false,
        false,
        &mut ctx,
    )
    .expect("read styled HTML");

    let pdf = weavon_pdf::write_embedded_pdf(
        &read.document,
        &weavon_pdf::EmbeddedPdfOptions::default(),
        &mut ctx,
    )
    .expect("write embedded PDF from library");
    assert!(
        String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 595."),
        "library path must apply <head><style> @page size: A4"
    );
    let stream = inflate_pdf_streams(&pdf);
    assert!(
        stream.contains("24 Tf"),
        "library path must apply <style media=\"print\"> 24pt heading"
    );

    let override_pdf = weavon_pdf::write_embedded_pdf(
        &read.document,
        &weavon_pdf::EmbeddedPdfOptions {
            css: Some("@page { size: A5; }\nh1 { font-size: 28pt; }\n".to_owned()),
            ..weavon_pdf::EmbeddedPdfOptions::default()
        },
        &mut ctx,
    )
    .expect("write overridden embedded PDF");
    assert!(
        String::from_utf8_lossy(&override_pdf).contains("/MediaBox [0 0 419."),
        "EmbeddedPdfOptions.css must override <head><style>"
    );
    assert!(
        inflate_pdf_streams(&override_pdf).contains("28 Tf"),
        "EmbeddedPdfOptions.css font-size must override <head><style>"
    );

    let md_read = weavon::pipeline::read_bytes(
        b"# Plain Markdown\n\nBody.\n",
        "plain.md",
        Some("markdown"),
        false,
        false,
        &mut ctx,
    )
    .expect("read markdown");
    let md_pdf = weavon_pdf::write_embedded_pdf(
        &md_read.document,
        &weavon_pdf::EmbeddedPdfOptions::default(),
        &mut ctx,
    )
    .expect("write markdown PDF");
    assert!(
        String::from_utf8_lossy(&md_pdf).contains("/MediaBox [0 0 612 "),
        "subsequent Markdown read on same Context must not inherit HTML A4 @page style"
    );
}

#[test]
fn template_element_styles_in_head_and_body_stay_inert_while_active_siblings_apply() {
    let work = Work::new("template-inert");
    let style = "<style>@page{size:A5}</style>";
    let wrapped = format!("<template>{style}</template>");
    work.write(
        "active.html",
        format!("<html><head>{style}</head><body><p>Sample</p></body></html>"),
    );
    work.write(
        "inert-head.html",
        format!("<html><head>{wrapped}</head><body><p>Sample</p></body></html>"),
    );
    work.write(
        "inert-body.html",
        format!("<html><head></head><body>{wrapped}<p>Sample</p></body></html>"),
    );
    work.write(
        "siblings.html",
        format!(
            "<html><head><style>@page{{size:A4}}</style>{wrapped}<style>h1{{color:#008000}}</style></head><body><h1>Keep</h1></body></html>"
        ),
    );

    let active_out = work.run(&[
        "active.html",
        "--diagnostics=json",
        "-V",
        "pdf-css-strict=true",
        "-o",
        "active.pdf",
    ]);
    assert!(
        active_out.status.success(),
        "{}",
        String::from_utf8_lossy(&active_out.stderr)
    );
    let active_pdf = std::fs::read(work.path("active.pdf")).expect("read active.pdf");
    assert!(
        String::from_utf8_lossy(&active_pdf).contains("/MediaBox [0 0 419."),
        "active.html should render A5"
    );

    for (name, extra_args) in [
        ("inert-head.html", &[][..]),
        ("inert-body.html", &[][..]),
        ("inert-body.html", &["-f", "html+raw_html"][..]),
    ] {
        let out_name = format!("{}-{}.pdf", name, extra_args.len());
        let mut args = vec![name, "--diagnostics=json", "-V", "pdf-css-strict=true"];
        args.extend_from_slice(extra_args);
        args.extend_from_slice(&["-o", &out_name]);
        let out = work.run(&args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{name} {extra_args:?}: {stderr}");
        let pdf = std::fs::read(work.path(&out_name)).expect("read inert pdf");
        assert!(
            String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 612 "),
            "{name} {extra_args:?}: <template> style must stay inert (expected Letter)"
        );
    }

    let sib_out = work.run(&[
        "siblings.html",
        "--diagnostics=json",
        "-V",
        "pdf-css-strict=true",
        "-o",
        "siblings.pdf",
    ]);
    assert!(
        sib_out.status.success(),
        "{}",
        String::from_utf8_lossy(&sib_out.stderr)
    );
    let sib_pdf = std::fs::read(work.path("siblings.pdf")).expect("read siblings.pdf");
    assert!(
        String::from_utf8_lossy(&sib_pdf).contains("/MediaBox [0 0 595."),
        "siblings.html should keep A4 and ignore nested template A5"
    );
    assert!(
        inflate_pdf_streams(&sib_pdf).contains("0 0.5 0 rg"),
        "sibling <style> after <template> must still apply"
    );
}

#[test]
fn skipped_media_sheet_does_not_starve_print_css_and_explicit_css_override_survives_inline_cap() {
    let work = Work::new("css-budget");
    let full_comment = format!("/*{}*/", "x".repeat((1 << 20) - 4));
    work.write("override.css", "@page { size: A4; }\n");
    work.write(
        "screen.html",
        format!(
            "<html><head><style media=\"screen\">{full_comment}</style><style>@page{{size:A5}}</style></head><body><p>Sample</p></body></html>"
        ),
    );
    work.write(
        "full.html",
        format!(
            "<html><head><style>{full_comment}</style></head><body><p>Sample</p></body></html>"
        ),
    );
    work.write(
        "over-cap.html",
        format!(
            "<html><head><style>{full_comment}</style><style>@page{{size:A5}}</style></head><body><p>Sample</p></body></html>"
        ),
    );

    let screen_out = work.run(&[
        "screen.html",
        "--diagnostics=json",
        "-V",
        "pdf-css-strict=true",
        "-o",
        "screen.pdf",
    ]);
    let screen_stderr = String::from_utf8_lossy(&screen_out.stderr);
    assert!(screen_out.status.success(), "screen.html: {screen_stderr}");
    assert_eq!(screen_stderr.trim(), "[]");
    let screen_pdf = std::fs::read(work.path("screen.pdf")).expect("read screen.pdf");
    assert!(
        String::from_utf8_lossy(&screen_pdf).contains("/MediaBox [0 0 419."),
        "screen-only 1 MiB sheet must not starve later A5 print CSS"
    );

    let full_out = work.run(&[
        "full.html",
        "--diagnostics=json",
        "-V",
        "pdf-css-strict=true",
        "--css",
        "override.css",
        "-o",
        "full.pdf",
    ]);
    let full_stderr = String::from_utf8_lossy(&full_out.stderr);
    assert!(full_out.status.success(), "full.html: {full_stderr}");
    assert_eq!(full_stderr.trim(), "[]");
    let full_pdf = std::fs::read(work.path("full.pdf")).expect("read full.pdf");
    assert!(
        String::from_utf8_lossy(&full_pdf).contains("/MediaBox [0 0 595."),
        "explicit --css override.css must produce A4 even after a 1 MiB inline <style>"
    );

    let over_out = work.run(&[
        "over-cap.html",
        "--diagnostics=json",
        "--css",
        "override.css",
        "-o",
        "over-cap.pdf",
    ]);
    let over_stderr = String::from_utf8_lossy(&over_out.stderr);
    assert!(over_out.status.success(), "over-cap.html: {over_stderr}");
    let diagnostics: Vec<Value> = serde_json::from_str(&over_stderr)
        .unwrap_or_else(|err| panic!("expected JSON diagnostics ({err}): {over_stderr}"));
    assert!(
        diagnostics.iter().any(|d| {
            d["code"] == "W_PDF_CSS_IGNORED"
                && d["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("style sheet byte"))
        }),
        "expected W_PDF_CSS_IGNORED style sheet byte warning for capped inline CSS, got {diagnostics:?}"
    );
    let over_pdf = std::fs::read(work.path("over-cap.pdf")).expect("read over-cap.pdf");
    assert!(
        String::from_utf8_lossy(&over_pdf).contains("/MediaBox [0 0 595."),
        "explicit --css override.css must still apply A4 when inline CSS is capped"
    );

    let strict_over = work.run(&[
        "over-cap.html",
        "--diagnostics=json",
        "-V",
        "pdf-css-strict=true",
        "--css",
        "override.css",
        "-o",
        "over-cap-strict.pdf",
    ]);
    assert!(
        !strict_over.status.success(),
        "pdf-css-strict=true must fail when applicable inline CSS is discarded by the byte limit"
    );
    let strict_stderr = String::from_utf8_lossy(&strict_over.stderr);
    assert!(
        strict_stderr.contains("E_PDF_CSS_IGNORED") && strict_stderr.contains("style sheet byte"),
        "expected E_PDF_CSS_IGNORED style sheet byte error, got {strict_stderr}"
    );
}

#[test]
fn file_scope_accumulates_html_styles_in_order_across_multi_file_inputs() {
    let work = Work::new("file-scope");
    work.write(
        "first.html",
        "<head><style>@page{size:A5}</style></head><body><p>First</p></body>",
    );
    work.write("second.html", "<html><body><p>Second</p></body></html>");
    work.write(
        "third.html",
        "<head><style>@page{size:A4}</style></head><body><p>Third</p></body>",
    );

    for (name, inputs, expected_box, expected_texts) in [
        (
            "first-second.pdf",
            &["--file-scope", "first.html", "second.html"][..],
            "/MediaBox [0 0 419.",
            &["First", "Second"][..],
        ),
        (
            "second-first.pdf",
            &["--file-scope", "second.html", "first.html"][..],
            "/MediaBox [0 0 419.",
            &["Second", "First"][..],
        ),
        (
            "first-third.pdf",
            &["--file-scope", "first.html", "third.html"][..],
            "/MediaBox [0 0 595.",
            &["First", "Third"][..],
        ),
        (
            "build-first-second.pdf",
            &["build", "first.html", "second.html"][..],
            "/MediaBox [0 0 419.",
            &["First", "Second"][..],
        ),
    ] {
        let mut args = inputs.to_vec();
        args.extend_from_slice(&["-o", name, "--diagnostics=json"]);
        let out = work.run(&args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{name}: {stderr}");
        let pdf = std::fs::read(work.path(name)).expect("read output pdf");
        assert!(
            String::from_utf8_lossy(&pdf).contains(expected_box),
            "{name}: expected {expected_box}"
        );
        let plain = work.run(&[name, "-t", "plain"]);
        assert!(
            plain.status.success(),
            "{name} -t plain: {}",
            String::from_utf8_lossy(&plain.stderr)
        );
        let text_out = String::from_utf8_lossy(&plain.stdout);
        for text in expected_texts {
            assert!(
                text_out.contains(text),
                "{name}: expected paragraph text {text} in PDF plain text:\n{text_out}"
            );
        }
    }
}

#[test]
fn multi_file_style_order_preserves_input_order_across_head_and_raw_styles() {
    let work = Work::new("mixed-style-order");
    work.write(
        "early.html",
        "<html><body><style>@page{size:A5}</style><p>First</p></body></html>",
    );
    work.write(
        "late.html",
        "<html><head><style>@page{size:A4}</style></head><body><p>Last</p></body></html>",
    );
    work.write("early.md", "<style>@page{size:A5}</style>\n\nFirst\n");

    struct OrderCase<'a> {
        name: &'a str,
        prefix: &'a [&'a str],
        expected_box: &'a str,
        first_text: &'a str,
        second_text: &'a str,
    }

    let cases = [
        OrderCase {
            name: "file-scope-html-forward.pdf",
            prefix: &["--file-scope", "-f", "html", "early.html", "late.html"],
            expected_box: "/MediaBox [0 0 595.",
            first_text: "First",
            second_text: "Last",
        },
        OrderCase {
            name: "file-scope-html-raw-forward.pdf",
            prefix: &[
                "--file-scope",
                "-f",
                "html+raw_html",
                "early.html",
                "late.html",
            ],
            expected_box: "/MediaBox [0 0 595.",
            first_text: "First",
            second_text: "Last",
        },
        OrderCase {
            name: "build-html-forward.pdf",
            prefix: &["build", "-f", "html", "early.html", "late.html"],
            expected_box: "/MediaBox [0 0 595.",
            first_text: "First",
            second_text: "Last",
        },
        OrderCase {
            name: "build-html-raw-forward.pdf",
            prefix: &["build", "-f", "html+raw_html", "early.html", "late.html"],
            expected_box: "/MediaBox [0 0 595.",
            first_text: "First",
            second_text: "Last",
        },
        OrderCase {
            name: "direct-html-raw-forward.pdf",
            prefix: &["-f", "html+raw_html", "early.html", "late.html"],
            expected_box: "/MediaBox [0 0 595.",
            first_text: "First",
            second_text: "Last",
        },
        OrderCase {
            name: "file-scope-html-reverse.pdf",
            prefix: &["--file-scope", "-f", "html", "late.html", "early.html"],
            expected_box: "/MediaBox [0 0 419.",
            first_text: "Last",
            second_text: "First",
        },
        OrderCase {
            name: "file-scope-html-raw-reverse.pdf",
            prefix: &[
                "--file-scope",
                "-f",
                "html+raw_html",
                "late.html",
                "early.html",
            ],
            expected_box: "/MediaBox [0 0 419.",
            first_text: "Last",
            second_text: "First",
        },
        OrderCase {
            name: "build-html-reverse.pdf",
            prefix: &["build", "-f", "html", "late.html", "early.html"],
            expected_box: "/MediaBox [0 0 419.",
            first_text: "Last",
            second_text: "First",
        },
        OrderCase {
            name: "build-html-raw-reverse.pdf",
            prefix: &["build", "-f", "html+raw_html", "late.html", "early.html"],
            expected_box: "/MediaBox [0 0 419.",
            first_text: "Last",
            second_text: "First",
        },
        OrderCase {
            name: "direct-html-raw-reverse.pdf",
            prefix: &["-f", "html+raw_html", "late.html", "early.html"],
            expected_box: "/MediaBox [0 0 419.",
            first_text: "Last",
            second_text: "First",
        },
        OrderCase {
            name: "build-md-then-html.pdf",
            prefix: &["build", "early.md", "late.html"],
            expected_box: "/MediaBox [0 0 595.",
            first_text: "First",
            second_text: "Last",
        },
        OrderCase {
            name: "build-html-then-md.pdf",
            prefix: &["build", "late.html", "early.md"],
            expected_box: "/MediaBox [0 0 419.",
            first_text: "Last",
            second_text: "First",
        },
    ];

    for OrderCase {
        name,
        prefix,
        expected_box,
        first_text,
        second_text,
    } in cases
    {
        let mut args = prefix.to_vec();
        args.extend_from_slice(&["--diagnostics=json", "-o", name]);
        let out = work.run(&args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{name}: {stderr}");
        assert_eq!(
            stderr.trim(),
            "[]",
            "{name}: unexpected diagnostics: {stderr}"
        );
        let pdf = std::fs::read(work.path(name)).expect("read output pdf");
        let pdf_text = String::from_utf8_lossy(&pdf);
        assert!(
            pdf_text.contains(expected_box),
            "{name}: expected {expected_box}"
        );
        let plain = work.run(&[name, "-t", "plain"]);
        assert!(
            plain.status.success(),
            "{name} -t plain: {}",
            String::from_utf8_lossy(&plain.stderr)
        );
        let extracted = String::from_utf8_lossy(&plain.stdout);
        let pos_first = extracted.find(first_text).unwrap_or_else(|| {
            panic!("{name}: expected {first_text:?} in PDF plain text:\n{extracted}")
        });
        let pos_second = extracted.find(second_text).unwrap_or_else(|| {
            panic!("{name}: expected {second_text:?} in PDF plain text:\n{extracted}")
        });
        assert!(
            pos_first < pos_second,
            "{name}: expected {first_text:?} before {second_text:?} in:\n{extracted}"
        );
    }
}

#[test]
fn multi_file_shared_byte_cap_truncates_in_document_order_while_explicit_css_wins() {
    let work = Work::new("mixed-byte-cap");
    let full_comment = format!("/*{}*/", "x".repeat((1 << 20) - 4));
    work.write(
        "early-full.html",
        format!("<html><body><style>{full_comment}</style><p>First</p></body></html>"),
    );
    work.write(
        "late.html",
        "<html><head><style>@page{size:A4}</style></head><body><p>Last</p></body></html>",
    );
    work.write("override.css", "@page { size: A3; }\n");

    for (label, op) in [("file-scope", "--file-scope"), ("build", "build")] {
        let capped_name = format!("{label}-capped.pdf");
        let capped = work.run(&[
            op,
            "-f",
            "html+raw_html",
            "early-full.html",
            "late.html",
            "--diagnostics=json",
            "-o",
            &capped_name,
        ]);
        let capped_stderr = String::from_utf8_lossy(&capped.stderr);
        assert!(capped.status.success(), "{capped_name}: {capped_stderr}");
        let diagnostics: Vec<Value> = serde_json::from_str(&capped_stderr)
            .unwrap_or_else(|err| panic!("{capped_name}: expected JSON ({err}): {capped_stderr}"));
        assert!(
            diagnostics.iter().any(|d| {
                d["code"] == "W_PDF_CSS_IGNORED"
                    && d["message"]
                        .as_str()
                        .is_some_and(|m| m.contains("style sheet byte"))
            }),
            "{capped_name}: expected W_PDF_CSS_IGNORED byte warning, got {diagnostics:?}"
        );
        let capped_pdf = std::fs::read(work.path(&capped_name)).expect("read capped pdf");
        assert!(
            String::from_utf8_lossy(&capped_pdf).contains("/MediaBox [0 0 612 "),
            "{capped_name}: late head A4 after 1 MiB body CSS must be dropped (expected Letter)"
        );

        let strict_name = format!("{label}-strict.pdf");
        let strict = work.run(&[
            op,
            "-f",
            "html+raw_html",
            "early-full.html",
            "late.html",
            "--diagnostics=json",
            "-V",
            "pdf-css-strict=true",
            "-o",
            &strict_name,
        ]);
        assert!(
            !strict.status.success(),
            "{strict_name}: strict mode must fail on byte-cap truncation"
        );
        assert_eq!(strict.status.code(), Some(43), "{strict_name}: exit code");
        assert!(
            !work.path(&strict_name).exists(),
            "{strict_name}: strict failure must not write PDF"
        );
        let strict_stderr = String::from_utf8_lossy(&strict.stderr);
        assert!(
            strict_stderr.contains("E_PDF_CSS_IGNORED")
                && strict_stderr.contains("style sheet byte"),
            "{strict_name}: expected E_PDF_CSS_IGNORED byte error, got {strict_stderr}"
        );

        let override_name = format!("{label}-override.pdf");
        let overridden = work.run(&[
            op,
            "-f",
            "html+raw_html",
            "early-full.html",
            "late.html",
            "--css",
            "override.css",
            "--diagnostics=json",
            "-o",
            &override_name,
        ]);
        let override_stderr = String::from_utf8_lossy(&overridden.stderr);
        assert!(
            overridden.status.success(),
            "{override_name}: {override_stderr}"
        );
        let override_diags: Vec<Value> =
            serde_json::from_str(&override_stderr).unwrap_or_else(|err| {
                panic!("{override_name}: expected JSON ({err}): {override_stderr}")
            });
        assert!(
            override_diags.iter().any(|d| {
                d["code"] == "W_PDF_CSS_IGNORED"
                    && d["message"]
                        .as_str()
                        .is_some_and(|m| m.contains("style sheet byte"))
            }),
            "{override_name}: expected W_PDF_CSS_IGNORED byte warning, got {override_diags:?}"
        );
        let override_pdf = std::fs::read(work.path(&override_name)).expect("read override pdf");
        assert!(
            String::from_utf8_lossy(&override_pdf).contains("/MediaBox [0 0 841."),
            "{override_name}: explicit --css must still produce A3"
        );

        let reversed_name = format!("{label}-reversed.pdf");
        let reversed = work.run(&[
            op,
            "-f",
            "html+raw_html",
            "late.html",
            "early-full.html",
            "--diagnostics=json",
            "-o",
            &reversed_name,
        ]);
        let reversed_stderr = String::from_utf8_lossy(&reversed.stderr);
        assert!(
            reversed.status.success(),
            "{reversed_name}: {reversed_stderr}"
        );
        let rev_diags: Vec<Value> = serde_json::from_str(&reversed_stderr).unwrap_or_else(|err| {
            panic!("{reversed_name}: expected JSON ({err}): {reversed_stderr}")
        });
        assert!(
            rev_diags.iter().any(|d| {
                d["code"] == "W_PDF_CSS_IGNORED"
                    && d["message"]
                        .as_str()
                        .is_some_and(|m| m.contains("style sheet byte"))
            }),
            "{reversed_name}: expected W_PDF_CSS_IGNORED byte warning for truncated trailing body CSS, got {rev_diags:?}"
        );
        let reversed_pdf = std::fs::read(work.path(&reversed_name)).expect("read reversed pdf");
        assert!(
            String::from_utf8_lossy(&reversed_pdf).contains("/MediaBox [0 0 595."),
            "{reversed_name}: earlier head A4 must survive when later 1 MiB body CSS exceeds budget"
        );
    }
}

#[test]
fn multi_output_build_preserves_html_styles_and_truncation_state_across_reused_reads() {
    let work = Work::new("multi-output-reuse");
    let full_comment = format!("/*{}*/", "x".repeat((1 << 20) - 4));
    work.write("early.md", "<style>@page{size:A5}</style>\n\nFirst\n");
    work.write(
        "late.html",
        "<html><head><style>@page{size:A4}</style></head><body><p>Last</p></body></html>",
    );
    work.write(
        "full.md",
        format!("<style>{full_comment}</style>\n\nFirst\n"),
    );

    let two_pdfs = work.run(&[
        "build",
        "early.md",
        "late.html",
        "-o",
        "a.pdf",
        "-o",
        "b.pdf",
        "--diagnostics=json",
    ]);
    let two_stderr = String::from_utf8_lossy(&two_pdfs.stderr);
    assert!(two_pdfs.status.success(), "two PDFs failed: {two_stderr}");
    assert_eq!(two_stderr.trim(), "[]");
    for name in ["a.pdf", "b.pdf"] {
        let pdf = std::fs::read(work.path(name)).expect("read output pdf");
        assert!(
            String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 595."),
            "{name}: expected A4 MediaBox on reused read"
        );
        let plain = work.run(&[name, "-t", "plain"]);
        assert!(
            plain.status.success(),
            "{name} -t plain: {}",
            String::from_utf8_lossy(&plain.stderr)
        );
        let extracted = String::from_utf8_lossy(&plain.stdout);
        let pos_first = extracted
            .find("First")
            .unwrap_or_else(|| panic!("{name}: missing First in:\n{extracted}"));
        let pos_last = extracted
            .find("Last")
            .unwrap_or_else(|| panic!("{name}: missing Last in:\n{extracted}"));
        assert!(
            pos_first < pos_last,
            "{name}: expected First before Last in:\n{extracted}"
        );
    }

    let strict_reused = work.run(&[
        "build",
        "full.md",
        "late.html",
        "-V",
        "pdf-css-strict=true",
        "--diagnostics=json",
        "-o",
        "x.json",
        "-o",
        "reused.pdf",
    ]);
    assert!(
        !strict_reused.status.success(),
        "strict reused PDF must fail when truncated HTML styles are discarded"
    );
    assert_eq!(
        strict_reused.status.code(),
        Some(43),
        "strict reused PDF exit code"
    );
    assert!(
        !work.path("reused.pdf").exists(),
        "strict reused PDF failure must not write reused.pdf"
    );
    let strict_stderr = String::from_utf8_lossy(&strict_reused.stderr);
    assert!(
        strict_stderr.contains("E_PDF_CSS_IGNORED") && strict_stderr.contains("style sheet byte"),
        "expected E_PDF_CSS_IGNORED style sheet byte error on reused PDF, got {strict_stderr}"
    );

    let warn_reused = work.run(&[
        "build",
        "full.md",
        "late.html",
        "--diagnostics=json",
        "-o",
        "y.json",
        "-o",
        "reused-warn.pdf",
    ]);
    let warn_stderr = String::from_utf8_lossy(&warn_reused.stderr);
    assert!(
        warn_reused.status.success(),
        "non-strict reused PDF failed: {warn_stderr}"
    );
    let diagnostics: Vec<Value> = serde_json::from_str(&warn_stderr)
        .unwrap_or_else(|err| panic!("expected JSON diagnostics ({err}): {warn_stderr}"));
    assert!(
        diagnostics.iter().any(|d| {
            d["code"] == "W_PDF_CSS_IGNORED"
                && d["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("style sheet byte"))
        }),
        "expected W_PDF_CSS_IGNORED style sheet byte warning on reused PDF, got {diagnostics:?}"
    );
    let warn_pdf = std::fs::read(work.path("reused-warn.pdf")).expect("read reused-warn.pdf");
    assert!(
        String::from_utf8_lossy(&warn_pdf).contains("/MediaBox [0 0 612 "),
        "reused-warn.pdf must keep Letter MediaBox after 1 MiB cap"
    );
}

#[test]
fn truncated_blank_css_prefix_consumes_shared_budget_across_modes_and_joins() {
    let work = Work::new("blank-css-budget");
    let late_rule = "@page{size:A4}";
    let fill_comment = format!("/*{}*/", "x".repeat((1 << 20) - 4 - late_rule.len()));
    let spaces = " ".repeat(late_rule.len());
    work.write(
        "fill.html",
        format!("<html><head><style>{fill_comment}</style></head><body><p>First</p></body></html>"),
    );
    work.write(
        "middle-prefix.html",
        format!("<html><body><style>{spaces}@page{{size:A5}}</style><p>Middle</p></body></html>"),
    );
    work.write(
        "middle-blank.html",
        format!("<html><head><style>{spaces}</style></head><body><p>Middle</p></body></html>"),
    );
    work.write(
        "middle-screen-blank.html",
        format!(
            "<html><head><style media=\"screen\">{spaces}</style></head><body><p>Middle</p></body></html>"
        ),
    );
    work.write(
        "late.html",
        format!("<html><head><style>{late_rule}</style></head><body><p>Last</p></body></html>"),
    );

    for (op_label, op) in [("file-scope", "--file-scope"), ("build", "build")] {
        for format in ["html", "html+raw_html"] {
            for (mid_label, mid_file) in [
                ("prefix", "middle-prefix.html"),
                ("blank", "middle-blank.html"),
            ] {
                let out_name = format!("{op_label}-{format}-{mid_label}.pdf").replace('+', "_");
                let out = work.run(&[
                    op,
                    "-f",
                    format,
                    "fill.html",
                    mid_file,
                    "late.html",
                    "--diagnostics=json",
                    "-o",
                    &out_name,
                ]);
                let stderr = String::from_utf8_lossy(&out.stderr);
                assert!(out.status.success(), "{out_name}: {stderr}");
                let diagnostics: Vec<Value> = serde_json::from_str(&stderr)
                    .unwrap_or_else(|err| panic!("{out_name}: expected JSON ({err}): {stderr}"));
                assert!(
                    diagnostics.iter().any(|d| {
                        d["code"] == "W_PDF_CSS_IGNORED"
                            && d["message"]
                                .as_str()
                                .is_some_and(|m| m.contains("style sheet byte"))
                    }),
                    "{out_name}: expected W_PDF_CSS_IGNORED style sheet byte warning, got {diagnostics:?}"
                );
                let pdf = std::fs::read(work.path(&out_name)).expect("read cut pdf");
                assert!(
                    String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 612 "),
                    "{out_name}: expected Letter MediaBox after blank prefix consumed remaining budget"
                );
            }

            let screen_name = format!("{op_label}-{format}-screen.pdf").replace('+', "_");
            let screen_out = work.run(&[
                op,
                "-f",
                format,
                "fill.html",
                "middle-screen-blank.html",
                "late.html",
                "--diagnostics=json",
                "-o",
                &screen_name,
            ]);
            let screen_stderr = String::from_utf8_lossy(&screen_out.stderr);
            assert!(
                screen_out.status.success(),
                "{screen_name}: {screen_stderr}"
            );
            assert_eq!(
                screen_stderr.trim(),
                "[]",
                "{screen_name}: skipped media must not consume print budget"
            );
            let screen_pdf = std::fs::read(work.path(&screen_name)).expect("read screen pdf");
            assert!(
                String::from_utf8_lossy(&screen_pdf).contains("/MediaBox [0 0 595."),
                "{screen_name}: skipped screen media must leave budget for late A4"
            );
        }
    }
}

#[test]
fn html_stdin_supports_json_and_pdf_together_for_styled_and_unstyled_inputs() {
    let work = Work::new("stdin-multi-output");
    let unstyled = b"<p>Last</p>";
    let styled = b"<html><head><style>@page{size:A4}</style></head><body><p>Last</p></body></html>";

    for format in ["html", "html+raw_html"] {
        let fmt_slug = format.replace('+', "_");
        for (kind, input, expected_box) in [
            ("unstyled", &unstyled[..], "/MediaBox [0 0 612 "),
            ("styled", &styled[..], "/MediaBox [0 0 595."),
        ] {
            let json_name = format!("stdin-{fmt_slug}-{kind}.json");
            let pdf_name = format!("stdin-{fmt_slug}-{kind}.pdf");
            let out = work.run_with_stdin(
                &[
                    "-f",
                    format,
                    "--diagnostics=json",
                    "-o",
                    &json_name,
                    "-o",
                    &pdf_name,
                ],
                input,
            );
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                out.status.success(),
                "{format} {kind} multi-output stdin failed: {stderr}"
            );
            assert_eq!(stderr.trim(), "[]", "{format} {kind}: {stderr}");

            let single_json = work.run_with_stdin(&["-f", format, "-t", "json"], input);
            assert!(
                single_json.status.success(),
                "{format} {kind} single json failed: {}",
                String::from_utf8_lossy(&single_json.stderr)
            );
            let multi_json = std::fs::read(work.path(&json_name)).expect("read multi json");
            assert_eq!(
                multi_json, single_json.stdout,
                "{format} {kind}: multi-output JSON must be byte-identical to single-output JSON"
            );

            let pdf = std::fs::read(work.path(&pdf_name)).expect("read stdin pdf");
            assert!(
                String::from_utf8_lossy(&pdf).contains(expected_box),
                "{format} {kind}: expected {expected_box}"
            );
        }

        let unstyled_json =
            std::fs::read(work.path(&format!("stdin-{fmt_slug}-unstyled.json"))).expect("read");
        let styled_json =
            std::fs::read(work.path(&format!("stdin-{fmt_slug}-styled.json"))).expect("read");
        assert_eq!(
            styled_json, unstyled_json,
            "{format}: head <style> must not leak into Pandoc JSON output"
        );
    }
}

#[test]
fn configured_book_build_preserves_html_styles_across_cache_modes_and_chapter_order() {
    let work = Work::new("book-html-styles");
    std::fs::create_dir_all(work.path(".git")).expect("create .git root marker");
    work.write("plain.html", "<html><body><p>Plain</p></body></html>");
    work.write("early.md", "<style>@page{size:A5}</style>\n\nFirst\n");
    work.write(
        "early.html",
        "<html><body><style>@page{size:A5}</style><p>First</p></body></html>",
    );
    work.write(
        "late.html",
        "<html><head><style>@page{size:A4}</style></head><body><p>Last</p></body></html>",
    );

    let run_book_modes =
        |label: &str, yaml: &str, pdf_name: &str, expected_box: &str, expected_order: &[&str]| {
            let cfg = format!("{label}.yaml");
            let cache = format!("cache-{label}");
            work.write(&cfg, yaml);
            let mut summaries = Vec::new();
            for mode in ["cold", "warm", "off"] {
                let out_dir = format!("{label}-{mode}");
                let mut args = vec![
                    "build",
                    "--config",
                    &cfg,
                    "--cache-dir",
                    &cache,
                    "--output-dir",
                    &out_dir,
                    "--diagnostics=json",
                ];
                if mode == "off" {
                    args.push("--no-cache");
                }
                let out = work.run(&args);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let stdout = String::from_utf8_lossy(&out.stdout);
                assert!(
                    out.status.success(),
                    "{label} ({mode}) failed: stdout={stdout}\nstderr={stderr}"
                );
                let summary: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|err| {
                    panic!("{label} ({mode}): invalid JSON summary ({err}): {stdout}")
                });
                summaries.push(summary);

                let pdf_rel = format!("{out_dir}/{pdf_name}");
                let pdf = std::fs::read(work.path(&pdf_rel))
                    .unwrap_or_else(|err| panic!("{label} ({mode}): missing {pdf_rel}: {err}"));
                assert!(
                    String::from_utf8_lossy(&pdf).contains(expected_box),
                    "{label} ({mode}): expected {expected_box} in {pdf_rel}"
                );
                let plain = work.run(&[&pdf_rel, "-t", "plain"]);
                assert!(
                    plain.status.success(),
                    "{label} ({mode}) -t plain failed: {}",
                    String::from_utf8_lossy(&plain.stderr)
                );
                let extracted = String::from_utf8_lossy(&plain.stdout);
                let mut prev = None;
                for needle in expected_order {
                    let pos = extracted.find(needle).unwrap_or_else(|| {
                        panic!("{label} ({mode}): expected {needle:?} in:\n{extracted}")
                    });
                    if let Some(prev_pos) = prev {
                        assert!(
                            prev_pos < pos,
                            "{label} ({mode}): wrong chapter order in:\n{extracted}"
                        );
                    }
                    prev = Some(pos);
                }
            }
            summaries
        };

    let plain_summaries = run_book_modes(
        "plain-html",
        "from: html\nchapters:\n  - plain.html\ntargets:\n  - pdf\n",
        "plain.pdf",
        "/MediaBox [0 0 612 ",
        &["Plain"],
    );
    assert_eq!(
        plain_summaries[1]["cache"]["ast"]["hits"].as_u64(),
        Some(1),
        "unstyled HTML chapter should still hit the persistent AST cache on warm runs"
    );

    for format in ["html", "html+raw_html"] {
        let slug = format.replace('+', "_");
        run_book_modes(
            &format!("single-{slug}"),
            &format!("from: {format}\nchapters:\n  - late.html\ntargets:\n  - pdf\n"),
            "late.pdf",
            "/MediaBox [0 0 595.",
            &["Last"],
        );
        run_book_modes(
            &format!("pair-fwd-{slug}"),
            &format!(
                "title: Pair\nfrom: {format}\nchapters:\n  - early.html\n  - late.html\ntargets:\n  - pdf\n"
            ),
            "book.pdf",
            "/MediaBox [0 0 595.",
            &["First", "Last"],
        );
        run_book_modes(
            &format!("pair-rev-{slug}"),
            &format!(
                "title: Pair\nfrom: {format}\nchapters:\n  - late.html\n  - early.html\ntargets:\n  - pdf\n"
            ),
            "book.pdf",
            "/MediaBox [0 0 419.",
            &["Last", "First"],
        );
    }

    run_book_modes(
        "mixed-md-html-fwd",
        "title: Mixed\nchapters:\n  - early.md\n  - late.html\ntargets:\n  - pdf\n",
        "book.pdf",
        "/MediaBox [0 0 595.",
        &["First", "Last"],
    );
    run_book_modes(
        "mixed-md-html-rev",
        "title: Mixed\nchapters:\n  - late.html\n  - early.md\ntargets:\n  - pdf\n",
        "book.pdf",
        "/MediaBox [0 0 419.",
        &["Last", "First"],
    );
}

#[test]
fn configured_book_build_enforces_strict_css_budget_across_cache_modes() {
    let work = Work::new("book-html-strict-budget");
    std::fs::create_dir_all(work.path(".git")).expect("create .git root marker");
    let full_spaces = " ".repeat(1 << 20);
    let full_comment = format!("/*{}*/", "x".repeat((1 << 20) - 4));
    work.write(
        "over.html",
        format!(
            "<html><head><style>{full_spaces}@page{{size:A4}}</style></head><body><p>Last</p></body></html>"
        ),
    );
    work.write(
        "fill.html",
        format!("<html><head><style>{full_comment}</style></head><body><p>First</p></body></html>"),
    );
    work.write(
        "late.html",
        "<html><head><style>@page{size:A4}</style></head><body><p>Last</p></body></html>",
    );

    for format in ["html", "html+raw_html"] {
        let slug = format.replace('+', "_");
        for (case_label, yaml, pdf_name) in [
            (
                format!("single-strict-{slug}"),
                format!(
                    "from: {format}\nchapters:\n  - over.html\ntargets:\n  - pdf\nvariables:\n  pdf-css-strict: \"true\"\n"
                ),
                "over.pdf",
            ),
            (
                format!("multi-strict-{slug}"),
                format!(
                    "title: Capped\nfrom: {format}\nchapters:\n  - fill.html\n  - late.html\ntargets:\n  - pdf\nvariables:\n  pdf-css-strict: \"true\"\n"
                ),
                "book.pdf",
            ),
        ] {
            let cfg = format!("{case_label}.yaml");
            let cache = format!("cache-{case_label}");
            work.write(&cfg, yaml);
            for mode in ["cold", "warm", "off"] {
                let out_dir = format!("{case_label}-{mode}");
                let mut args = vec![
                    "build",
                    "--config",
                    &cfg,
                    "--cache-dir",
                    &cache,
                    "--output-dir",
                    &out_dir,
                    "--diagnostics=json",
                ];
                if mode == "off" {
                    args.push("--no-cache");
                }
                let out = work.run(&args);
                let stderr = String::from_utf8_lossy(&out.stderr);
                assert!(
                    !out.status.success(),
                    "{case_label} ({mode}) must fail under pdf-css-strict=true; stderr={stderr}"
                );
                assert!(
                    stderr.contains("style sheet byte"),
                    "{case_label} ({mode}) missing style sheet byte error in stderr:\n{stderr}"
                );
                assert!(
                    !work.path(&format!("{out_dir}/{pdf_name}")).exists(),
                    "{case_label} ({mode}) must not write {pdf_name} on strict failure"
                );
            }
        }

        let warn_cfg = format!("multi-warn-{slug}.yaml");
        let warn_cache = format!("cache-multi-warn-{slug}");
        work.write(
            &warn_cfg,
            format!(
                "title: Capped\nfrom: {format}\nchapters:\n  - fill.html\n  - late.html\ntargets:\n  - pdf\n"
            ),
        );
        for mode in ["cold", "warm", "off"] {
            let out_dir = format!("multi-warn-{slug}-{mode}");
            let mut args = vec![
                "build",
                "--config",
                &warn_cfg,
                "--cache-dir",
                &warn_cache,
                "--output-dir",
                &out_dir,
                "--diagnostics=json",
            ];
            if mode == "off" {
                args.push("--no-cache");
            }
            let out = work.run(&args);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                out.status.success(),
                "multi-warn-{slug} ({mode}) failed: {stderr}"
            );
            assert!(
                stderr.contains("W_PDF_CSS_IGNORED") && stderr.contains("style sheet byte"),
                "multi-warn-{slug} ({mode}) missing style sheet byte warning:\n{stderr}"
            );
            let pdf =
                std::fs::read(work.path(&format!("{out_dir}/book.pdf"))).expect("read book.pdf");
            assert!(
                !String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 595."),
                "multi-warn-{slug} ({mode}) must not apply late A4 past the shared 1 MiB budget"
            );
        }
    }
}

#[test]
fn convert_bytes_and_x_include_preserve_html_head_styles_for_pdf() {
    for from in ["html", "html+raw_html"] {
        let styled_html =
            "<html><head><style>@page{size:A4}</style></head><body><p>Styled</p></body></html>";
        let same_body_plain = "<html><body><p>Styled</p></body></html>";
        let mut ctx = weavon::Context::pure().with_compat(weavon::CompatMode::Native);
        let mut steps = weavon::pipeline::PipelineOptions::new(weavon::CompatMode::Native, "plain");
        steps.from = Some(from.to_owned());
        let plain_opts = weavon::WriterOptions::default();

        let (unrelated, unrelated_styles, unrelated_truncated) =
            weavon::pipeline::convert_bytes_with_html_styles(
                same_body_plain.as_bytes(),
                Some("plain.html"),
                &steps,
                &mut ctx,
            )
            .expect("convert_bytes_with_html_styles plain");
        assert!(unrelated_styles.is_empty() && !unrelated_truncated);

        let clean = weavon_pdf::write_embedded_pdf_from_writer_options(
            &unrelated.document,
            &plain_opts,
            &mut ctx,
        )
        .expect("write clean unrelated PDF");
        assert!(
            String::from_utf8_lossy(&clean).contains("/MediaBox [0 0 612 "),
            "{from}: clean unrelated PDF must be Letter"
        );

        let (styled, styled_css, styled_truncated) =
            weavon::pipeline::convert_bytes_with_html_styles(
                styled_html.as_bytes(),
                Some("styled.html"),
                &steps,
                &mut ctx,
            )
            .expect("convert_bytes_with_html_styles styled");
        assert!(ctx.html_head_styles().is_empty() && !ctx.html_head_styles_truncated());

        let before_styled = weavon_pdf::write_embedded_pdf_from_writer_options(
            &unrelated.document,
            &plain_opts,
            &mut ctx,
        )
        .expect("write unrelated before styled");
        assert!(
            String::from_utf8_lossy(&before_styled).contains("/MediaBox [0 0 612 "),
            "{from}: unrelated PDF before styled must stay Letter even with identical body"
        );

        let pdf = ctx
            .with_html_head_styles(styled_css, styled_truncated, |ctx| {
                weavon_pdf::write_embedded_pdf_from_writer_options(
                    &styled.document,
                    &plain_opts,
                    ctx,
                )
            })
            .expect("write embedded PDF with scoped styles");
        assert!(
            String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 595."),
            "{from}: scoped styles must apply HTML <head><style>"
        );
        assert!(ctx.html_head_styles().is_empty() && !ctx.html_head_styles_truncated());

        let after_styled = weavon_pdf::write_embedded_pdf_from_writer_options(
            &unrelated.document,
            &plain_opts,
            &mut ctx,
        )
        .expect("write unrelated after styled");
        assert!(
            String::from_utf8_lossy(&after_styled).contains("/MediaBox [0 0 612 "),
            "{from}: unrelated PDF after styled must stay Letter"
        );

        let over_html = format!(
            "<html><head><style>{}@page{{size:A4}}</style></head><body><p>Over</p></body></html>",
            " ".repeat(1 << 20)
        );
        let (over_result, over_css, over_truncated) =
            weavon::pipeline::convert_bytes_with_html_styles(
                over_html.as_bytes(),
                Some("over.html"),
                &steps,
                &mut ctx,
            )
            .expect("convert_bytes_with_html_styles over-budget");
        assert!(ctx.html_head_styles().is_empty() && !ctx.html_head_styles_truncated());

        let mut strict_opts = weavon::WriterOptions::default();
        strict_opts
            .variables
            .insert("pdf-css-strict", weavon_templates::Val::text("true"));

        let strict_unrelated_before = weavon_pdf::write_embedded_pdf_from_writer_options(
            &unrelated.document,
            &strict_opts,
            &mut ctx,
        )
        .expect("strict unrelated PDF after over-limit conversion must succeed");
        assert!(
            String::from_utf8_lossy(&strict_unrelated_before).contains("/MediaBox [0 0 612 "),
            "{from}: strict unrelated PDF must stay Letter"
        );

        let strict_err = ctx
            .with_html_head_styles(over_css, over_truncated, |ctx| {
                weavon_pdf::write_embedded_pdf_from_writer_options(
                    &over_result.document,
                    &strict_opts,
                    ctx,
                )
            })
            .expect_err("scoped strict embedded PDF must reject truncated CSS");
        assert!(
            strict_err.to_string().contains("style sheet byte"),
            "{from}: expected style sheet byte error, got {strict_err}"
        );
        assert!(ctx.html_head_styles().is_empty() && !ctx.html_head_styles_truncated());

        let strict_unrelated_after = weavon_pdf::write_embedded_pdf_from_writer_options(
            &unrelated.document,
            &strict_opts,
            &mut ctx,
        )
        .expect("strict unrelated PDF after failed strict render must succeed");
        assert!(
            String::from_utf8_lossy(&strict_unrelated_after).contains("/MediaBox [0 0 612 "),
            "{from}: strict unrelated PDF after failed strict render must stay Letter"
        );
    }

    let work = Work::new("html-x-include");
    std::fs::create_dir_all(work.path(".git")).expect("create .git root marker");
    work.write("snippet.html", "<html><body><p>Included</p></body></html>");
    work.write(
        "main.html",
        "<html><head><style>@page{size:A4}</style></head><body><p>!include snippet.html</p><p>After</p></body></html>",
    );
    work.write(
        "weavon.yaml",
        "from: html\nchapters:\n  - main.html\ntargets:\n  - pdf\n",
    );
    let out = work.run(&[
        "build",
        "--config",
        "weavon.yaml",
        "--no-cache",
        "--output-dir",
        "out",
        "--diagnostics=json",
    ]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "x_include HTML book failed: {stderr}");
    let pdf = std::fs::read(work.path("out/main.pdf")).expect("read out/main.pdf");
    assert!(
        String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 595."),
        "x_include of an HTML snippet must not clear parent <head><style>"
    );
    let plain = work.run(&["out/main.pdf", "-t", "plain"]);
    assert!(
        plain.status.success(),
        "out/main.pdf -t plain failed: {}",
        String::from_utf8_lossy(&plain.stderr)
    );
    let extracted = String::from_utf8_lossy(&plain.stdout);
    assert!(
        extracted.contains("Included") && extracted.contains("After"),
        "expected included snippet and following paragraph in PDF:\n{extracted}"
    );
}

#[test]
fn convert_bytes_does_not_leak_html_styles_to_unrelated_pdf_writes() {
    for from in ["html", "html+raw_html"] {
        let mut ctx = weavon::Context::pure().with_compat(weavon::CompatMode::Native);
        let mut steps = weavon::pipeline::PipelineOptions::new(weavon::CompatMode::Native, "plain");
        steps.from = Some(from.to_owned());

        let unrelated = weavon::pipeline::convert_bytes(
            b"<p>Unrelated</p>",
            Some("plain.html"),
            &steps,
            &mut ctx,
        )
        .expect("convert unrelated HTML")
        .document;
        let opts = weavon::WriterOptions::default();

        let clean = weavon_pdf::write_embedded_pdf_from_writer_options(&unrelated, &opts, &mut ctx)
            .expect("write clean PDF");
        assert!(
            String::from_utf8_lossy(&clean).contains("/MediaBox [0 0 612 "),
            "{from}: clean write must be Letter"
        );

        let styled = weavon::pipeline::convert_bytes(
            b"<head><style>@page{size:A4}</style></head><body><p>Styled</p></body>",
            Some("styled.html"),
            &steps,
            &mut ctx,
        )
        .expect("convert styled HTML")
        .document;
        assert!(
            ctx.html_head_styles().is_empty() && !ctx.html_head_styles_truncated(),
            "{from}: convert_bytes must clear HTML head styles on exit"
        );

        let first = weavon_pdf::write_embedded_pdf_from_writer_options(&unrelated, &opts, &mut ctx)
            .expect("write unrelated before styled");
        assert!(
            String::from_utf8_lossy(&first).contains("/MediaBox [0 0 612 "),
            "{from}: unrelated PDF before styled must stay Letter"
        );

        let direct = weavon_pdf::write_embedded_pdf(
            &unrelated,
            &weavon_pdf::EmbeddedPdfOptions::default(),
            &mut ctx,
        )
        .expect("write_embedded_pdf unrelated after convert_bytes");
        assert!(
            String::from_utf8_lossy(&direct).contains("/MediaBox [0 0 612 "),
            "{from}: write_embedded_pdf on unrelated doc must stay Letter"
        );

        let _ = weavon_pdf::write_embedded_pdf_from_writer_options(&styled, &opts, &mut ctx)
            .expect("write styled doc");

        let after = weavon_pdf::write_embedded_pdf_from_writer_options(&unrelated, &opts, &mut ctx)
            .expect("write unrelated after styled");
        assert!(
            String::from_utf8_lossy(&after).contains("/MediaBox [0 0 612 "),
            "{from}: unrelated PDF after styled must stay Letter"
        );

        let over_html = format!(
            "<head><style>{}@page{{size:A4}}</style></head><body>Over</body>",
            " ".repeat(1 << 20)
        );
        let _ = weavon::pipeline::convert_bytes(
            over_html.as_bytes(),
            Some("over.html"),
            &steps,
            &mut ctx,
        )
        .expect("convert over-limit HTML");
        assert!(
            !ctx.html_head_styles_truncated(),
            "{from}: convert_bytes must clear HTML truncation flag on exit"
        );

        let mut strict_opts = weavon::WriterOptions::default();
        strict_opts
            .variables
            .insert("pdf-css-strict", weavon_templates::Val::text("true"));
        let strict_unrelated =
            weavon_pdf::write_embedded_pdf_from_writer_options(&unrelated, &strict_opts, &mut ctx)
                .expect("strict PDF on unrelated doc after over-limit convert_bytes must succeed");
        assert!(
            String::from_utf8_lossy(&strict_unrelated).contains("/MediaBox [0 0 612 "),
            "{from}: strict unrelated PDF must stay Letter"
        );

        let reset_doc = weavon::pipeline::convert_bytes(
            b"<p>Unrelated</p>",
            Some("plain2.html"),
            &steps,
            &mut ctx,
        )
        .expect("reconvert unrelated HTML")
        .document;
        let reset =
            weavon_pdf::write_embedded_pdf_from_writer_options(&reset_doc, &strict_opts, &mut ctx)
                .expect("strict PDF after new conversion");
        assert!(
            String::from_utf8_lossy(&reset).contains("/MediaBox [0 0 612 "),
            "{from}: reset unrelated PDF must stay Letter"
        );
    }
}

#[path = "html_style_pdf/order.rs"]
mod order;
