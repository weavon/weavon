//! End-to-end report count checks for in-place PDF redaction.

#![cfg(feature = "pdf-edit")]
#![allow(
    clippy::unwrap_used,
    reason = "integration test fixtures abort on setup error"
)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use weavon::redact::{RedactOptions, RedactProfile};
use weavon_cli::subcommands::redact::verify_redacted_output;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-pdf-redact-report-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(WEAVON)
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env("HOME", self.0.join("home"))
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn pdf_stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

fn single_page_pdf(
    content: &[u8],
    annot: Option<&str>,
    meta: Option<&str>,
    cmap: Option<&str>,
) -> Vec<u8> {
    let catalog_meta = if meta.is_some() {
        " /Metadata 6 0 R"
    } else {
        ""
    };
    let page_annot = annot.map(|a| format!(" /Annots [{a}]")).unwrap_or_default();
    let font_cmap = if cmap.is_some() {
        " /ToUnicode 6 0 R"
    } else {
        ""
    };
    let mut records: Vec<Vec<u8>> = vec![
        format!("<< /Type /Catalog /Pages 2 0 R{catalog_meta} >>").into_bytes(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R \
             /Resources << /Font << /F1 5 0 R >> >>{page_annot} >>"
        )
        .into_bytes(),
        pdf_stream("", content),
        format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica \
             /Encoding /WinAnsiEncoding{font_cmap} >>"
        )
        .into_bytes(),
    ];
    if let Some(packet) = meta {
        records.push(pdf_stream(
            "/Type /Metadata /Subtype /XML",
            packet.as_bytes(),
        ));
    }
    if let Some(map) = cmap {
        records.push(pdf_stream("", map.as_bytes()));
    }
    let mut data = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut index = vec![b"0000000000 65535 f \n".to_vec()];
    for (i, rec) in records.iter().enumerate() {
        index.push(format!("{:010} 00000 n \n", data.len()).into_bytes());
        data.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        data.extend_from_slice(rec);
        data.extend_from_slice(b"\nendobj\n");
    }
    let xref_offset = data.len();
    data.extend_from_slice(format!("xref\n0 {}\n", index.len()).as_bytes());
    for entry in &index {
        data.extend_from_slice(entry);
    }
    data.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            index.len()
        )
        .as_bytes(),
    );
    data
}

fn lines_pdf(lines: &[&[u8]], cmap: Option<&str>) -> Vec<u8> {
    let mut content = b"BT /F1 12 Tf 14 TL 20 160 Td ".to_vec();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            content.extend_from_slice(b" T* ");
        }
        content.push(b'(');
        content.extend_from_slice(line);
        content.extend_from_slice(b") Tj");
    }
    content.extend_from_slice(b" ET");
    single_page_pdf(&content, None, None, cmap)
}

fn annot_pdf(text: &str) -> Vec<u8> {
    let hex: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
    let annot =
        format!("<< /Type /Annot /Subtype /Text /Rect [15 80 30 100] /Contents <FEFF{hex}> >>");
    single_page_pdf(
        b"BT /F1 12 Tf 20 160 Td (Hello) Tj ET",
        Some(&annot),
        None,
        None,
    )
}

fn xmp_pdf(body: &str) -> Vec<u8> {
    page_and_xmp_pdf(b"Hello", body)
}

fn page_and_xmp_pdf(page_line: &[u8], body: &str) -> Vec<u8> {
    let packet = format!(
        "<?xpacket begin=\"\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
         <dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">{body}</rdf:li></rdf:Alt></dc:description>\
         </rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>"
    );
    let mut content = b"BT /F1 12 Tf 20 160 Td (".to_vec();
    content.extend_from_slice(page_line);
    content.extend_from_slice(b") Tj ET");
    single_page_pdf(&content, None, Some(&packet), None)
}

