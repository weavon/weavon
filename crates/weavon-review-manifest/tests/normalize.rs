//! The block kinds, the formats and the normalization.

mod common;

use common::TestResult;
use weavon_review_manifest::{
    BlockKind, NormalizedText, SourceBlockFormat, SourceFormat, Whitespace,
};

fn normalized(kind: BlockKind, text: &str) -> String {
    NormalizedText::new(kind, text).as_str().to_owned()
}

#[test]
fn there_are_14_block_kinds_and_only_code_and_raw_blocks_are_verbatim() -> TestResult {
    let names: Vec<&str> = BlockKind::ALL.iter().map(|kind| kind.as_str()).collect();
    assert_eq!(
        names,
        [
            "plain",
            "para",
            "line_block",
            "code_block",
            "raw_block",
            "blockquote",
            "ordered_list",
            "bullet_list",
            "definition_list",
            "heading",
            "horizontal_rule",
            "table",
            "figure",
            "div",
        ]
    );
    let text = "  if x:\n\n\t  return  1\r\n";
    for kind in BlockKind::ALL {
        assert_eq!(kind.as_str().parse::<BlockKind>()?, *kind);
        let is_verbatim = matches!(kind, BlockKind::CodeBlock | BlockKind::RawBlock);
        assert_eq!(
            kind.whitespace() == Whitespace::PreserveVerbatim,
            is_verbatim
        );
        let expected = if is_verbatim { text } else { "if x: return 1" };
        assert_eq!(normalized(*kind, text), expected, "{kind}");
    }
    Ok(())
}

#[test]
fn each_of_the_10_text_formats_has_a_block_format() -> TestResult {
    let formats: Vec<SourceBlockFormat> = SourceFormat::ALL
        .iter()
        .filter_map(|format| format.block_format())
        .collect();
    assert_eq!(SourceBlockFormat::ALL.len(), 10);
    for format in SourceBlockFormat::ALL {
        assert_eq!(formats.iter().filter(|found| *found == format).count(), 1);
        let source: SourceFormat = format.as_str().parse()?;
        assert_eq!(source.block_format(), Some(*format));
    }
    assert_eq!(SourceFormat::Docx.block_format(), None);
    assert_eq!(SourceFormat::Other.block_format(), None);
    Ok(())
}

#[test]
fn prose_keeps_the_spaces_that_are_content() {
    for text in [
        "10\u{A0}km",
        "\u{3000}\u{4E2D}\u{6587}",
        "a\u{2009}b",
        "a\u{200B}b",
    ] {
        assert_eq!(normalized(BlockKind::Para, text), text);
    }
}

#[test]
fn an_indentation_change_changes_only_the_digest_of_a_code_block() {
    let (before, after) = ("if x:\n  return", "if x:\n    return");
    let digest = |kind, text| NormalizedText::new(kind, text).digest();
    assert_ne!(
        digest(BlockKind::CodeBlock, before),
        digest(BlockKind::CodeBlock, after)
    );
    assert_eq!(
        digest(BlockKind::Para, before),
        digest(BlockKind::Para, after)
    );
}

#[test]
fn the_text_is_in_normalization_form_c() {
    let cases = [
        ("cafe\u{301}", "caf\u{E9}"),
        ("\u{212B}", "\u{C5}"),
        ("a\u{302}\u{323}", "\u{1EAD}"),
        ("a\u{323}\u{302}", "\u{1EAD}"),
        ("\u{1E69}", "\u{1E69}"),
        ("s\u{307}\u{323}", "\u{1E69}"),
        ("\u{1100}\u{1161}\u{11A8}", "\u{AC01}"),
        ("\u{AC00}\u{11A8}", "\u{AC01}"),
        ("\u{AC00}\u{11A7}", "\u{AC00}\u{11A7}"),
        ("\u{958}", "\u{915}\u{93C}"),
        ("\u{F900}", "\u{8C48}"),
        ("\u{2ADC}", "\u{2ADD}\u{338}"),
        ("\u{301}e", "\u{301}e"),
        ("a\u{5AE}\u{300}\u{315}b", "\u{E0}\u{5AE}\u{315}b"),
        ("a\u{1AD3}\u{316}", "a\u{316}\u{1AD3}"),
        ("\u{FB01}", "\u{FB01}"),
    ];
    for (text, expected) in cases {
        for kind in [BlockKind::Para, BlockKind::CodeBlock] {
            assert_eq!(normalized(kind, text), expected, "{text:?}");
        }
        assert_eq!(normalized(BlockKind::Para, expected), expected, "stable");
    }
}
