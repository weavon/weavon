//! End-to-end integration tests for v0.3.0 Feature 7:
//! - PDF Assembly (`--pdf-prepend` / `--pdf-append`) + sandbox enforcement
//! - Diagonal Watermarks (`--pdf-watermark`) & Bates Numbering (`--pdf-bates`)
//! - Built-in PDF/A-2u & PDF/UA-1 Compliance Checks (`--pdf-check`)
//! - Deep Redaction Verification (`weavon redact --verify`) on Markdown, DOCX, and PDF
//! - <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> compat-mode rejection of all new native flags

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "integration tests assert directly on command outputs and fixtures"
)]

use std::path::PathBuf;
use std::process::{Command, Stdio};

use weavon::redact::RedactOptions;
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};
use weavon_cli::subcommands::redact::verify_redacted_output;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("weavon-feat7-{name}-{}", std::process::id()));
        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::create_dir_all(dir.join(".git")).expect("create work dir");
        Self(dir)
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(path, bytes).expect("write fixture");
    }

    fn read(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.path(rel)).expect("read output")
    }

    fn run(&self, args: &[&str]) -> RunOut {
        let out = Command::new(WEAVON)
            .args(args)
            .current_dir(&self.0)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.0.join(".home"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("spawn weavon");
        RunOut {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct RunOut {
    code: i32,
    stdout: String,
    stderr: String,
}

fn png_crc(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 12);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_in = Vec::with_capacity(4 + data.len());
    crc_in.extend_from_slice(kind);
    crc_in.extend_from_slice(data);
    out.extend_from_slice(&png_crc(&crc_in).to_be_bytes());
    out
}

/// Builds a valid 1x1 RGB PNG containing a `tEXt` chunk with a secret comment.
fn sample_png_with_text(secret: &str) -> Vec<u8> {
    use std::io::Write as _;
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&1u32.to_be_bytes()); // width
    ihdr.extend_from_slice(&1u32.to_be_bytes()); // height
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));

    let text_payload = format!("Author\0{secret}");
    png.extend_from_slice(&png_chunk(b"tEXt", text_payload.as_bytes()));

    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&[0, 255, 0, 0]).unwrap();
    let idat = enc.finish().unwrap();
    png.extend_from_slice(&png_chunk(b"IDAT", &idat));
    png.extend_from_slice(&png_chunk(b"IEND", &[]));
    png
}

/// Builds a valid minimal baseline JPEG containing an APP1 EXIF segment with secret text.
fn sample_jpeg_with_exif(secret: &str) -> Vec<u8> {
    let mut jpg = vec![0xFF, 0xD8]; // SOI
    // APP1 EXIF segment
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(secret.as_bytes());
    let app1_len = (app1.len() + 2) as u16;
    jpg.extend_from_slice(&[0xFF, 0xE1]);
    jpg.extend_from_slice(&app1_len.to_be_bytes());
    jpg.extend_from_slice(&app1);
    // DQT
    let mut dqt = vec![0x00];
    dqt.extend_from_slice(&[1u8; 64]);
    jpg.extend_from_slice(&[0xFF, 0xDB]);
    jpg.extend_from_slice(&((dqt.len() + 2) as u16).to_be_bytes());
    jpg.extend_from_slice(&dqt);
    // SOF0 (1x1 grayscale, 1 component)
    let sof0 = [8u8, 0, 1, 0, 1, 1, 1, 0x11, 0];
    jpg.extend_from_slice(&[0xFF, 0xC0]);
    jpg.extend_from_slice(&((sof0.len() + 2) as u16).to_be_bytes());
    jpg.extend_from_slice(&sof0);
    // DHT (DC table 0)
    let mut dht = vec![0x00];
    let mut counts = [0u8; 16];
    counts[0] = 1;
    dht.extend_from_slice(&counts);
    dht.push(0x00);
    jpg.extend_from_slice(&[0xFF, 0xC4]);
    jpg.extend_from_slice(&((dht.len() + 2) as u16).to_be_bytes());
    jpg.extend_from_slice(&dht);
    // SOS (1 component) + minimal entropy data + EOI
    let sos = [1u8, 1, 0x00, 0, 63, 0];
    jpg.extend_from_slice(&[0xFF, 0xDA]);
    jpg.extend_from_slice(&((sos.len() + 2) as u16).to_be_bytes());
    jpg.extend_from_slice(&sos);
    jpg.extend_from_slice(&[0x00, 0x7F]);
    jpg.extend_from_slice(&[0xFF, 0xD9]);
    jpg
}

fn build_synthetic_pdf(header: &str, objects: &[&str], trailer_extra: &str) -> Vec<u8> {
    let mut pdf = format!("{header}\n").into_bytes();
    let mut offsets = Vec::new();
    for (idx, body) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", idx + 1).as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for off in offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R{trailer_extra} >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    pdf
}

/// Injects tracked changes, comments, author/company metadata, and tagged JPEG/PNG images
/// into a freshly generated DOCX archive for testing deep DOCX redaction.
fn inject_docx_revisions_comments_and_metadata(
    base_docx: &[u8],
    png: &[u8],
    jpg: &[u8],
) -> Vec<u8> {
    let mut archive = Archive::open(base_docx, ArchiveLimits::default()).unwrap();
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut writer = ArchiveWriter::new();
    for name in names {
        let data = archive.read(&name).unwrap().unwrap();
        let replaced = match name.as_str() {
            "word/document.xml" => {
                let xml = String::from_utf8(data).unwrap();
                let injected = concat!(
                    r#"<w:p>"#,
                    r#"<w:ins w:id="10" w:author="Jane SecretAuthor" w:date="2026-01-01T00:00:00Z"><w:r><w:t>Inserted public note. </w:t></w:r></w:ins>"#,
                    r#"<w:del w:id="11" w:author="Jane SecretAuthor" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>DeletedSecretClause99</w:delText></w:r></w:del>"#,
                    r#"<w:commentRangeStart w:id="1"/><w:r><w:t>Reviewed text.</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r></w:p>"#
                );
                xml.replacen("</w:body>", &format!("{injected}</w:body>"), 1)
                    .into_bytes()
            }
            "word/comments.xml" => concat!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
                r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
                r#"<w:comment w:id="1" w:author="ReviewerBob" w:date="2026-01-01T00:00:00Z">"#,
                r#"<w:p><w:r><w:t>HiddenCommentLeak77</w:t></w:r></w:p></w:comment></w:comments>"#
            )
            .as_bytes()
            .to_vec(),
            "docProps/core.xml" => concat!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
                r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" "#,
                r#"xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/">"#,
                r#"<dc:title>Confidential Memo</dc:title>"#,
                r#"<dc:creator>Jane SecretAuthor</dc:creator>"#,
                r#"<cp:lastModifiedBy>Bob LastEditor</cp:lastModifiedBy>"#,
                r#"</cp:coreProperties>"#
            )
            .as_bytes()
            .to_vec(),
            "docProps/app.xml" => concat!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
                r#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties">"#,
                r#"<Company>SecretCorp Holdings</Company><Manager>ExecMgr42</Manager></Properties>"#
            )
            .as_bytes()
            .to_vec(),
            _ => data,
        };
        writer.write_deflated(&name, &replaced).unwrap();
    }
    writer
        .write_deflated("word/media/exif_photo.jpg", jpg)
        .unwrap();
    writer
        .write_deflated("word/media/text_chart.png", png)
        .unwrap();
    writer.finish().unwrap()
}

