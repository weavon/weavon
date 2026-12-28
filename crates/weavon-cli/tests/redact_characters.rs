//! `weavon redact` finds a value that a document writes with a no-break
//! space, a no-break hyphen or a soft hyphen, and `--verify` finds it too.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use weavon::redact::{RedactOptions, RedactProfile};
use weavon_archive::zip::ArchiveWriter;
use weavon_cli::subcommands::redact::verify_redacted_output;

const OUTPUTS: [&str; 7] = [
    "out.md", "out.html", "out.docx", "out.odt", "out.epub", "out.tex", "out.rtf",
];

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-redact-characters-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Work(dir)
    }

    fn write(&self, name: &str, data: &[u8]) {
        fs::write(self.0.join(name), data).unwrap();
    }

    fn weavon(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .args(args)
            .output()
            .unwrap()
    }

    fn plain(&self, name: &str) -> String {
        let out = self.weavon(&[name, "-t", "plain", "--wrap=none"]);
        assert!(out.status.success(), "{name}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// Redacts `input` into each output format, with a check of the output,
    /// and returns the text of each output.
    fn redacted(&self, input: &str, rule: &[&str]) -> Vec<String> {
        let mut texts = Vec::new();
        for output in OUTPUTS {
            let args = [&["redact", input, "--verify", "-o", output], rule].concat();
            let out = self.weavon(&args);
            assert!(out.status.success(), "{args:?}: {out:?}");
            texts.push(self.plain(output));
            fs::remove_file(self.0.join(output)).unwrap();
        }
        texts
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn docx(body: &str) -> Vec<u8> {
    docx_paragraph(&format!("<w:r>{body}</w:r>"))
}

fn docx_paragraph(body: &str) -> Vec<u8> {
    let mut zip = ArchiveWriter::new();
    for (part, text) in [
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned(),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>{body}</w:p></w:body></w:document>"#
            ),
        ),
    ] {
        zip.write_deflated(part, text.as_bytes()).unwrap();
    }
    zip.finish().unwrap()
}

/// The `--verify` check must fail for the text of `bytes`.
fn assert_verify_fails(bytes: &[u8], format: &str, options: &RedactOptions, category: &str) {
    let report = verify_redacted_output(bytes, format, options, &[], &[]).unwrap();
    assert!(!report.passed, "{format}: {report:?}");
    assert!(
        report.leaks.iter().any(|leak| leak.category == category),
        "{format}: {report:?}"
    );
}

#[test]
fn a_name_with_a_no_break_space_is_redacted_in_each_output_format() {
    let work = Work::new("space");
    work.write("m.md", b"Dear Mr. Smith, see Dr. Jones and M.D. Brown.\n");
    work.write(
        "n.html",
        b"<p>Dear Mr.&nbsp;Smith, see Dr.&#8239;Jones and M.D.&thinsp;Brown.</p>\n",
    );
    work.write("names.txt", b"Mr. Smith\nDr. Jones\nM.D. Brown\n");
    assert!(work.weavon(&["m.md", "-o", "d.docx"]).status.success());
    for input in ["m.md", "n.html", "d.docx"] {
        for rule in [
            &[
                "--term",
                "Mr. Smith",
                "--term",
                "Dr. Jones",
                "--term",
                "M.D. Brown",
            ][..],
            &["--terms-file", "names.txt"],
            &[
                "--ignore-case",
                "--term",
                "mr. smith",
                "--term",
                "DR. JONES",
                "--term",
                "m.d. brown",
            ],
            &[
                "--pattern",
                "Mr. S*th",
                "--pattern",
                "Dr. J*s",
                "--pattern",
                "M.D. B*n",
            ],
        ] {
            for text in work.redacted(input, rule) {
                assert_eq!(
                    text.trim_end(),
                    "Dear [REDACTED], see [REDACTED] and [REDACTED].",
                    "{input} {rule:?}"
                );
            }
        }
    }
    let options = RedactOptions {
        profile: RedactProfile::Metadata,
        terms: vec!["Mr. Smith".into()],
        ..RedactOptions::default()
    };
    for (bytes, format) in [
        (&b"Dear Mr.&nbsp;Smith.\n"[..], "markdown"),
        ("Dear Mr.\u{A0}Smith.\n".as_bytes(), "plain"),
        (b"<p>Dear Mr.&nbsp;Smith.</p>", "html"),
        (&docx("<w:t>Dear Mr.&#160;Smith.</w:t>"), "docx"),
    ] {
        assert_verify_fails(bytes, format, &options, "TERM");
    }
}

#[test]
fn numbers_with_no_break_characters_are_redacted_in_each_output_format() {
    let work = Work::new("numbers");
    work.write(
        "u.md",
        "SSN 123\u{2011}45\u{2011}6789, card 4111\u{A0}1111\u{A0}1111\u{A0}1111, \
         phone 555\u{2010}867\u{2013}5309, key sk\u{2011}live\u{2011}4eC39HqLyjWZjp3T2X.\n"
            .as_bytes(),
    );
    assert!(work.weavon(&["u.md", "-o", "u.docx"]).status.success());
    for input in ["u.md", "u.docx"] {
        for text in work.redacted(input, &["--typed-placeholders"]) {
            assert_eq!(
                text.trim_end(),
                "SSN [REDACTED:SSN], card [REDACTED:CARD], phone [REDACTED:PHONE], \
                 key [REDACTED:SECRET].",
                "{input}"
            );
        }
        let bytes = fs::read(work.0.join(input)).unwrap();
        let format = input.trim_start_matches("u.");
        for category in ["SSN", "CARD", "PHONE", "SECRET"] {
            assert_verify_fails(&bytes, format, &RedactOptions::default(), category);
        }
    }
}

#[test]
fn a_word_hyphen_element_is_part_of_the_value_that_it_divides() {
    let work = Work::new("elements");
    let body = "<w:t>123</w:t><w:noBreakHyphen/><w:t>45</w:t><w:noBreakHyphen/><w:t>6789 Secret</w:t><w:softHyphen/><w:t>code Ann</w:t><w:tab/><w:t>Lee</w:t>";
    work.write("nb.docx", &docx(body));
    let rule = ["--term", "Secretcode", "--term", "Ann Lee"];
    for text in work.redacted("nb.docx", &rule) {
        assert_eq!(text.trim_end(), "[REDACTED] [REDACTED] [REDACTED]");
    }
    let detectors = RedactOptions::default();
    assert_verify_fails(&docx(body), "docx", &detectors, "SSN");
    for term in ["Secretcode", "Ann Lee", "Secret\u{AD}code"] {
        let options = RedactOptions {
            profile: RedactProfile::Metadata,
            terms: vec![term.into()],
            ..RedactOptions::default()
        };
        assert_verify_fails(&docx(body), "docx", &options, "TERM");
    }
    let kept = docx("<w:t>123</w:t><w:noBreakHyphen/><w:t>456 Secret</w:t><w:tab/><w:t>code</w:t>");
    let options = RedactOptions {
        terms: vec!["Secretcode".into(), "123456".into()],
        profile: RedactProfile::Pii,
        ..RedactOptions::default()
    };
    let report = verify_redacted_output(&kept, "docx", &options, &[], &[]).unwrap();
    assert!(report.passed, "{report:?}");
}

#[test]
fn an_odt_space_divides_two_words_and_an_epub_strikeout_does_not() {
    let odt = r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><text:p>Ann<text:s/>Lee</text:p></office:body></office:document-content>"#;
    let epub =
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>Fal<s>con</s></p></body></html>"#;
    for (part, xml, format, found, absent) in [
        ("content.xml", odt, "odt", "Ann Lee", "AnnLee"),
        ("EPUB/text/ch001.xhtml", epub, "epub", "Falcon", "Fal con"),
    ] {
        let mut zip = ArchiveWriter::new();
        zip.write_deflated(part, xml.as_bytes()).unwrap();
        let bytes = zip.finish().unwrap();
        for (term, passes) in [(found, false), (absent, true)] {
            let options = RedactOptions {
                profile: RedactProfile::Metadata,
                terms: vec![term.into()],
                ..RedactOptions::default()
            };
            let report = verify_redacted_output(&bytes, format, &options, &[], &[]).unwrap();
            assert_eq!(report.passed, passes, "{format} {term}: {report:?}");
        }
    }
}

#[test]
fn a_deleted_word_must_have_three_visible_characters_to_fail_verification() {
    let work = Work::new("deletion");
    for (token, code) in [("\u{200b}a", 0), ("猫犬", 0), ("\u{200b}Secret", 1)] {
        let body = format!(
            "<w:del><w:r><w:delText>{token}</w:delText></w:r></w:del><w:r><w:t>hello banana 猫犬 Secret</w:t></w:r>"
        );
        work.write("in.docx", &docx_paragraph(&body));
        let out = work.weavon(&[
            "redact",
            "in.docx",
            "--profile",
            "metadata",
            "--verify",
            "-o",
            "out.docx",
        ]);
        assert_eq!(out.status.code(), Some(code), "{token:?}: {out:?}");
        if code == 0 {
            assert_eq!(work.plain("out.docx").trim(), "hello banana 猫犬 Secret");
            fs::remove_file(work.0.join("out.docx")).unwrap();
        } else {
            assert!(String::from_utf8_lossy(&out.stderr).contains("REDACTED_TOKEN"));
        }
    }
}

#[test]
fn a_word_break_followed_by_an_invisible_character_keeps_the_number_together() {
    let work = Work::new("break");
    let bytes = docx("<w:t>123-</w:t><w:br/><w:t>\u{200b}45-6789</w:t>");
    assert_verify_fails(&bytes, "docx", &RedactOptions::default(), "SSN");
    work.write("in.docx", &bytes);
    let out = work.weavon(&["redact", "in.docx", "--verify", "-o", "out.docx"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(work.plain("out.docx").trim(), "[REDACTED]");
}
