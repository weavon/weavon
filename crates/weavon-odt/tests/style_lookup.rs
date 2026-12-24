//! Checks how the ODT reader finds the definition of a style name.

use weavon_ast::{Block, Inline};
use weavon_core::{Context, Error, Reader, ReaderOptions, Result, Sources};

const NAMESPACES: &str = concat!(
    r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" "#,
    r#"xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" "#,
    r#"xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" "#,
    r#"xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0""#
);

fn document(named: &str, automatic: &str, body: &str) -> String {
    format!(
        "<office:document {NAMESPACES}><office:styles>{named}</office:styles><office:automatic-styles>{automatic}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document>"
    )
}

fn read(input: &str) -> Result<Vec<Block>> {
    let Some(Reader::Text(reader)) = weavon_odt::reader("fodt") else {
        return Err(Error::App("Missing Flat ODT reader.".into()));
    };
    let document = reader.read(
        &Sources::from_text(input),
        &ReaderOptions::default(),
        &mut Context::pure(),
    )?;
    Ok(document.blocks)
}

fn text_style(name: &str, properties: &str) -> String {
    format!(
        r#"<style:style style:name="{name}" style:family="text"><style:text-properties {properties}/></style:style>"#
    )
}

#[test]
fn the_last_definition_of_a_text_style_wins() -> Result<()> {
    let bold = r#"fo:font-weight="bold""#;
    let italic = r#"fo:font-style="italic""#;
    let named = [
        text_style("T9", bold),
        text_style("T1", bold),
        text_style("T5", italic),
        text_style("T1", ""),
    ]
    .concat();
    let automatic = [
        text_style("T5", ""),
        text_style("T9", italic),
        text_style("T5", bold),
        text_style("T10", bold),
    ]
    .concat();
    let span = |name| format!(r#"<text:span text:style-name="{name}">x</text:span>"#);
    let x = || vec![Inline::Str("x".into())];
    for (name, expected) in [
        ("T9", Inline::Emph(x())),
        ("T5", Inline::Strong(x())),
        ("T10", Inline::Strong(x())),
        ("T1", Inline::Str("x".into())),
        ("T", Inline::Str("x".into())),
        ("T99", Inline::Str("x".into())),
    ] {
        let body = format!("<text:p>{}</text:p>", span(name));
        assert_eq!(
            read(&document(&named, &automatic, &body))?,
            [Block::Para(vec![expected])],
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn the_last_definition_of_a_parent_style_gives_the_margin() -> Result<()> {
    let paragraph = |name: &str, parent: &str, margin: &str| {
        format!(
            r#"<style:style style:name="{name}" style:family="paragraph" style:parent-style-name="{parent}"><style:paragraph-properties {margin}/></style:style>"#
        )
    };
    let named = [
        paragraph("Indented", "", r#"fo:margin-left="10mm""#),
        paragraph("Flat", "", ""),
        paragraph("Flat", "", r#"fo:margin-left="10mm""#),
        paragraph("Indented", "", r#"fo:margin-left="0mm""#),
    ]
    .concat();
    let automatic = [
        paragraph("P2", "Indented", ""),
        paragraph("P1", "Flat", ""),
        paragraph("P3", "Flat", ""),
        paragraph("P3", "Indented", ""),
    ]
    .concat();
    let para = || Block::Para(vec![Inline::Str("x".into())]);
    for (name, expected) in [
        ("P1", Block::BlockQuote(vec![para()])),
        ("P2", para()),
        ("P3", para()),
        ("Flat", Block::BlockQuote(vec![para()])),
        ("Missing", para()),
    ] {
        let body = format!(r#"<text:p text:style-name="{name}">x</text:p>"#);
        assert_eq!(
            read(&document(&named, &automatic, &body))?,
            [expected],
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn the_last_definition_of_a_list_style_wins() -> Result<()> {
    let bullet = r#"<text:list-level-style-bullet text:level="1"/>"#;
    let number = r#"<text:list-level-style-number text:level="1" style:num-format="1"/>"#;
    let list = |name: &str, level: &str| {
        format!(r#"<text:list-style style:name="{name}">{level}</text:list-style>"#)
    };
    let named = [list("L2", bullet), list("L1", number), list("L2", number)].concat();
    let automatic = list("L1", bullet);
    for (name, ordered) in [("L1", false), ("L2", true)] {
        let body = format!(
            r#"<text:list text:style-name="{name}"><text:list-item><text:p>x</text:p></text:list-item></text:list>"#
        );
        let blocks = read(&document(&named, &automatic, &body))?;
        assert_eq!(
            matches!(blocks.as_slice(), [Block::OrderedList(..)]),
            ordered,
            "{name}: {blocks:?}"
        );
        assert_eq!(
            matches!(blocks.as_slice(), [Block::BulletList(..)]),
            !ordered,
            "{name}: {blocks:?}"
        );
    }
    Ok(())
}
