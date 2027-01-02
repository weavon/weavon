//! Tests of common raw HTML in the embedded PDF engine of the command line:
//! the PDF that `weavon` writes, its warnings and `weavon audit`.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a broken fixture stops the test"
)]

use std::process::{Command, Output};

use serde_json::Value;
use weavon_testkit::folder::Folder;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

/// The fixture of #198: a figure in a `<div>`, a link around parsed
/// Markdown, an inline image and a table with a head.
const H1: &str = "\
<div class=\"wrap\">
<figure id=\"a\"><img src=\"dot.png\" alt=\"one\" width=\"24\"><figcaption>Cap **strong**</figcaption></figure>
</div>

Go <a href=\"#a\">here *now*</a> <img src=\"dot.png\" alt=\"two\">

<table><thead><tr><th>H</th></tr></thead><tbody><tr><td>x **y**</td></tr></tbody></table>
";

/// A 1 by 1 grey PNG image.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x00, 0x00, 0x00, 0x00, 0x3a, 0x7e, 0x9b,
    0x55, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x01, 0x48, 0xaf, 0xa4, 0x71, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// [`TINY_PNG`] as a `data:` URI.
const TINY_PNG_URI: &str = "data:image/png;base64,\
    iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNgAAAAAgABSK+kcQAAAABJRU5ErkJggg==";

/// A private work folder. `Drop` removes it.
struct Work(Folder);

impl Work {
    fn new(name: &str) -> Work {
        let dir = Folder::canonical(&format!("pdf-html-{name}"));
        std::fs::write(dir.join("dot.png"), TINY_PNG).expect("the image is written");
        Work(dir)
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).expect("the file is written");
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(WEAVON)
            .args(args)
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG")
            .env("WEAVON_NO_SYSTEM_FONTS", "1")
            .output()
            .expect("weavon runs")
    }

    /// Converts `doc.md` from `from` to `out.pdf` with the `extra`
    /// arguments, and returns standard error and the document that `weavon`
    /// reads back from the PDF, in the native form.
    fn pdf(&self, from: &str, extra: &[&str]) -> (String, String) {
        let mut args = vec![
            "-f",
            from,
            "doc.md",
            "--pdf-engine=embedded",
            "-o",
            "out.pdf",
        ];
        args.extend_from_slice(extra);
        let out = self.run(&args);
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{stderr}");
        let read = self.run(&["out.pdf", "-t", "native"]);
        assert!(
            read.status.success(),
            "{}",
            String::from_utf8_lossy(&read.stderr)
        );
        (stderr, String::from_utf8_lossy(&read.stdout).into_owned())
    }

    fn audit(&self, args: &[&str]) -> Value {
        let mut all = vec!["audit", "--format", "json", "--fail-on", "never"];
        all.extend_from_slice(args);
        let out = self.run(&all);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("the report is JSON")
    }
}

/// Returns `code:subject` of each event of a JSON loss report.
fn events(report: &Value) -> Vec<String> {
    report["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|event| {
            let subject = event["subject"].as_str().unwrap_or_default();
            format!("{}:{subject}", event["code"].as_str().unwrap_or_default())
        })
        .collect()
}

#[test]
fn markdown_html_becomes_document_structure_in_both_reader_modes() {
    for from in ["markdown", "markdown-markdown_in_html_blocks-native_divs"] {
        let work = Work::new("structure");
        work.write("doc.md", H1);
        let (stderr, native) = work.pdf(from, &[]);
        assert!(!stderr.contains("warning"), "{from}: {stderr}");
        for needle in [
            "Table", "Link", "\"#a\"", "\"Cap\"", "\"here\"", "\"now\"", "\"H\"",
        ] {
            assert!(native.contains(needle), "{from}: {needle} in {native}");
        }
    }
}

#[test]
fn unsupported_tags_keep_their_text_and_their_warning() {
    let work = Work::new("unsupported");
    work.write(
        "doc.md",
        "<div>\n<section>Kept</section> <abbr title=\"x\">HTML</abbr> <script>hidden()</script>\n</div>\n",
    );
    let (stderr, native) = work.pdf("markdown", &[]);
    assert!(stderr.contains("W_PDF_RAW_HTML_IGNORED"), "{stderr}");
    for tag in ["<abbr>", "<script>", "<section>"] {
        assert!(stderr.contains(tag), "{tag}: {stderr}");
    }
    assert!(
        native.contains("\"Kept\"") && native.contains("\"HTML\""),
        "{native}"
    );
    assert!(!native.contains("hidden"), "{native}");
}

/// An HTML image loads by the rules of a Markdown image of the same source.
#[test]
fn html_images_follow_the_sandbox_and_the_resource_rules() {
    let work = Work::new("images");
    work.write(
        "doc.md",
        "<img src=\"dot.png\" alt=\"local\"> <img src=\"gone.png\" alt=\"gone\">\n",
    );
    let (stderr, native) = work.pdf("markdown", &[]);
    assert_eq!(
        stderr.matches("W_PDF_IMAGE_FALLBACK").count(),
        1,
        "{stderr}"
    );
    assert!(stderr.contains("gone.png"), "{stderr}");
    assert!(
        native.contains("[gone]") && !native.contains("[local]"),
        "{native}"
    );

    let text = format!(
        "![native](dot.png) <img src=\"dot.png\" alt=\"local\">\n\
         <img src=\"{TINY_PNG_URI}\" alt=\"inline\"> <img src=\"https://example.org/x.png\" alt=\"remote\">\n"
    );
    work.write("doc.md", &text);
    let (stderr, native) = work.pdf("markdown", &["--sandbox"]);
    assert_eq!(
        stderr.matches("W_PDF_IMAGE_FALLBACK").count(),
        2,
        "{stderr}"
    );
    for label in ["[native]", "[local]", "[remote]"] {
        assert!(native.contains(label), "{label}: {native}");
    }
    assert!(!native.contains("[inline]"), "{native}");
}

#[test]
fn the_audit_reports_no_raw_loss_for_common_html() {
    let work = Work::new("audit");
    work.write("doc.md", H1);
    let args = ["-f", "markdown", "-t", "pdf", "doc.md"];
    let report = work.audit(&args);
    assert_eq!(report["summary"]["events"], 0, "{report}");
    let report = work.audit(&["-f", "markdown", "-t", "pdf", "--sandbox", "doc.md"]);
    assert_eq!(
        events(&report),
        ["W_PDF_IMAGE_FALLBACK:"],
        "the sandbox reads no local image, as for a Markdown image: {report}"
    );

    work.write(
        "doc.md",
        &format!("{H1}\n<img src=\"gone.png\" alt=\"gone\">\n\n<section>Kept</section>\n"),
    );
    let report = work.audit(&args);
    assert_eq!(
        events(&report),
        [
            "media-missing:gone.png",
            "raw-block-dropped:html",
            "raw-block-dropped:html",
            "W_PDF_IMAGE_FALLBACK:"
        ],
        "{report}"
    );
}