#[test]
fn cli_pdf_assembly_watermark_bates_check_and_sandbox() {
    let w = Work::new("assembly-cli");

    // 1. Generate a 2-page cover PDF and two 1-page exhibit PDFs via embedded engine.
    w.write(
        "cover.md",
        b"---\ntitle: Cover\n---\n\nCOVER_ONE\n\n::: {.pb}\nCOVER_TWO\n:::\n",
    );
    w.write("pb.css", b".pb { break-before: page; }\n");
    let r = w.run(&[
        "cover.md",
        "--pdf-engine=embedded",
        "-V",
        "pdf-css=pb.css",
        "-o",
        "cover.pdf",
    ]);
    assert_eq!(r.code, 0, "cover stderr: {}", r.stderr);

    w.write("ex1.md", b"---\ntitle: Exhibit A\n---\n\nEXHIBIT_ALPHA\n");
    let r = w.run(&["ex1.md", "--pdf-engine=embedded", "-o", "ex1.pdf"]);
    assert_eq!(r.code, 0, "ex1 stderr: {}", r.stderr);

    w.write("ex2.md", b"---\ntitle: Exhibit B\n---\n\nEXHIBIT_BETA\n");
    let r = w.run(&["ex2.md", "--pdf-engine=embedded", "-o", "ex2.pdf"]);
    assert_eq!(r.code, 0, "ex2 stderr: {}", r.stderr);

    // 2. Assemble Cover (2p) + Body (1p) + Ex1 (1p) + Ex2 (1p) = 5 pages with watermark, Bates, and --pdf-check!
    w.write(
        "brief.md",
        b"---\ntitle: Closing Brief\nlang: en-US\n---\n\n# Argument\n\nBODY_ARGUMENT_TEXT\n",
    );
    let r = w.run(&[
        "brief.md",
        "--pdf-engine=embedded",
        "--pdf-prepend=cover.pdf",
        "--pdf-append=ex1.pdf",
        "--pdf-append=ex2.pdf",
        "--pdf-watermark=CONFIDENTIAL",
        "--pdf-bates=EXH-0001",
        "--pdf-check=pdfa-2u",
        "-o",
        "assembled.pdf",
    ]);
    assert_eq!(r.code, 0, "assemble failed: {}", r.stderr);
    assert!(
        r.stderr.contains("PASS"),
        "expected PASS in stderr: {}",
        r.stderr
    );

    let assembled = w.read("assembled.pdf");
    let surface = weavon_pdf::extract_pdf_audit_surface(&assembled).unwrap();
    assert_eq!(surface.page_count, 5);
    let expected = [
        (1, "COVER_ONE", "EXH-0001"),
        (2, "COVER_TWO", "EXH-0002"),
        (3, "BODY_ARGUMENT_TEXT", "EXH-0003"),
        (4, "EXHIBIT_ALPHA", "EXH-0004"),
        (5, "EXHIBIT_BETA", "EXH-0005"),
    ];
    for (p, marker, bates) in expected {
        let (_, text) = &surface.page_texts[p - 1];
        assert!(text.contains(marker), "page {p} missing {marker}: {text}");
        assert!(text.contains(bates), "page {p} missing {bates}: {text}");
        assert!(
            text.contains("CONFIDENTIAL"),
            "page {p} missing watermark: {text}"
        );
    }

    // 3. Sandbox mode: caller-specified regular file succeeds; directory and symlink are rejected.
    let sb_ok = w.run(&[
        "--sandbox",
        "brief.md",
        "--pdf-engine=embedded",
        "--pdf-prepend=cover.pdf",
        "--pdf-append=ex1.pdf",
        "-o",
        "sandbox_ok.pdf",
    ]);
    assert_eq!(
        sb_ok.code, 0,
        "sandbox regular file failed: {}",
        sb_ok.stderr
    );

    std::fs::create_dir_all(w.path("adir")).unwrap();
    let sb_dir = w.run(&[
        "--sandbox",
        "brief.md",
        "--pdf-engine=embedded",
        "--pdf-prepend=adir",
        "-o",
        "sandbox_dir.pdf",
    ]);
    assert_ne!(
        sb_dir.code, 0,
        "directory must be rejected for --pdf-prepend"
    );

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(w.path("cover.pdf"), w.path("cover_link.pdf")).unwrap();
        let sb_link = w.run(&[
            "--sandbox",
            "brief.md",
            "--pdf-engine=embedded",
            "--pdf-prepend=cover_link.pdf",
            "-o",
            "sandbox_link.pdf",
        ]);
        assert_ne!(
            sb_link.code, 0,
            "symlink must be rejected for --pdf-prepend under --sandbox"
        );
        assert!(
            sb_link.stderr.contains("symbolic links"),
            "unexpected stderr: {}",
            sb_link.stderr
        );
    }

    // 4. Document YAML frontmatter MUST NOT be able to smuggle pdf-prepend / pdf-append!
    w.write(
        "smuggle.md",
        b"---\ntitle: Untrusted\npdf-prepend: cover.pdf\npdf-append: ex1.pdf\n---\n\nONLY_BODY\n",
    );
    let r = w.run(&[
        "--sandbox",
        "smuggle.md",
        "--pdf-engine=embedded",
        "-o",
        "smuggle.pdf",
    ]);
    assert_eq!(r.code, 0, "smuggle stderr: {}", r.stderr);
    let smuggle_surface = weavon_pdf::extract_pdf_audit_surface(&w.read("smuggle.pdf")).unwrap();
    assert_eq!(
        smuggle_surface.page_count, 1,
        "YAML frontmatter pdf-prepend/pdf-append must be ignored"
    );
}

