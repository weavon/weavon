//! Checks that the OPML reader finds outlines and metadata at any place.

use serde_json::json;
use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc};
use weavon_core::{Context, Error, Extension, Reader, ReaderOptions, Result, Sources};

fn read_in(input: &str, context: &mut Context) -> Result<Pandoc> {
    let Some(Reader::Text(reader)) = weavon_light::reader("opml") else {
        return Err(Error::App("Missing OPML reader.".into()));
    };
    reader.read(
        &Sources::from_text(input),
        &ReaderOptions::default(),
        context,
    )
}

fn read(input: &str) -> Result<Pandoc> {
    read_in(input, &mut Context::pure())
}

fn heading(level: i64, text: &str) -> Block {
    let label = if text.is_empty() {
        vec![]
    } else {
        vec![Inline::Str(text.into())]
    };
    Block::header(level, Attr::default(), label)
}

// The expected blocks are the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[test]
fn outlines_are_read_at_any_place() -> Result<()> {
    let cases: &[(&str, &[(i64, &str)])] = &[
        (r#"<outline text="a"/>"#, &[(1, "a")]),
        (r#"<opml><outline text="a"/></opml>"#, &[(1, "a")]),
        ("<body><outline/></body>", &[(1, "")]),
        (
            r#"<outline text="A"/><outline text="B"/>"#,
            &[(1, "A"), (1, "B")],
        ),
        (r#"hello <outline text="A"/>"#, &[(1, "A")]),
        (r#"<foo><outline text="a"/></foo>"#, &[(1, "a")]),
        (
            r#"<opml><head><outline text="h"/></head><outline text="z"/><body><outline text="a"/></body><body><outline text="b"/></body></opml>"#,
            &[(1, "h"), (1, "z"), (1, "a"), (1, "b")],
        ),
        (
            r#"<outline text="a"><foo><outline text="b"/></foo></outline>tail"#,
            &[(1, "a"), (2, "b")],
        ),
        (
            r#"<?xml version="1.0"?><!DOCTYPE opml [<!ENTITY z "zed">]><outline text="&z;"/><!-- c --><outline text="&z;"/>"#,
            &[(1, "zed"), (1, "zed")],
        ),
        (r#"<title>T<outline text="x"/></title>"#, &[]),
        (r#"<x:outline text="r"/>"#, &[(1, "r")]),
        (r#"<1 text="1"/><outline text="2"/>"#, &[(1, "2")]),
        ("plain", &[]),
        ("", &[]),
    ];
    for &(input, expected) in cases {
        let expected: Vec<Block> = expected
            .iter()
            .map(|&(level, text)| heading(level, text))
            .collect();
        assert_eq!(read(input)?.blocks, expected, "{input}");
    }
    Ok(())
}

// The expected metadata is the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[test]
fn metadata_is_read_at_any_place_and_the_last_value_wins() -> Result<()> {
    let text = |text: &str| {
        if text.is_empty() {
            MetaValue::MetaInlines(vec![])
        } else {
            MetaValue::MetaInlines(vec![Inline::Str(text.into())])
        }
    };
    for (input, title, author, date) in [
        (r#"<outline text="a"/>"#, "", None, ""),
        (
            "<title>T</title><ownerName>N</ownerName><dateModified>D</dateModified>",
            "T",
            Some("N"),
            "D",
        ),
        (
            r#"<opml><body><outline text="a"><title>T</title><ownerName>N</ownerName><dateModified>D</dateModified></outline></body></opml>"#,
            "T",
            Some("N"),
            "D",
        ),
        (
            "<opml><head><title>T</title><ownerName>o</ownerName><ownerName>p</ownerName></head></opml><title>U</title>",
            "U",
            Some("p"),
            "",
        ),
        ("<title>T<b>x<title>I</title></b>y</title>", "Ty", None, ""),
    ] {
        let meta = read(input)?.meta;
        let author = MetaValue::MetaList(author.map(text).into_iter().collect());
        assert_eq!(meta.get("title"), Some(&text(title)), "{input}");
        assert_eq!(meta.get("author"), Some(&author), "{input}");
        assert_eq!(meta.get("date"), Some(&text(date)), "{input}");
    }
    Ok(())
}

#[test]
fn malformed_input_is_an_error() {
    for input in [
        r#"<outline text="b">"#,
        r#"<outline text="b"/></x>"#,
        r#"</outline><outline text="b"/>"#,
        r#"<outline text="1<2"/>"#,
        r#"<outline text="a"/><outline text="1<2"/>"#,
        r#"<outline text=1/>"#,
        r#"<a:b:c/><outline text="a"/>"#,
        r#"<a b:c:d="1"/><outline text="a"/>"#,
        r#"<a;b:c/><outline text="a"/>"#,
        r#"<a=b/><outline text="a"/>"#,
        r#"<a[b/><outline text="a"/>"#,
        r#"<a ]b="1"/><outline text="a"/>"#,
        r#"<a"b"/><outline text="a"/>"#,
        r#"<a'b'/><outline text="a"/>"#,
        r#"&bogus;<outline text="a"/>"#,
        r#"a & b <outline text="a"/>"#,
    ] {
        assert!(
            matches!(read(input), Err(Error::Xml { .. })),
            "{input}: {:?}",
            read(input)
        );
    }
}

#[test]
fn outlines_outside_a_body_obey_the_limits() {
    let mut context = Context::pure();
    context.limits.max_nesting_depth = 8;
    let nested = |depth| {
        format!(
            "{}{}",
            r#"<outline text="a">"#.repeat(depth),
            "</outline>".repeat(depth)
        )
    };
    assert!(read_in(&nested(8), &mut context).is_ok());
    assert!(read_in(&nested(9), &mut context).is_err());

    let mut context = Context::pure();
    context.set_deadline(Some(std::time::Instant::now()));
    assert_eq!(
        read_in(r#"<outline text="a"/>"#, &mut context),
        Err(Error::Timeout)
    );
}

fn read_label(
    label: &str,
    options: &ReaderOptions,
) -> std::result::Result<serde_json::Value, Box<dyn std::error::Error>> {
    let Some(Reader::Text(reader)) = weavon_light::reader("opml") else {
        return Err("Missing OPML reader.".into());
    };
    let mut text = String::new();
    for ch in label.chars() {
        text.push_str(&format!("&#{};", u32::from(ch)));
    }
    let input = Sources::from_text(format!("<outline text=\"{text}\"/>"));
    let doc = reader.read(&input, options, &mut Context::pure())?;
    let doc: serde_json::Value = serde_json::from_str(&weavon_ast::json::to_json(&doc))?;
    Ok(doc["blocks"][0]["c"][2].clone())
}

// Each case has a label and the inlines of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[test]
fn labels_are_read_as_html() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut options = ReaderOptions::default();
    options.extensions = weavon_core::default_extensions("opml");
    let cases: Vec<(String, serde_json::Value)> =
        serde_json::from_str(include_str!("fixtures/opml-labels.json"))?;
    for (label, expected) in cases {
        assert_eq!(read_label(&label, &options)?, expected, "{label:?}");
    }
    Ok(())
}

#[test]
fn unclosed_labels_end_at_the_last_character_of_the_attribute()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut with_raw_html = ReaderOptions::default();
    with_raw_html.extensions = weavon_core::default_extensions("opml");
    let mut without_raw_html = with_raw_html.clone();
    without_raw_html.extensions.disable(Extension::RawHtml);
    let cases = [
        (&with_raw_html, "a</", json!([{"t": "Str", "c": "a</"}])),
        (
            &with_raw_html,
            "<em>a</",
            json!([{"t": "Emph", "c": [{"t": "Str", "c": "a</"}]}]),
        ),
        (&without_raw_html, "a</", json!([{"t": "Str", "c": "a</"}])),
        (
            &with_raw_html,
            "<span class=\"x\">hello ",
            json!([{"t": "Span", "c": [["", ["x"], []], [{"t": "Str", "c": "hello"}, {"t": "Space"}]]}]),
        ),
        (
            &with_raw_html,
            "<span>a ",
            json!([{"t": "Span", "c": [["", [], []], [{"t": "Str", "c": "a"}, {"t": "Space"}]]}]),
        ),
        (
            &with_raw_html,
            "a <!-- unclosed",
            json!([{"t": "Str", "c": "a"}, {"t": "Space"}, {"t": "RawInline", "c": ["html", "<!-- unclosed-->"]}]),
        ),
        (
            &with_raw_html,
            "a<!",
            json!([{"t": "Str", "c": "a"}, {"t": "RawInline", "c": ["html", "<!---->"]}]),
        ),
        (&with_raw_html, "<pre>a", json!([{"t": "Str", "c": "a"}])),
        (
            &with_raw_html,
            "<pre>a\n",
            json!([{"t": "Str", "c": "a"}, {"t": "LineBreak"}]),
        ),
    ];
    let mut failures = Vec::new();
    for (options, label, expected) in cases {
        let actual = read_label(label, options)?;
        if actual != expected {
            failures.push(format!("{label:?}: expected {expected}, got {actual}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn labels_and_notes_record_no_spans() -> Result<()> {
    for input in [
        r#"<outline text="&lt;img src=&quot;a.png&quot;/&gt;"/>"#,
        r#"<outline text="a" _note="![](n.png)"/>"#,
        r#"<outline text="&lt;b&gt;a&lt;/b&gt;" _note="*n*"><outline text="&lt;i&gt;b&lt;/i&gt;"/></outline>"#,
    ] {
        let mut context = Context::pure();
        context.set_track_source_spans(true);
        read_in(input, &mut context)?;
        assert!(context.span_table().is_empty(), "{input}");
        assert!(context.track_source_spans(), "{input}");
    }
    Ok(())
}

#[test]
fn a_failed_label_keeps_span_tracking_on() {
    let mut context = Context::pure();
    context.set_track_source_spans(true);
    context.limits.max_nesting_depth = 8;
    let label = "&lt;span&gt;".repeat(20);
    let input = format!(r#"<outline text="{label}"/>"#);
    assert!(read_in(&input, &mut context).is_err());
    assert!(context.track_source_spans());
}

// The expected values are the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[test]
fn carriage_returns_are_removed_from_labels_and_notes()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut options = ReaderOptions::default();
    options.extensions = weavon_core::default_extensions("opml");
    let cases = [
        (
            "<pre>a\r\n",
            json!([{"t": "Str", "c": "a"}, {"t": "LineBreak"}]),
        ),
        (
            "<pre>a\r\nb</pre>",
            json!([{"t": "Str", "c": "a"}, {"t": "LineBreak"}, {"t": "Str", "c": "b"}]),
        ),
        ("<pre>a\rb</pre>", json!([{"t": "Str", "c": "ab"}])),
        ("a\rb", json!([{"t": "Str", "c": "ab"}])),
        (
            "<!-- a\r\nb -->",
            json!([{"t": "RawInline", "c": ["html", "<!-- a\nb -->"]}]),
        ),
        (
            "<script>a\r\nb</script>",
            json!([{"t": "RawInline", "c": ["html", "<script>a\nb</script>"]}]),
        ),
        ("\r", json!([])),
        (
            "a&#13;b",
            json!([{"t": "Str", "c": "a"}, {"t": "SoftBreak"}, {"t": "Str", "c": "b"}]),
        ),
    ];
    let mut failures = Vec::new();
    for (label, expected) in cases {
        let actual = read_label(label, &options)?;
        if actual != expected {
            failures.push(format!("{label:?}: expected {expected}, got {actual}"));
        }
    }
    let note = read(r#"<outline text="h" _note="a&#13;b"/>"#)?;
    let expected = [heading(1, "h"), Block::Para(vec![Inline::Str("ab".into())])];
    if note.blocks != expected {
        failures.push(format!(
            "note: expected {expected:?}, got {:?}",
            note.blocks
        ));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