fn assert_report_counts(
    work: &Work,
    input: &str,
    extra_args: &[&str],
    expected_counts: serde_json::Value,
    label: &str,
) {
    let absent = extra_args.contains(&"--term") && expected_counts.get("term").is_none();
    let mut public = expected_counts;
    let expected_map = public.as_object_mut().unwrap();
    for name in ["term", "secret", "pattern"] {
        expected_map.remove(name);
    }
    let expected_map = public.as_object().unwrap();
    for format in ["json", "text"] {
        let out_name = format!("{label}-{format}.out.pdf");
        for (mode, mode_args) in [
            ("dry-run", vec!["--dry-run"]),
            ("output", vec!["-o", out_name.as_str()]),
        ] {
            let mut args = vec!["redact", input, "-t", "pdf", "--report", format];
            args.extend_from_slice(extra_args);
            args.extend_from_slice(&mode_args);
            let (code, stdout, stderr) = work.run(&args);
            if absent {
                assert_eq!(code, 4, "{label}: {stderr}");
                assert!(stderr.contains("did not match"));
                assert!(!work.0.join(&out_name).exists());
                continue;
            }
            assert_eq!(code, 0, "{label} ({format} {mode}): stderr={stderr}");
            if format == "json" {
                let parsed: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
                assert_eq!(
                    parsed["counts"], public,
                    "{label} ({format} {mode}): full report={parsed}"
                );
            } else {
                let lines: Vec<&str> = stdout.lines().collect();
                for (key, value) in expected_map {
                    let expected_line = format!("{} {}", key.to_ascii_uppercase(), value);
                    assert!(
                        lines.contains(&expected_line.as_str()),
                        "{label} ({format} {mode}): missing `{expected_line}` in:\n{stdout}"
                    );
                }
                assert!(!lines.iter().any(|line| line.starts_with("SECRET ")));
                if !expected_map.contains_key("term") {
                    assert!(
                        !lines.iter().any(|line| line.starts_with("TERM ")),
                        "{label} ({format} {mode}): unexpected TERM line in:\n{stdout}"
                    );
                }
            }
        }
    }
}

#[test]
fn pdf_redact_reports_normalized_casefold_hyphen_and_hidden_term_counts() {
    let work = Work::new("counts");
    let u2010_cmap = "begincmap 1 begincodespacerange <00><FF> endcodespacerange 1 beginbfchar\n<2D><2010>\nendbfchar endcmap";

    work.write("sizes.pdf", &lines_pdf(&[b"Ma\\337e"], None));
    work.write("range.pdf", &lines_pdf(&[b"2024-", b"2025"], None));
    work.write(
        "line2010.pdf",
        &lines_pdf(&[b"mother-in-", b"law"], Some(u2010_cmap)),
    );
    work.write("compound.pdf", &lines_pdf(&[b"well-", b"known"], None));
    work.write("shadow.pdf", &annot_pdf("\u{FB01}rst ordinary \u{FB02}oor"));
    work.write(
        "xmluri.pdf",
        &xmp_pdf("Caf\u{00E9} before https://example.org/Jos%C3%A9 after \u{65E5}\u{672C}"),
    );
    work.write(
        "multi.pdf",
        &lines_pdf(
            &[b"Contact alice@example.com about well-", b"known Ma\\337e"],
            None,
        ),
    );
    work.write("both.pdf", &lines_pdf(&[b"Masse Ma\\337e"], None));

    assert_report_counts(
        &work,
        "sizes.pdf",
        &["--term", "Masse", "--ignore-case"],
        serde_json::json!({"term": 1}),
        "sizes-fold",
    );
    assert_report_counts(
        &work,
        "sizes.pdf",
        &["--term", "Masse"],
        serde_json::json!({}),
        "sizes-exact-miss",
    );
    assert_report_counts(
        &work,
        "sizes.pdf",
        &["--term", "Ma\u{00DF}e"],
        serde_json::json!({"term": 1}),
        "sizes-exact-hit",
    );
    assert_report_counts(
        &work,
        "range.pdf",
        &["--term", "2024-2025"],
        serde_json::json!({"term": 1}),
        "range-exact",
    );
    assert_report_counts(
        &work,
        "line2010.pdf",
        &["--term", "mother-in-law"],
        serde_json::json!({"term": 1}),
        "line2010-exact",
    );
    assert_report_counts(
        &work,
        "compound.pdf",
        &["--term", "well-known"],
        serde_json::json!({"term": 1}),
        "compound-exact",
    );
    assert_report_counts(
        &work,
        "shadow.pdf",
        &["--term", "first floor"],
        serde_json::json!({}),
        "shadow-clean",
    );
    assert_report_counts(
        &work,
        "xmluri.pdf",
        &["--term", "Jos\u{00E9}"],
        serde_json::json!({"term": 1}),
        "xmluri-exact",
    );
    assert_report_counts(
        &work,
        "multi.pdf",
        &[
            "--profile",
            "pii",
            "--term",
            "well-known",
            "--term",
            "Masse",
            "--ignore-case",
        ],
        serde_json::json!({"email": 1, "term": 2}),
        "multi-term-and-pii",
    );
    assert_report_counts(
        &work,
        "both.pdf",
        &["--term", "Masse", "--ignore-case"],
        serde_json::json!({"term": 2}),
        "both-exact-and-fold",
    );
}