#[test]
fn cli_pdf_check_passes_valid_and_fails_non_compliant_pdfs() {
    let w = Work::new("pdf-check-cli");
    w.write(
        "doc.md",
        b"---\ntitle: Accessible Archive\nlang: en\n---\n\nHello world.\n",
    );

    // Passes --pdf-check=pdfa-2u and --pdf-check=pdfua-1
    let r = w.run(&[
        "doc.md",
        "--pdf-engine=embedded",
        "--pdf-standard=a-2u",
        "--pdf-check=pdfa-2u",
        "-o",
        "a2u.pdf",
    ]);
    assert_eq!(r.code, 0, "a2u check failed: {}", r.stderr);

    let r_fail = w.run(&[
        "doc.md",
        "--pdf-engine=embedded",
        "--pdf-standard=none",
        "--pdf-check=pdfua-1",
        "-o",
        "no_claim.pdf",
    ]);
    assert_ne!(
        r_fail.code, 0,
        "output without the claim must fail --pdf-check=pdfua-1"
    );
    assert!(
        r_fail.stderr.contains("pdfua.xmp_metadata"),
        "{}",
        r_fail.stderr
    );

    // Standalone `--pdf-check` on an existing synthetic non-compliant PDF exits non-zero
    let bad_pdf = build_synthetic_pdf(
        "%PDF-1.4",
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        ],
        "",
    );
    w.write("bad.pdf", &bad_pdf);
    let r_bad = w.run(&["--pdf-check", "bad.pdf"]);
    assert_ne!(
        r_bad.code, 0,
        "non-compliant PDF must fail standalone --pdf-check"
    );
    // The report is the output of the check, so a failing check still writes
    // it to stdout instead of leaving stdout empty.
    assert!(r_bad.stdout.contains("FAIL"), "{}", r_bad.stdout);
    assert!(
        r_bad.stdout.contains("pdfa.fonts_embedded"),
        "{}",
        r_bad.stdout
    );
    assert!(
        r_bad.stderr.contains("pdfa.fonts_embedded"),
        "{}",
        r_bad.stderr
    );
    assert!(
        r_bad.stderr.contains("pdfa.output_intents"),
        "{}",
        r_bad.stderr
    );
    assert!(r_bad.stderr.contains("pdfua.lang"), "{}", r_bad.stderr);

    // Standalone `--pdf-check=pdfa-2u` on valid a2u.pdf passes with exit 0
    let r_ok = w.run(&["--pdf-check=pdfa-2u", "a2u.pdf"]);
    assert_eq!(
        r_ok.code, 0,
        "valid a2u.pdf failed standalone check: {}",
        r_ok.stderr
    );
    assert!(r_ok.stdout.contains("PASS"), "{}", r_ok.stdout);
}

#[test]
fn cli_redact_verify_markdown_docx_and_pdf_and_catches_injected_leaks() {
    let w = Work::new("redact-verify");
    let png = sample_png_with_text("PngSecretCreator99");
    let jpg = sample_jpeg_with_exif("JpegExifGpsSecret88");
    w.write("chart.png", &png);
    w.write("photo.jpg", &jpg);

    // 1. Markdown redaction with --verify (passes)
    w.write(
        "memo.md",
        b"---\ntitle: Case Memo\nauthor: Alice SecretAuthor\n---\n\nContact alice@example.com or SSN 123-45-6789 regarding Project Falcon.\n\n![Chart](chart.png)\n![Photo](photo.jpg)\n",
    );
    let r_md = w.run(&[
        "redact",
        "memo.md",
        "--term",
        "Project Falcon",
        "--verify",
        "--report=json",
        "-o",
        "memo_redacted.md",
    ]);
    assert_eq!(r_md.code, 0, "md redact --verify failed: {}", r_md.stderr);
    assert!(r_md.stdout.contains("\"passed\":true"), "{}", r_md.stdout);

    // 2. CLI --verify fails with non-zero exit when a leak is injected via --replacement!
    let r_leak = w.run(&[
        "redact",
        "memo.md",
        "--term",
        "Project Falcon",
        "--replacement",
        "still.leaked@example.com",
        "--verify",
        "-o",
        "memo_leaked.md",
    ]);
    assert_ne!(
        r_leak.code, 0,
        "CLI --verify must fail non-zero when an unredacted email remains in output"
    );
    assert!(r_leak.stderr.contains("FAIL"), "{}", r_leak.stderr);
    assert!(r_leak.stderr.contains("EMAIL"), "{}", r_leak.stderr);

    // 3. DOCX with tracked changes (<w:ins>/<w:del>), comments, author/creator/lastModifiedBy/Company
    //    metadata, and EXIF/tEXt images -> weavon redact --verify strips everything and passes!
    let r_base = w.run(&["memo.md", "-o", "input.docx"]);
    assert_eq!(r_base.code, 0, "build base docx failed: {}", r_base.stderr);
    let dirty_docx = inject_docx_revisions_comments_and_metadata(&w.read("input.docx"), &png, &jpg);
    w.write("dirty.docx", &dirty_docx);

    let r_docx = w.run(&[
        "redact",
        "dirty.docx",
        "--term",
        "Project Falcon",
        "--verify",
        "-o",
        "clean.docx",
    ]);
    assert_eq!(
        r_docx.code, 0,
        "docx redact --verify failed: {}",
        r_docx.stderr
    );
    assert!(
        r_docx.stdout.contains("Verification: PASS"),
        "{}",
        r_docx.stdout
    );

    // Confirm dirty.docx itself FAILS verify_redacted_output on revisions, comments, metadata, and images!
    let dirty_report = verify_redacted_output(
        &dirty_docx,
        "docx",
        &RedactOptions {
            terms: vec!["Project Falcon".into()],
            ..RedactOptions::default()
        },
        &[
            "DeletedSecretClause99".into(),
            "HiddenCommentLeak77".into(),
            "Project Falcon".into(),
        ],
        &["Jane SecretAuthor".into(), "Bob LastEditor".into()],
    )
    .unwrap();
    assert!(!dirty_report.passed, "dirty DOCX must fail verification");
    let cats: Vec<&str> = dirty_report
        .leaks
        .iter()
        .map(|l| l.category.as_str())
        .collect();
    assert!(cats.contains(&"DOCX_REVISION"), "cats={cats:?}");
    assert!(cats.contains(&"DOCX_COMMENT"), "cats={cats:?}");
    assert!(cats.contains(&"DOCX_METADATA"), "cats={cats:?}");
    assert!(cats.contains(&"IMAGE_METADATA"), "cats={cats:?}");

    let r_pdf = w.run(&[
        "redact",
        "memo.md",
        "--term",
        "Project Falcon",
        "--verify",
        "-o",
        "clean.pdf",
    ]);
    assert_eq!(
        r_pdf.code, 0,
        "pdf redact --verify failed: {}",
        r_pdf.stderr
    );
    assert!(
        r_pdf.stdout.contains("Verification: PASS"),
        "{}",
        r_pdf.stdout
    );

    // Proving PDF verifier catches an artificially injected leak in /ActualText and /Info!
    let leaked_stream = "/Span << /ActualText (Project Falcon) >> BDC BT (ok) Tj ET EMC";
    let stream_obj = format!(
        "<< /Length {} >>\nstream\n{leaked_stream}\nendstream",
        leaked_stream.len()
    );
    let leaked_pdf = build_synthetic_pdf(
        "%PDF-1.7",
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
            &stream_obj,
            "<< /Author (Alice SecretAuthor) >>",
        ],
        " /Info 5 0 R",
    );
    let pdf_leak_report = verify_redacted_output(
        &leaked_pdf,
        "pdf",
        &RedactOptions {
            terms: vec!["Project Falcon".into()],
            ..RedactOptions::default()
        },
        &["Project Falcon".into()],
        &["Alice SecretAuthor".into()],
    )
    .unwrap();
    assert!(!pdf_leak_report.passed, "leaked PDF must fail verification");
    assert!(
        pdf_leak_report
            .leaks
            .iter()
            .any(|l| l.location.contains("ActualText")),
        "expected /ActualText leak, got: {:?}",
        pdf_leak_report.leaks
    );
    assert!(
        pdf_leak_report
            .leaks
            .iter()
            .any(|l| l.location == "pdf:info:/Author"),
        "expected /Info /Author leak, got: {:?}",
        pdf_leak_report.leaks
    );
}

