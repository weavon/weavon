//! `Definition Term` and `Definition` paragraphs and empty paragraphs at the
//! start of the body. Each expected value is the output of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

use weavon_ast::{Attr, Block, Inline};
use weavon_core::{Extension, ReaderOptions};

use crate::reader_tests::{Parts, docx, paragraph, read_with};

const STYLES: &str = concat!(
    r#"<w:style w:type="paragraph" w:styleId="Term"><w:name w:val="Definition Term"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Def"><w:name w:val="Definition"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Low"><w:name w:val="definition"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="MyDef"><w:name w:val="My Def"/><w:basedOn w:val="Def"/></w:style>"#,
);

const NUMBERING: &str = concat!(
    r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/>"#,
    r#"<w:lvlText w:val="*"/></w:lvl></w:abstractNum>"#,
    r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
);

/// A paragraph of each `(style, text)` pair. The suffix `|ind` adds a left
/// indent and `|li` makes the paragraph a bullet list item.
fn body(paragraphs: &[(&str, &str)]) -> String {
    paragraphs
        .iter()
        .map(|(style, text)| {
            let (style, indent) = if let Some(style) = style.strip_suffix("|ind") {
                (style, r#"<w:ind w:left="720"/>"#)
            } else if let Some(style) = style.strip_suffix("|li") {
                (
                    style,
                    r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
                )
            } else {
                (*style, "")
            };
            let style = if style.is_empty() {
                String::new()
            } else {
                format!(r#"<w:pStyle w:val="{style}"/>"#)
            };
            paragraph(&format!("{style}{indent}"), text)
        })
        .collect()
}

fn read(paragraphs: &[(&str, &str)], extension: Option<Extension>) -> Vec<Block> {
    let mut options = ReaderOptions::default();
    if let Some(extension) = extension {
        options.extensions.enable(extension);
    }
    let parts = Parts {
        styles: STYLES,
        numbering: NUMBERING,
        ..Parts::default()
    };
    read_with(&docx(&body(paragraphs), &parts), &options)
}

fn str(text: &str) -> Vec<Inline> {
    vec![Inline::Str(text.into())]
}

fn para(text: &str) -> Block {
    Block::Para(str(text))
}

fn div(class: &str, block: Block) -> Block {
    Block::div(Attr::new("", vec![class.into()], vec![]), vec![block])
}

#[test]
fn a_term_joins_the_definitions_after_it_and_others_stay_divs() {
    let blocks = read(
        &[
            ("Def", "d0"),
            ("Term", "t"),
            ("Def", "d1"),
            ("Def", "d2"),
            ("Term", "u"),
            ("Def", "d3"),
            ("", "p"),
            ("Term", "v"),
            ("MyDef", "d4"),
            ("Low", "d5"),
            ("Term|ind", "w"),
            ("Def", "d6"),
            ("Term", "x"),
            ("Def", ""),
            ("", "q"),
        ],
        None,
    );
    assert_eq!(
        blocks,
        [
            div("Definition", para("d0")),
            Block::DefinitionList(vec![
                (str("t"), vec![vec![para("d1"), para("d2")]]),
                (str("u"), vec![vec![para("d3")]]),
            ]),
            para("p"),
            div("Definition-Term", para("v")),
            para("d4"),
            div("definition", para("d5")),
            Block::DefinitionList(vec![(vec![], vec![vec![para("d6")]])]),
            div("Definition-Term", para("x")),
            para("q"),
        ]
    );
}

#[test]
fn empty_paragraphs_keep_an_empty_definition_and_drop_the_start_of_the_body() {
    let blocks = read(
        &[
            ("Def", ""),
            ("", ""),
            ("Term", "t"),
            ("Def", ""),
            ("Def", "d"),
            ("", ""),
            ("", "p"),
        ],
        Some(Extension::EmptyParagraphs),
    );
    assert_eq!(
        blocks,
        [
            Block::DefinitionList(vec![(str("t"), vec![vec![Block::Para(vec![]), para("d")]])]),
            Block::Para(vec![]),
            para("p"),
        ]
    );
}

#[test]
fn styles_keep_the_definition_class_and_no_custom_style() {
    let blocks = read(
        &[("Def", "d"), ("Term", "t"), ("Def", "d1")],
        Some(Extension::Styles),
    );
    assert_eq!(
        blocks,
        [
            div("Definition", para("d")),
            Block::DefinitionList(vec![(str("t"), vec![vec![para("d1")]])]),
        ]
    );
}

#[test]
fn a_list_item_keeps_its_definition_div_and_joins_nothing() {
    let blocks = read(&[("Term", "t"), ("Def|li", "d1"), ("Def|li", "d2")], None);
    assert_eq!(
        blocks,
        [
            div("Definition-Term", para("t")),
            Block::BulletList(vec![
                vec![div("Definition", para("d1"))],
                vec![div("Definition", para("d2"))],
            ]),
        ]
    );
}
