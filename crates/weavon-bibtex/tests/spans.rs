//! The source spans that the reader records.

use weavon_ast::MetaValue;
use weavon_ast::source::LineIndex;
use weavon_core::{Context, Reader, ReaderOptions, Sources, default_extensions};

fn spans(format: &str, text: &str) -> Vec<String> {
    let Some(Reader::Text(reader)) = weavon_bibtex::reader(format) else {
        unreachable!("no text reader for {format}");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(format);
    let read = |track| {
        let mut context = Context::pure();
        context.set_track_source_spans(track);
        let doc = reader
            .read(&Sources::from_text(text), &options, &mut context)
            .unwrap_or_else(|error| unreachable!("{error}"));
        (doc, context.span_table().clone())
    };
    let (plain, none) = read(false);
    let (doc, map) = read(true);
    assert!(none.is_empty());
    assert_eq!(plain, doc, "the spans do not change the document");
    assert!(map.invalid_spans(text).is_empty());
    let Some(MetaValue::MetaList(references)) = doc.meta.get("references") else {
        unreachable!("no references");
    };
    let lines = LineIndex::new(text);
    let place = |offset| match lines.line_col(text, offset) {
        Some(at) => format!("{}:{}", at.line, at.col),
        None => "?".to_owned(),
    };
    map.iter()
        .map(|(path, entry)| {
            let index = path.indices()[0] as usize;
            assert!(references.get(index).is_some(), "{path}");
            let (start, end) = (place(entry.span.start), place(entry.span.end));
            let source = entry.span.slice(text).unwrap_or_default();
            format!("{path} {:?} {start}-{end} {source}", entry.kind)
        })
        .collect()
}

#[test]
fn each_bibtex_entry_has_the_span_of_its_reference() {
    let text = "% note\n@string{p = \"Press\"}\n@book{one,\n  title = {Ünder @ {x}},\n  publisher = p\n}\n\n@xdata{x, year = 2001}\n @misc{two, title = {T}}\n";
    assert_eq!(
        spans("bibtex", text),
        [
            "/0 Cite 3:1-6:2 @book{one,\n  title = {Ünder @ {x}},\n  publisher = p\n}",
            "/1 Cite 9:2-9:25 @misc{two, title = {T}}",
        ]
    );
    assert_eq!(spans("biblatex", text), spans("bibtex", text));
}

#[test]
fn each_ris_record_has_the_span_of_its_reference() {
    let text = "TY  - BOOK\nTI  - Ü\nER  - \n\nTY  - JOUR\nAU  - A, B\nER  -\n";
    assert_eq!(
        spans("ris", text),
        [
            "/0 Cite 1:1-3:6 TY  - BOOK\nTI  - Ü\nER  -",
            "/1 Cite 5:1-7:6 TY  - JOUR\nAU  - A, B\nER  -",
        ]
    );
}

#[test]
fn each_endnote_record_has_the_span_of_its_reference() {
    let text = concat!(
        "<xml><!-- <record> --><records>\n",
        "<record><titles><title>Ü</title></titles></record>\n",
        "<record a=\"b\">\n<ref-type name=\"Book\">6</ref-type></record><record/>\n",
        "</records></xml>\n",
    );
    assert_eq!(
        spans("endnotexml", text),
        [
            "/0 Cite 2:1-2:51 <record><titles><title>Ü</title></titles></record>",
            "/1 Cite 3:1-4:44 <record a=\"b\">\n<ref-type name=\"Book\">6</ref-type></record>",
            "/2 Cite 4:44-4:53 <record/>",
        ]
    );
}

#[test]
fn an_endnote_record_ends_at_its_own_end_tag() {
    for (head, records) in [
        (
            "<xml><records>",
            [
                "<record a=\"/>\"><key>k1</key></record>",
                "<record><key>k2</key></record>",
            ],
        ),
        (
            "<xml><records>",
            [
                "<record><titles><title><![CDATA[</record>]]></title></titles><key>\u{e9}</key></record>",
                "<record b='>' />",
            ],
        ),
        (
            "<xml><records><?x <record> ?>",
            [
                "<record><!-- </record> --><key>k1</key></record>",
                "<record><record><key>in</key></record></record>",
            ],
        ),
        (
            "<e:xml xmlns:e=\"http://example.com\"><e:records>",
            [
                "<e:record><e:key>k1</e:key></e:record>",
                "<e:record><e:key>k2</e:key></e:record  >",
            ],
        ),
    ] {
        let tail = if head.starts_with("<e:") {
            "</e:records></e:xml>"
        } else {
            "</records></xml>"
        };
        let text = format!("{head}\n{}\n{}{tail}", records[0], records[1]);
        let expected: Vec<_> = (0..2)
            .map(|index| {
                let record = records[index];
                let line = index + 2;
                let end = record.chars().count() + 1;
                format!("/{index} Cite {line}:1-{line}:{end} {record}")
            })
            .collect();
        assert_eq!(spans("endnotexml", &text), expected);
    }
}

#[test]
fn an_endnote_record_from_an_entity_has_no_span() {
    let text = concat!(
        "<!DOCTYPE xml [<!ENTITY r \"<record><key>k1</key></record>\">]>\n",
        "<xml><records>&r;<record><key>k2</key></record></records></xml>\n",
    );
    assert_eq!(spans("endnotexml", text), [""; 0]);
}