#[test]
fn compat_pandoc_rejects_all_new_feature_7_flags() {
    let w = Work::new("compat-feat7");
    w.write("doc.md", b"Hello.\n");
    for (flag, args) in [
        (
            "--pdf-prepend",
            vec!["--compat=pandoc-3.14", "--pdf-prepend=a.pdf", "doc.md"],
        ),
        (
            "--pdf-append",
            vec!["--compat=pandoc-3.14", "--pdf-append=b.pdf", "doc.md"],
        ),
        (
            "--pdf-watermark",
            vec!["--compat=pandoc-3.14", "--pdf-watermark=DRAFT", "doc.md"],
        ),
        (
            "--pdf-bates",
            vec!["--compat=pandoc-3.14", "--pdf-bates=CASE-0001", "doc.md"],
        ),
        (
            "--pdf-check",
            vec!["--compat=pandoc-3.14", "--pdf-check", "doc.md"],
        ),
    ] {
        let r = w.run(&args);
        assert_eq!(
            r.code, 6,
            "{flag} must fail with Pandoc option exit code 6: {}",
            r.stderr
        );
        assert!(
            r.stderr.contains(&format!("Unknown option {flag}.")),
            "{flag}: unexpected stderr: {}",
            r.stderr
        );
    }
}

#[test]
fn redact_reports_mixed_case_parts_and_checks_the_scrubbed_archive() {
    let w = Work::new("mixed-parts");
    let mut zip = ArchiveWriter::new();
    for (part, xml) in [
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:ins><w:r><w:t>Added</w:t></w:r></w:ins><w:del><w:r><w:delText>Removed</w:delText></w:r></w:del></w:p></w:body></w:document>"#,
        ),
        (
            "Word/Comments.xml",
            r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="1"><w:p><w:r><w:t>Note</w:t></w:r></w:p></w:comment></w:comments>"#,
        ),
        (
            "DOCPROPS/CORE.XML",
            r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:creator>Reviewer</dc:creator></cp:coreProperties>"#,
        ),
    ] {
        zip.write_deflated(part, xml.as_bytes()).unwrap();
    }
    let input = zip.finish().unwrap();
    w.write("in.docx", &input);
    let r = w.run(&[
        "redact",
        "in.docx",
        "--report",
        "json",
        "--dry-run",
        "--profile",
        "all",
    ]);
    assert_eq!(r.code, 0, "{r:?}");
    let report: serde_json::Value =
        serde_json::from_str(&r.stdout).unwrap_or_else(|e| panic!("{r:?} {e}"));
    assert_eq!(report["comments"], 1, "{report}");
    assert_eq!(report["omitted_parts"]["comments"], 1);
    assert_eq!(report["omitted_parts"]["tracked_changes"], 2);
    assert_eq!(report["omitted_parts"]["core_properties"], 1);
    let options = RedactOptions {
        scrub_metadata: true,
        ..Default::default()
    };
    let verify = |bytes| verify_redacted_output(bytes, "docx", &options, &[], &[]).unwrap();
    let before = verify(&input);
    for category in ["DOCX_METADATA", "DOCX_COMMENT", "DOCX_REVISION"] {
        assert!(
            before.leaks.iter().any(|l| l.category == category),
            "{before:?}"
        );
    }
    let clean = weavon_cli::subcommands::redact::deep_scrub_docx(&input, true).unwrap();
    assert!(verify(&clean).passed);
}

