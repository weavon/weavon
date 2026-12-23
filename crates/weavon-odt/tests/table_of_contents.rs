//! Checks the table of contents that the default OpenDocument template writes.

#![allow(
    clippy::disallowed_methods,
    clippy::unwrap_used,
    reason = "a test starts xmllint, and a failed step stops the test with a panic"
)]

use std::io::Write;
use std::process::{Command, Stdio};

use weavon_archive::xml::{XmlBudget, XmlElement, XmlLimits, XmlOptions};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_core::{CompatMode, Context, Output, WriterOptions};
use weavon_templates::Template;

const DEFAULT: Option<&str> = Some("the default template, as the program gives it to the writer");

/// Writes a document with a table of contents. The template of a writer with
/// no `template` is the default template.
fn write(format: &str, mode: CompatMode, template: Option<&str>) -> String {
    let words = |text: &str| vec![Inline::Str(text.into())];
    let doc = Pandoc {
        blocks: vec![
            Block::header(
                1,
                Attr::new("one", vec![], vec![]),
                words("<text:table-of-content>"),
            ),
            Block::Para(words("Text.")),
        ],
        ..Pandoc::default()
    };
    let mut options = WriterOptions::default();
    options.table_of_contents = true;
    options.template = template.map(|template| {
        let source = if Some(template) == DEFAULT {
            weavon_data::default_template("opendocument").unwrap()
        } else {
            template
        };
        Template::compile("test", source, 128, &mut |path| Err(path.to_owned())).unwrap()
    });
    let mut context = Context::pure();
    context.set_compat_mode(mode);
    let writer = weavon_odt::writer(format).unwrap();
    match writer.write(&doc, &options, &mut context).unwrap() {
        Output::Text(text) => text.into_string(),
        Output::Binary(bytes) => {
            let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
            String::from_utf8(archive.read("content.xml").unwrap().unwrap()).unwrap()
        }
    }
}

const DEFAULTS: [(&str, Option<&str>); 5] = [
    ("opendocument", DEFAULT),
    ("odt", None),
    ("odt", DEFAULT),
    ("fodt", None),
    ("fodt", DEFAULT),
];

fn table_of_contents(xml: &str) -> XmlElement {
    let budget = XmlBudget::new(XmlLimits::default());
    let root = budget.parse(xml, XmlOptions::default()).unwrap().root;
    let text = root.child_local("body").unwrap().child_local("text");
    text.unwrap()
        .child_local("table-of-content")
        .unwrap()
        .clone()
}

fn children(element: &XmlElement) -> Vec<&str> {
    element.elements().map(|e| e.name.local.as_str()).collect()
}

#[test]
fn a_native_table_of_contents_has_a_name_and_a_body() {
    for (format, template) in DEFAULTS {
        let xml = write(format, CompatMode::Native, template);
        let toc = table_of_contents(&xml);
        assert_eq!(
            children(&toc),
            ["table-of-content-source", "index-body"],
            "{format} {template:?}"
        );
        assert_eq!(toc.attrs.len(), 1, "{format} {template:?}");
        let (name, value) = &toc.attrs[0];
        assert_eq!(
            (name.local.as_str(), &**value),
            ("name", "Table of Contents")
        );
        assert!(xml.contains("&lt;text:table-of-content&gt;"), "{xml}");
    }
}

#[test]
fn compat_mode_keeps_the_table_of_contents_of_pandoc() {
    for (format, template) in DEFAULTS {
        let toc = table_of_contents(&write(format, CompatMode::Pandoc3_14, template));
        assert_eq!(children(&toc), ["table-of-content-source"], "{format}");
        assert_eq!(toc.attrs, [], "{format}");
    }
}

#[test]
fn a_template_of_the_user_stays_as_it_is() {
    let template = "$if(toc)$<text:table-of-content></text:table-of-content>$endif$";
    let xml = write("opendocument", CompatMode::Native, Some(template));
    assert_eq!(xml, "<text:table-of-content></text:table-of-content>");
}

/// Set `WEAVON_ODF_SCHEMA` to the path of `OpenDocument-v1.3-schema.rng` from
/// docs.oasis-open.org. The test needs `xmllint` of libxml2.
#[test]
#[ignore = "needs xmllint and the ODF 1.3 schema of OASIS"]
fn a_native_table_of_contents_is_valid_for_the_odf_schema() {
    let schema = std::env::var_os("WEAVON_ODF_SCHEMA").unwrap();
    let is_valid = |xml: &str| {
        let mut xmllint = Command::new("xmllint")
            .args(["--noout", "--relaxng"])
            .arg(&schema)
            .arg("-")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = xmllint.stdin.take().unwrap();
        input.write_all(xml.as_bytes()).unwrap();
        drop(input);
        let result = xmllint.wait_with_output().unwrap();
        let messages = String::from_utf8(result.stderr).unwrap();
        assert!(messages.contains("valid"), "{messages}");
        (result.status.success(), messages)
    };
    for (format, template) in DEFAULTS {
        let (valid, messages) = is_valid(&write(format, CompatMode::Native, template));
        assert!(valid, "{format} {template:?}: {messages}");
        let (valid, _) = is_valid(&write(format, CompatMode::Pandoc3_14, template));
        assert!(!valid, "{format}: Pandoc writes a valid table of contents");
    }
}