#[test]
fn pdf_redact_reports_overlapping_hyphen_terms_and_xmp_combined() {
    let work = Work::new("overlap");
    let u2010_cmap = "begincmap 1 begincodespacerange <00><FF> endcodespacerange 1 beginbfchar\n<2D><2010>\nendbfchar endcmap";

    work.write(
        "line2010.pdf",
        &lines_pdf(&[b"mother-in-", b"law"], Some(u2010_cmap)),
    );
    work.write("line002D.pdf", &lines_pdf(&[b"mother-in-", b"law"], None));
    work.write(
        "hello2010.pdf",
        &lines_pdf(&[b"Hello-Hello"], Some(u2010_cmap)),
    );
    work.write("hello002D.pdf", &lines_pdf(&[b"Hello-Hello"], None));
    work.write("xmp_hello.pdf", &page_and_xmp_pdf(b"Hello", "Hello"));
    work.write(
        "xmp_fold.pdf",
        &page_and_xmp_pdf(b"Hello Ma\\337e", "Hello Ma\u{00DF}e Masse"),
    );

    assert_report_counts(
        &work,
        "line2010.pdf",
        &[
            "--term",
            "mother-in-law",
            "--term",
            "mother",
            "--term",
            "law",
        ],
        serde_json::json!({"term": 1}),
        "line2010-overlap",
    );
    assert_report_counts(
        &work,
        "line002D.pdf",
        &[
            "--term",
            "mother-in-law",
            "--term",
            "mother",
            "--term",
            "law",
        ],
        serde_json::json!({"term": 1}),
        "line002D-overlap",
    );
    assert_report_counts(
        &work,
        "hello2010.pdf",
        &["--term", "Hello", "--term", "Hello-Hello"],
        serde_json::json!({"term": 1}),
        "hello2010-overlap-short-first",
    );
    assert_report_counts(
        &work,
        "hello2010.pdf",
        &["--term", "Hello-Hello", "--term", "Hello"],
        serde_json::json!({"term": 1}),
        "hello2010-overlap-long-first",
    );
    assert_report_counts(
        &work,
        "hello002D.pdf",
        &["--term", "Hello", "--term", "Hello-Hello"],
        serde_json::json!({"term": 1}),
        "hello002D-overlap",
    );
    assert_report_counts(
        &work,
        "xmp_hello.pdf",
        &["--term", "Hello"],
        serde_json::json!({"term": 2}),
        "xmp-hello-combined",
    );
    assert_report_counts(
        &work,
        "xmp_fold.pdf",
        &["--term", "Hello", "--term", "Masse", "--ignore-case"],
        serde_json::json!({"term": 5}),
        "xmp-fold-combined",
    );
}

/// The lines divide a phone number, a card, an SSN and a key at a hyphen of
/// the value.
const DIVIDED_VALUES: [&[u8]; 5] = [
    b"Call 555-",
    b"867-5309 or 4111-1111-",
    b"1111-1111 for 123-45-",
    b"6789 with sk-live-",
    b"4eC39HqLyjWZjp3T2XyabcdEFGH1234 end.",
];

const DIVIDED_CATEGORIES: [&str; 4] = ["CARD", "PHONE", "SECRET", "SSN"];

/// Checks `pdf` as an output of `weavon redact`.
fn leak_categories(pdf: &[u8], options: &RedactOptions) -> Vec<String> {
    let report = verify_redacted_output(pdf, "pdf", options, &[], &[]).unwrap();
    let mut found: Vec<String> = report.leaks.into_iter().map(|leak| leak.category).collect();
    found.sort();
    found.dedup();
    assert_eq!(report.passed, found.is_empty());
    found
}