#[test]
fn cli_redact_verifies_the_odt_manifest() {
    let w = Work::new("verify-odt");
    w.write("clean.md", b"Project Falcon report.\n");
    let result = w.run(&[
        "redact",
        "clean.md",
        "--profile",
        "all",
        "--term",
        "Project Falcon",
        "--verify",
        "-o",
        "clean_out.odt",
    ]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    let output = w.read("clean_out.odt");
    let mut archive = Archive::open(&output, ArchiveLimits::default()).unwrap();
    assert!(archive.read("manifest.rdf").unwrap().is_some());

    let mut zip = ArchiveWriter::new();
    zip.write_stored("manifest.rdf", br#"<entry title="Project Falcon"/>"#)
        .unwrap();
    let options = RedactOptions {
        terms: vec!["Project Falcon".into()],
        ..RedactOptions::default()
    };
    let report = verify_redacted_output(&zip.finish().unwrap(), "odt", &options, &[], &[]).unwrap();
    assert!(
        report
            .leaks
            .iter()
            .any(|leak| leak.location == "odt:manifest.rdf" && leak.category == "TERM"),
        "{report:?}"
    );
}

#[test]
fn verification_reports_each_uninspected_archive_entry() {
    let parts = [
        "word/item.bin",
        "word/items.vml",
        "word/table.xlsx",
        "customXml/blob",
    ];
    let mut zip = ArchiveWriter::new();
    for part in parts {
        zip.write_stored(part, b"content").unwrap();
    }
    let bytes = zip.finish().unwrap();
    let report =
        verify_redacted_output(&bytes, "docx", &RedactOptions::default(), &[], &[]).unwrap();
    assert!(!report.passed, "{report:?}");
    for part in parts {
        assert!(
            report
                .leaks
                .iter()
                .any(|leak| leak.category == "AUDIT_INCOMPLETE" && leak.location.ends_with(part)),
            "{report:?}"
        );
    }
}

#[test]
fn cli_redact_reports_the_docx_parts_that_the_rebuild_omits() {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let w = Work::new("redact-omitted");
    let mut zip = ArchiveWriter::new();
    let parts = [
        ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned()),
        ("word/document.xml", format!(r#"<w:document xmlns:w="{W}"><w:body><w:p><w:commentRangeStart w:id="0"/><w:r><w:t>Body text.</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:del w:id="1" w:author="A"><w:r><w:delText>Removed words</w:delText></w:r></w:del></w:p></w:body></w:document>"#)),
        ("word/comments.xml", format!(r#"<w:comments xmlns:w="{W}"><w:comment w:id="0" w:author="A"><w:p><w:r><w:t>A note</w:t></w:r></w:p></w:comment></w:comments>"#)),
        ("word/header1.xml", format!(r#"<w:hdr xmlns:w="{W}"><w:p><w:r><w:t>Header text</w:t></w:r></w:p></w:hdr>"#)),
        ("word/footer1.xml", format!(r#"<w:ftr xmlns:w="{W}"><w:p><w:r><w:t>Footer text</w:t></w:r></w:p></w:ftr>"#)),
        ("customXml/item1.xml", "<data>Customer record</data>".to_owned()),
    ];
    for (name, xml) in parts {
        zip.write_deflated(name, xml.as_bytes()).unwrap();
    }
    w.write("in.docx", &zip.finish().unwrap());

    let r = w.run(&["redact", "in.docx", "-o", "out.docx", "--report", "json"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let report: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(report["comments"], 1, "{report}");
    assert_eq!(
        report["omitted_parts"],
        serde_json::json!({"headers": 1, "footers": 1, "comments": 1, "tracked_changes": 1, "custom_xml": 1, "embedded_files": 0, "svg_images": 0}),
        "{report}"
    );

    let r = w.run(&["redact", "in.docx", "-o", "out.md"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stderr.contains("1 header")
            && r.stderr.contains("1 footer")
            && r.stderr.contains("1 comment")
            && r.stderr.contains("1 tracked change"),
        "{}",
        r.stderr
    );

    w.write("in.md", b"Plain text.\n");
    let r = w.run(&["redact", "in.md", "-o", "plain-out.md", "--report", "json"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let report: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    assert!(report.get("omitted_parts").is_none(), "{report}");
    assert!(!r.stderr.contains("omits"), "{}", r.stderr);
}

#[test]
fn cli_redact_verify_never_publishes_unverified_file_or_stdout() {
    let w = Work::new("verify-atomic");
    w.write(
        "secret.md",
        b"Contact alice@example.com about Project Falcon.\n",
    );

    // 1. Failing --verify with -o must NOT create the target file or leave temp files behind.
    let r_new = w.run(&[
        "redact",
        "secret.md",
        "--term",
        "Project Falcon",
        "--replacement",
        "still.leaked@example.com",
        "--verify",
        "-o",
        "never_created.md",
    ]);
    assert_ne!(r_new.code, 0);
    assert!(
        !w.path("never_created.md").exists(),
        "failed --verify must never publish output file"
    );
    for entry in std::fs::read_dir(&w.0).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            !name.starts_with(".weavon-redact-verify-"),
            "temp staging file was leaked: {name}"
        );
    }

    // 2. Failing --verify with existing -o must leave the existing file untouched.
    w.write("existing.md", b"PREVIOUS_SAFE_CONTENT\n");
    let r_existing = w.run(&[
        "redact",
        "secret.md",
        "--term",
        "Project Falcon",
        "--replacement",
        "still.leaked@example.com",
        "--verify",
        "-o",
        "existing.md",
    ]);
    assert_ne!(r_existing.code, 0);
    assert_eq!(w.read("existing.md"), b"PREVIOUS_SAFE_CONTENT\n");

    // 3. Failing --verify writing to stdout must emit ZERO stdout bytes.
    let r_stdout = w.run(&[
        "redact",
        "secret.md",
        "--term",
        "Project Falcon",
        "--replacement",
        "still.leaked@example.com",
        "--verify",
    ]);
    assert_ne!(r_stdout.code, 0);
    assert!(
        r_stdout.stdout.is_empty(),
        "failed --verify must not emit unverified bytes to stdout: {:?}",
        r_stdout.stdout
    );
    assert!(r_stdout.stderr.contains("FAIL"), "{}", r_stdout.stderr);
}

#[test]
fn cli_redact_verify_false_positive_guards_and_xml_utf16_html_entities() {
    let w = Work::new("verify-fp-xml");

    // 1. Exact literal term boundaries: `--term " alpha "` must not falsely match `alphabet`.
    w.write("boundary.md", b"The alphabet contains alpha inside.\n");
    let r_bound = w.run(&[
        "redact",
        "boundary.md",
        "--term",
        " alpha ",
        "--verify",
        "-o",
        "boundary_out.md",
    ]);
    assert_eq!(
        r_bound.code, 0,
        "exact boundary term must pass --verify without false positive: {}",
        r_bound.stderr
    );
    assert!(
        String::from_utf8(w.read("boundary_out.md"))
            .unwrap()
            .contains("alphabet")
    );

    // 2. Redacting PDF operator name `BT` to PDF must NOT falsely match PDF stream operators.
    w.write("bt.md", b"Document mentioning BT explicitly.\n");
    let r_bt = w.run(&[
        "redact",
        "bt.md",
        "--term",
        "BT",
        "--verify",
        "-o",
        "bt_out.pdf",
    ]);
    assert_eq!(
        r_bt.code, 0,
        "redacting 'BT' to PDF must pass --verify without false positive on PDF operators: {}",
        r_bt.stderr
    );

    // 3. Namespace-aware DOCX scrubbing: custom prefix `wml:` and `>` inside quoted attributes.
    let mut writer = ArchiveWriter::new();
    let custom_ns_xml = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<wml:document xmlns:wml="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<wml:body><wml:p>"#,
        r#"<wml:del wml:id="1" wml:author="A > B"><wml:r><wml:delText>CustomPrefixSecret42</wml:delText></wml:r></wml:del>"#,
        r#"<wml:ins wml:id="2" wml:author="C > D"><wml:r><wml:t>PublicText</wml:t></wml:r></wml:ins>"#,
        r#"</wml:p></wml:body></wml:document>"#,
    );
    writer
        .write_deflated("word/document.xml", custom_ns_xml.as_bytes())
        .unwrap();
    let raw_docx = writer.finish().unwrap();
    let scrubbed = weavon_cli::subcommands::redact::deep_scrub_docx(&raw_docx, true).unwrap();
    let mut arc = Archive::open(&scrubbed, ArchiveLimits::default()).unwrap();
    let scrubbed_xml = String::from_utf8(arc.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(
        !scrubbed_xml.contains("CustomPrefixSecret42"),
        "namespace-aware scrub must drop wml:del with '>' in attribute: {scrubbed_xml}"
    );
    assert!(
        !scrubbed_xml.contains(":ins"),
        "namespace-aware scrub must unwrap wml:ins: {scrubbed_xml}"
    );
    assert!(
        scrubbed_xml.contains("PublicText"),
        "unwrapped text must be preserved: {scrubbed_xml}"
    );

    // 4. UTF-16LE with BOM XML inside DOCX + CDATA + HTML entity-escaped secrets are caught by verifier.
    let utf16_xml = concat!(
        r#"<?xml version="1.0" encoding="UTF-16"?>"#,
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:body><w:p><w:r><w:t><![CDATA[alice@example.com]]></w:t></w:r></w:p></w:body></w:document>"#,
    );
    let mut utf16_bytes = vec![0xFF, 0xFE];
    for u in utf16_xml.encode_utf16() {
        utf16_bytes.extend_from_slice(&u.to_le_bytes());
    }
    let mut w16 = ArchiveWriter::new();
    w16.write_deflated("word/document.xml", &utf16_bytes)
        .unwrap();
    let docx16 = w16.finish().unwrap();
    let rep16 =
        verify_redacted_output(&docx16, "docx", &RedactOptions::default(), &[], &[]).unwrap();
    assert!(
        !rep16.passed && rep16.leaks.iter().any(|l| l.category == "EMAIL"),
        "UTF-16 + CDATA email inside DOCX must be caught: {:?}",
        rep16.leaks
    );

    let html_entity_leak = b"<p>Contact al&#x69;ce&commat;example&#46;com</p>";
    let rep_html = verify_redacted_output(
        html_entity_leak,
        "html",
        &RedactOptions::default(),
        &[],
        &[],
    )
    .unwrap();
    assert!(
        !rep_html.passed && rep_html.leaks.iter().any(|l| l.category == "EMAIL"),
        "HTML entity-escaped email must be caught: {:?}",
        rep_html.leaks
    );
}

#[test]
fn cli_redact_verify_decodes_urls_splits_uri_credentials_and_keeps_title_out_of_pdf() {
    let w = Work::new("redact-red-team");
    let read = |name: &str| String::from_utf8(w.read(name)).unwrap();

    // 1. A percent-encoded e-mail in a link URL is redacted, and the verifier
    //    decodes URLs, so a surviving `alice%40example.com` fails.
    w.write(
        "pii.md",
        b"[alice@example.com](https://example.org/?email=alice%40example.com)\n",
    );
    for (format, out) in [("markdown", "leak.md"), ("html", "leak.html")] {
        let run = w.run(&[
            "redact",
            "pii.md",
            "--profile",
            "pii",
            "--verify",
            "-t",
            format,
            "-o",
            out,
        ]);
        assert_eq!(run.code, 0, "{format}: {}", run.stderr);
        assert!(!read(out).contains("alice"), "{format}: {}", read(out));
    }
    let pii = RedactOptions {
        profile: weavon::redact::RedactProfile::Pii,
        ..RedactOptions::default()
    };
    let leaked = b"<p><a href=\"https://example.org/?email=alice%40example.com\">x</a></p>";
    let report = verify_redacted_output(leaked, "html", &pii, &[], &[]).unwrap();
    assert!(
        !report.passed && report.leaks.iter().any(|leak| leak.category == "EMAIL"),
        "{:?}",
        report.leaks
    );

    // 2. A URI user and password are one secret, not an e-mail address.
    w.write(
        "db.md",
        b"DB: postgres://admin:SuperSecretPass123@db.internal:5432/prod\n",
    );
    for profile in ["pii", "secrets", "all"] {
        let target = format!("db_{profile}.md");
        let run = w.run(&[
            "redact",
            "db.md",
            "--profile",
            profile,
            "--typed-placeholders",
            "--verify",
            "-o",
            &target,
        ]);
        assert_eq!(run.code, 0, "{profile}: {}", run.stderr);
        let text = read(&target);
        assert!(
            text.contains("postgres://\\[REDACTED:SECRET\\]@db.internal:5432/prod"),
            "{profile}: {text}"
        );
        assert!(!text.contains("admin") && !text.contains("EMAIL"), "{text}");
    }

    // 3. `secret:` before an image is not a surviving assignment once the
    //    token in the image URL is redacted.
    w.write(
        "img.md",
        b"Image URL secret: ![logo](https://corp.com/img?token=ghp_1234567890abcdef1234567890abcdef1234 \"secret title\").\n",
    );
    for (format, out) in [("markdown", "img_out.md"), ("html", "img_out.html")] {
        let run = w.run(&[
            "redact",
            "img.md",
            "--profile",
            "all",
            "--verify",
            "-t",
            format,
            "-o",
            out,
        ]);
        assert_eq!(run.code, 0, "{format}: {}", run.stderr);
        assert!(!read(out).contains("ghp_"), "{format}: {}", read(out));
    }

    // 4. With metadata scrubbing, the PDF title does not come back from the
    //    first heading, in `/Title` or in XMP `dc:title`.
    w.write("title.md", b"# Quarterly Plan for Alice\n\nBody text.\n");
    let run = w.run(&[
        "redact",
        "title.md",
        "--profile",
        "metadata",
        "--verify",
        "-o",
        "title.pdf",
    ]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let surface = weavon_pdf::extract_pdf_audit_surface(&w.read("title.pdf")).unwrap();
    for (key, value) in &surface.info_entries {
        assert!(
            key != "Title" || value.trim().is_empty(),
            "/Title survived: {value}"
        );
    }
    let xmp = surface.xmp_metadata.unwrap_or_default();
    assert!(!xmp.contains("Quarterly"), "{xmp}");
}

#[test]
fn cli_pdf_assembly_config_dedup_validation_fifo_and_single_diagnostics() {
    let w = Work::new("assembly-edge");
    w.write("cover.md", b"COVER_ONLY\n");
    let r = w.run(&["cover.md", "--pdf-engine=embedded", "-o", "cover.pdf"]);
    assert_eq!(r.code, 0, "{}", r.stderr);

    // 1. With `weavon.yaml` present, `--pdf-prepend=cover.pdf` must NOT duplicate cover.pdf!
    w.write("weavon.yaml", b"pdf-preset: article\n");
    w.write("body.md", b"---\ntitle: Main\n---\n\nBODY_TEXT\n");
    let r_cfg = w.run(&[
        "body.md",
        "--pdf-engine=embedded",
        "--pdf-prepend=cover.pdf",
        "-o",
        "with_config.pdf",
    ]);
    assert_eq!(r_cfg.code, 0, "{}", r_cfg.stderr);
    let surface = weavon_pdf::extract_pdf_audit_surface(&w.read("with_config.pdf")).unwrap();
    assert_eq!(
        surface.page_count, 2,
        "cover.pdf must not be duplicated when weavon.yaml is loaded"
    );

    // 2. `--pdf-standard=ua-1` needs the claim of each prepended file.
    let r = w.run(&["cover.md", "--pdf-standard=none", "-o", "no_claim.pdf"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let r_ua = w.run(&[
        "body.md",
        "--pdf-engine=embedded",
        "--pdf-standard=ua-1",
        "--pdf-prepend=no_claim.pdf",
        "-o",
        "ua_attach.pdf",
    ]);
    assert_ne!(r_ua.code, 0);
    let message = "prepended PDF #1 does not claim PDF/UA-1";
    assert!(r_ua.stderr.contains(message), "{}", r_ua.stderr);

    // 3. Invalid `--pdf-check` combo (markdown input without PDF output) must error upfront.
    let r_bad_check = w.run(&["body.md", "--pdf-check"]);
    assert_ne!(
        r_bad_check.code, 0,
        "--pdf-check on non-PDF input without PDF output must fail"
    );
    assert!(
        r_bad_check.stdout.is_empty(),
        "must not silently fall through to HTML output: {}",
        r_bad_check.stdout
    );

    // 4. `--pdf-watermark` and `--pdf-bates` with external PDF engine must fail upfront.
    let r_ext_wm = w.run(&[
        "body.md",
        "--pdf-engine=pdflatex",
        "--pdf-watermark=DRAFT",
        "-o",
        "ext_wm.pdf",
    ]);
    assert_ne!(r_ext_wm.code, 0);
    assert!(
        r_ext_wm.stderr.contains("--pdf-engine=embedded"),
        "{}",
        r_ext_wm.stderr
    );
    let r_ext_bates = w.run(&[
        "body.md",
        "--pdf-engine=pdflatex",
        "--pdf-bates=CASE-001",
        "-o",
        "ext_bates.pdf",
    ]);
    assert_ne!(r_ext_bates.code, 0);
    assert!(
        r_ext_bates.stderr.contains("--pdf-engine=embedded"),
        "{}",
        r_ext_bates.stderr
    );

    // 5. Failed `--pdf-check` with `--diagnostics=json` and `--diagnostics=sarif` must emit ONE
    //    valid machine-readable document on stderr (never mixed with a human report).
    let bad_pdf = build_synthetic_pdf(
        "%PDF-1.4",
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        ],
        "",
    );
    w.write("bad.pdf", &bad_pdf);
    let r_json = w.run(&["--pdf-check", "--diagnostics=json", "bad.pdf"]);
    assert_ne!(r_json.code, 0);
    let parsed_json: serde_json::Value = serde_json::from_str(&r_json.stderr)
        .unwrap_or_else(|e| panic!("stderr must be single valid JSON: {e}\n{}", r_json.stderr));
    assert!(parsed_json.is_array() && !parsed_json.as_array().unwrap().is_empty());
    // The machine-readable report stays on stdout when the check fails.
    let report_json: serde_json::Value = serde_json::from_str(&r_json.stdout)
        .unwrap_or_else(|e| panic!("stdout must be single valid JSON: {e}\n{}", r_json.stdout));
    assert_eq!(report_json["passed"], false);
    assert!(
        report_json["checks"]
            .as_array()
            .is_some_and(|checks| !checks.is_empty())
    );

    let r_sarif = w.run(&["--pdf-check", "--diagnostics=sarif", "bad.pdf"]);
    assert_ne!(r_sarif.code, 0);
    let parsed_sarif: serde_json::Value = serde_json::from_str(&r_sarif.stderr)
        .unwrap_or_else(|e| panic!("stderr must be single valid SARIF: {e}\n{}", r_sarif.stderr));
    assert_eq!(parsed_sarif["version"], "2.1.0");

    // 6. Standalone `--pdf-check` rejects Unix FIFOs without blocking.
    #[cfg(unix)]
    {
        let fifo = PathBuf::from(format!("/tmp/weavon-feat7-fifo-{}.pdf", std::process::id()));
        let _ = std::fs::remove_file(&fifo);
        let mk = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(mk.success(), "mkfifo in /tmp failed");
        let r_fifo = w.run(&["--sandbox", "--pdf-check", fifo.to_str().unwrap()]);
        let _ = std::fs::remove_file(&fifo);
        assert_ne!(r_fifo.code, 0, "FIFO must be rejected by --pdf-check");
        assert!(
            r_fifo.stderr.contains("regular files"),
            "unexpected FIFO error: {}",
            r_fifo.stderr
        );
    }
}

#[test]
fn pptx_pdf_includes_only_requested_slide_content() {
    let w = Work::new("slide-content");
    w.write("deck.md", b"# Public\n\nVisible\n\n::: notes\nDo not circulate before close.\n:::\n\n# Private {.hidden}\n\nConfidential\n");
    let deck = w.run(&["deck.md", "-o", "deck.pptx"]);
    assert_eq!(deck.code, 0, "{}", deck.stderr);
    for (format, notes, hidden) in [
        ("pptx", false, false),
        ("pptx+x_notes", true, false),
        ("pptx+x_hidden", false, true),
        ("pptx+x_notes+x_hidden", true, true),
    ] {
        let out = w.run(&["deck.pptx", "-f", format, "-o", "out.pdf"]);
        assert_eq!(out.code, 0, "{}", out.stderr);
        let text = w.run(&["out.pdf", "-t", "plain"]);
        assert_eq!(text.code, 0, "{}", text.stderr);
        assert!(text.stdout.contains("Visible"), "{}", text.stdout);
        assert_eq!(
            text.stdout.contains("Do not circulate before close."),
            notes,
            "{}",
            text.stdout
        );
        for word in ["Private", "Confidential"] {
            assert_eq!(text.stdout.contains(word), hidden, "{}", text.stdout);
        }
    }
}

#[test]
fn pptx_excludes_speaker_notes_and_both_hidden_forms_across_all_outputs() {
    let w = Work::new("pptx-visibility-all-outputs");
    w.write(
        "deck.md",
        b"# Public One\n\nPUBLIC_SLIDE_ONE\n\n::: notes\nSECRET_NOTE_DO_NOT_CIRCULATE\n:::\n\n# Hidden Zero {.hidden}\n\nSECRET_HIDDEN_ZERO\n\n# Hidden False {.hidden}\n\nSECRET_HIDDEN_FALSE\n\n# Public Four\n\nPUBLIC_SLIDE_FOUR\n",
    );
    let built = w.run(&["deck.md", "-o", "raw.pptx"]);
    assert_eq!(built.code, 0, "{}", built.stderr);

    let raw = std::fs::read(w.path("raw.pptx")).unwrap();
    let mut archive = Archive::open(&raw, ArchiveLimits::default()).unwrap();
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut rewritten = ArchiveWriter::new();
    let mut rewrote_false = false;
    for name in names {
        let mut data = archive.read(&name).unwrap().unwrap();
        if name.starts_with("ppt/slides/slide") && name.ends_with(".xml") {
            let xml = String::from_utf8(data.clone()).unwrap();
            if xml.contains("SECRET_HIDDEN_FALSE") {
                assert!(xml.contains(r#"show="0""#), "{xml}");
                data = xml
                    .replacen(r#"show="0""#, r#"show="false""#, 1)
                    .into_bytes();
                rewrote_false = true;
            }
        }
        rewritten.write_deflated(&name, &data).unwrap();
    }
    assert!(
        rewrote_false,
        "expected hidden slide to rewrite to show=false"
    );
    w.write("deck.pptx", &rewritten.finish().unwrap());
    w.write(
        "strip_notes_div.lua",
        b"function Div(el) return el.content end\n",
    );

    let secrets = [
        "SECRET_NOTE_DO_NOT_CIRCULATE",
        "SECRET_HIDDEN_ZERO",
        "SECRET_HIDDEN_FALSE",
    ];
    let check_text = |label: &str, text: &str, expect_secrets: bool| {
        assert!(text.contains("PUBLIC_SLIDE_ONE"), "{label}: {text}");
        assert!(text.contains("PUBLIC_SLIDE_FOUR"), "{label}: {text}");
        for secret in secrets {
            assert_eq!(
                text.contains(secret),
                expect_secrets,
                "{label} ({secret}): {text}"
            );
        }
    };

    for (format, expect_secrets) in [("pptx", false), ("pptx+x_notes+x_hidden", true)] {
        let direct = w.run(&["deck.pptx", "-f", format, "-o", "direct.pdf"]);
        assert_eq!(direct.code, 0, "{format} direct pdf: {}", direct.stderr);
        let direct_text = w.run(&["direct.pdf", "-t", "plain"]);
        assert_eq!(direct_text.code, 0, "{}", direct_text.stderr);
        check_text(
            &format!("{format} direct-pdf"),
            &direct_text.stdout,
            expect_secrets,
        );

        let fallback = w.run(&[
            "deck.pptx",
            "-f",
            format,
            "--shift-heading-level-by=1",
            "-o",
            "fallback.pdf",
        ]);
        assert_eq!(
            fallback.code, 0,
            "{format} fallback pdf: {}",
            fallback.stderr
        );
        let fallback_text = w.run(&["fallback.pdf", "-t", "plain"]);
        assert_eq!(fallback_text.code, 0, "{}", fallback_text.stderr);
        check_text(
            &format!("{format} fallback-pdf"),
            &fallback_text.stdout,
            expect_secrets,
        );

        if cfg!(feature = "lua") {
            let filtered = w.run(&[
                "deck.pptx",
                "-f",
                format,
                "--lua-filter=strip_notes_div.lua",
                "-o",
                "filtered.pdf",
            ]);
            assert_eq!(
                filtered.code, 0,
                "{format} lua-filter pdf: {}",
                filtered.stderr
            );
            let filtered_text = w.run(&["filtered.pdf", "-t", "plain"]);
            assert_eq!(filtered_text.code, 0, "{}", filtered_text.stderr);
            check_text(
                &format!("{format} lua-filter-pdf"),
                &filtered_text.stdout,
                expect_secrets,
            );
        }

        for target in ["html", "markdown", "plain", "json"] {
            let out = w.run(&["deck.pptx", "-f", format, "-t", target]);
            assert_eq!(out.code, 0, "{format} {target}: {}", out.stderr);
            check_text(&format!("{format} {target}"), &out.stdout, expect_secrets);
        }

        let docx = w.run(&["deck.pptx", "-f", format, "-o", "out.docx"]);
        assert_eq!(docx.code, 0, "{format} docx: {}", docx.stderr);
        let docx_text = w.run(&["out.docx", "-t", "plain"]);
        assert_eq!(docx_text.code, 0, "{}", docx_text.stderr);
        check_text(&format!("{format} docx"), &docx_text.stdout, expect_secrets);
    }
}

#[test]
fn verification_names_only_unmatched_command_line_terms() {
    let w = Work::new("unmatched");
    w.write("in.md", b"Alice has a book.");
    w.write("terms.txt", b"PrivateTerm\n");
    assert_eq!(w.run(&["in.md", "-o", "in.pdf"]).code, 0);
    for (input, output) in [("in.md", "out.md"), ("in.pdf", "out.pdf")] {
        let out = w.run(&[
            "redact",
            input,
            "--verify",
            "--term",
            "Alice",
            "--term",
            "Alcie",
            "--terms-file",
            "terms.txt",
            "--term",
            "Bob",
            "-o",
            output,
        ]);
        assert_eq!(out.code, 4, "{}", out.stderr);
        assert!(!w.path(output).exists());
        assert!(
            out.stderr.contains("Alcie") && out.stderr.contains("Bob"),
            "{}",
            out.stderr
        );
        assert!(!out.stderr.contains("Alice") && !out.stderr.contains("PrivateTerm"));
        assert!(!out.stderr.to_lowercase().contains("zero leaks"));
    }
}

#[cfg(feature = "pdf-edit")]
#[test]
fn pdf_redact_names_only_unmatched_terms_in_text_errors() {
    let w = Work::new("pdf-unmatched");
    w.write("in.md", b"Alice has a book.");
    assert_eq!(w.run(&["in.md", "-o", "in.pdf"]).code, 0);
    w.write("terms.txt", b"PrivateTerm\n");
    for mode in [
        "--report=json",
        "--report=text",
        "--error-format=json",
        "--json",
    ] {
        let out = w.run(&[
            "redact",
            "in.pdf",
            "--term",
            "Alcie",
            "--terms-file",
            "terms.txt",
            mode,
            "-o",
            "out.pdf",
        ]);
        assert_eq!(out.code, 4, "{out:?}");
        assert!(!w.path("out.pdf").exists());
        for text in [out.stdout, out.stderr] {
            assert!(
                !text.contains("Alcie") && !text.contains("PrivateTerm"),
                "{mode} {text}"
            );
        }
    }
    for mode in [Some("--json"), Some("--error-format=json"), None] {
        let mut args = vec![
            "pdf", "redact", "in.pdf", "--term", "Alice", "--term", "Alcie", "-o", "out.pdf",
        ];
        args.extend(mode);
        let out = w.run(&args);
        assert_eq!(out.code, 4, "{out:?}");
        assert!(!w.path("out.pdf").exists());
        assert!(!out.stderr.contains("Alice") && !out.stdout.contains("Alice"));
        assert!(!out.stdout.contains("Alcie"));
        if mode.is_some() {
            assert!(!out.stderr.contains("Alcie"), "{out:?}");
        } else {
            assert!(out.stderr.contains(r#"--term "Alcie""#), "{out:?}");
        }
    }
}
