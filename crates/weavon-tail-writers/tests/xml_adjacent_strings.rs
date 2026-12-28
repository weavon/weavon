//! Checks how the XML writer keeps adjacent strings apart. The expected text
//! is the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{Context, Output, Reader, ReaderOptions, Sources, WriterOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn string(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn strings(texts: &[&str]) -> Vec<Inline> {
    texts.iter().map(|text| string(text)).collect()
}

fn joined(parts: &[&[Inline]]) -> Vec<Inline> {
    parts.concat()
}

#[test]
fn the_second_of_two_adjacent_strings_is_an_element_like_pandoc() -> TestResult {
    let ab = strings(&["a", "b"]);
    let cd = strings(&["c", "d"]);
    let emph = || Inline::Emph(strings(&["e", "f"]));
    let cases = [
        (ab.clone(), r#"a<Str content="b" />"#),
        (strings(&["a", "b", "c"]), r#"a<Str content="b" />c"#),
        (
            strings(&["a", "b", "c", "d"]),
            r#"a<Str content="b" />c<Str content="d" />"#,
        ),
        (strings(&["a", "", "b"]), "a<Str />b"),
        (strings(&["", "", "b"]), "<Str /><Str />b"),
        (strings(&["a", "x y", "b"]), r#"a<Str content="x y" />b"#),
        (
            strings(&["a&<", "b\"'"]),
            r#"a&amp;&lt;<Str content="b&quot;&#39;" />"#,
        ),
        (
            joined(&[&ab, &[Inline::Space], &cd]),
            r#"a<Str content="b" /> c<Str content="d" />"#,
        ),
        (
            joined(&[&ab, &[Inline::Space, Inline::Space], &cd]),
            r#"a<Str content="b" /><Space count="2" />c<Str content="d" />"#,
        ),
        (
            joined(&[&ab, &[Inline::SoftBreak], &cd]),
            "a<Str content=\"b\" />\nc<Str content=\"d\" />",
        ),
        (
            joined(&[&ab, &[Inline::LineBreak], &cd]),
            r#"a<Str content="b" /><LineBreak />c<Str content="d" />"#,
        ),
        (
            joined(&[&[string("a"), emph()], &cd]),
            r#"a<Emph>e<Str content="f" /></Emph>c<Str content="d" />"#,
        ),
    ];
    let writer = weavon_tail_writers::writer("xml").ok_or("Missing writer.")?;
    for (items, expected) in cases {
        let doc = Pandoc {
            blocks: vec![Block::Para(items)],
            ..Pandoc::default()
        };
        let Output::Text(output) =
            writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?
        else {
            return Err("Expected text output.".into());
        };
        assert_eq!(output.trim_end(), format!("<Para>{expected}</Para>"));
        let Some(Reader::Text(reader)) = weavon_tail_writers::reader("xml") else {
            return Err("Missing reader.".into());
        };
        let source = format!("<Pandoc><meta /><blocks>{output}</blocks></Pandoc>");
        let sources = Sources::from_text(source);
        let read = reader.read(&sources, &ReaderOptions::default(), &mut Context::pure())?;
        assert_eq!(read.blocks, doc.blocks, "{expected}");
    }
    Ok(())
}