#[test]
fn a_value_that_a_line_end_divides_at_its_hyphen_is_redacted() {
    let work = Work::new("divided-values");
    let input = lines_pdf(&DIVIDED_VALUES, None);
    work.write("in.pdf", &input);
    let detectors = RedactOptions::default();
    assert_eq!(leak_categories(&input, &detectors), DIVIDED_CATEGORIES);

    assert_report_counts(
        &work,
        "in.pdf",
        &["--profile", "all"],
        serde_json::json!({"card": 1, "phone": 1, "secret": 1, "ssn": 1}),
        "divided-values",
    );
    for output in ["out.pdf", "out.md", "out.html", "out.docx"] {
        let (code, _, stderr) = work.run(&["redact", "in.pdf", "--verify", "-o", output]);
        assert_eq!(code, 0, "{output}: {stderr}");
        let (_, text, _) = work.run(&[output, "-t", "plain", "--wrap=none"]);
        assert!(text.contains("Call") && text.contains("end."), "{text}");
        for part in [
            "555", "5309", "4111", "1111", "123", "6789", "live", "4eC39",
        ] {
            assert!(!text.contains(part), "{output} holds {part}: {text}");
        }
    }
    let out = fs::read(work.0.join("out.pdf")).unwrap();
    assert!(leak_categories(&out, &detectors).is_empty());
    let terms = [
        "--term=555-867-5309",
        "--term=4111-1111-1111-1111",
        "--term=123-45-6789",
        "--term=sk-live-4eC39HqLyjWZjp3T2XyabcdEFGH1234",
    ];
    for (file, want) in [("in.pdf", 4), ("out.pdf", 0)] {
        let (code, stdout, _) =
            work.run(&[&["pdf", "verify-redaction", file], &terms[..]].concat());
        assert_eq!(code, want, "{file}: {stdout}");
    }
}

#[test]
fn a_word_in_capitals_that_a_line_end_divides_is_redacted() {
    let work = Work::new("divided-capitals");
    let input = lines_pdf(&[b"Upper: SECRET-", b"CODE end."], None);
    work.write("up.pdf", &input);
    for term in ["SECRETCODE", "SECRET-CODE"] {
        let options = RedactOptions {
            profile: RedactProfile::Metadata,
            terms: vec![term.into()],
            ..RedactOptions::default()
        };
        assert_eq!(leak_categories(&input, &options), ["TERM"], "{term}");
        assert_report_counts(
            &work,
            "up.pdf",
            &["--term", term],
            serde_json::json!({"term": 1}),
            term,
        );
        for (edit, output) in [
            (&["pdf", "redact", "up.pdf", "--term", term][..], "edit.pdf"),
            (&["redact", "up.pdf", "--verify", "--term", term], "all.pdf"),
        ] {
            let _ = fs::remove_file(work.0.join(output));
            let (code, _, stderr) = work.run(&[edit, &["-o", output]].concat());
            assert_eq!(code, 0, "{term} {output}: {stderr}");
            let (_, text, _) = work.run(&[output, "-t", "plain"]);
            assert!(
                text.contains("Upper:") && text.contains("end.") && !text.contains("CODE"),
                "{term} {output}: {text}"
            );
            for (file, want) in [("up.pdf", 4), (output, 0)] {
                let (code, stdout, _) =
                    work.run(&["pdf", "verify-redaction", file, "--term", term]);
                assert_eq!(code, want, "{term} {file}: {stdout}");
            }
        }
    }
}

#[test]
fn a_line_end_hyphen_that_belongs_to_the_text_does_not_join_two_words() {
    let work = Work::new("kept-hyphens");
    for (name, first, second, term) in [
        ("digits", &b"Pages 123-"[..], &b"45 end."[..], "12345"),
        ("names", b"The Smith-", b"Jones file.", "SmithJones"),
        ("mixed", b"The USA-", b"Based team.", "USABased"),
        ("space", b"The SECRET -", b"CODE file.", "SECRETCODE"),
    ] {
        let file = format!("{name}.pdf");
        let input = lines_pdf(&[first, second], None);
        work.write(&file, &input);
        assert_report_counts(&work, &file, &["--term", term], serde_json::json!({}), name);
        let options = RedactOptions {
            terms: vec![term.into()],
            ..RedactOptions::default()
        };
        assert!(leak_categories(&input, &options).is_empty(), "{name}");
        let (code, stdout, _) = work.run(&["pdf", "verify-redaction", &file, "--term", term]);
        assert_eq!(code, 0, "{name}: {stdout}");
    }
}
