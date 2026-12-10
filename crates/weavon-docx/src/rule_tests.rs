//! Horizontal rules from paragraph borders. Each expected value is the
//! output of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

use weavon_ast::{Block, Inline};
use weavon_core::{Extension, ReaderOptions};

use crate::reader_tests::{Parts, docx, paragraph, read_with};

fn border(sides: &str) -> String {
    let sides: String = sides
        .split(' ')
        .map(|side| format!(r#"<w:{side} w:val="single" w:sz="6" w:space="1" w:color="auto"/>"#))
        .collect();
    format!("<w:pBdr>{sides}</w:pBdr>")
}

fn read(body: &[String], empty_paragraphs: bool) -> Vec<Block> {
    let mut options = ReaderOptions::default();
    if empty_paragraphs {
        options.extensions.enable(Extension::EmptyParagraphs);
    }
    read_with(&docx(&body.concat(), &Parts::default()), &options)
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

#[test]
fn only_a_bottom_border_alone_gives_a_rule() {
    let body = [
        paragraph(&border("bottom"), "a"),
        paragraph(&border("top left bottom right"), "b"),
        paragraph(&border("bottom top"), "c"),
        paragraph(&border("bottom between"), "d"),
        paragraph("", "e"),
    ];
    assert_eq!(
        read(&body, false),
        [
            para("a"),
            Block::HorizontalRule,
            para("b"),
            para("c"),
            para("d"),
            para("e")
        ]
    );
}

#[test]
fn an_empty_paragraph_with_content_drops_its_rule_at_the_start_of_the_body() {
    let bare = format!("<w:p><w:pPr>{}</w:pPr></w:p>", border("bottom"));
    let with_run = paragraph(&border("bottom"), "");
    assert_eq!(
        read(&[with_run.clone(), paragraph("", "t")], false),
        [para("t")]
    );
    assert_eq!(
        read(&[bare.clone(), paragraph("", "t")], false),
        [Block::HorizontalRule, para("t")]
    );
    assert_eq!(
        read(&[with_run.clone(), bare.clone(), paragraph("", "t")], false),
        [Block::HorizontalRule, para("t")]
    );
    assert_eq!(
        read(
            &[paragraph("", "a"), bare, with_run, paragraph("", "t")],
            true
        ),
        [
            para("a"),
            Block::HorizontalRule,
            Block::Para(vec![]),
            Block::HorizontalRule,
            para("t")
        ]
    );
}
