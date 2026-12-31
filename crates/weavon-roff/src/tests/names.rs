use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{CompatMode, Context, Error, Sources, WriterOptions};

use super::{parse, read, render};

fn text(format: &str, source: &str) -> String {
    let doc = parse(format, source);
    let Some(Block::Para(inlines)) = doc.blocks.last() else {
        panic!("Expected a paragraph for {source:?}.");
    };
    weavon_core::shared::stringify(inlines).into()
}

/// The Pandoc oracle gave each expected character.
const NAMES: [(&str, &str); 24] = [
    ("lB", "["),
    ("rB", "]"),
    ("lC", "{"),
    ("rC", "}"),
    ("sh", "#"),
    ("Do", "$"),
    ("ga", "`"),
    ("hy", "\u{2010}"),
    (":o", "ö"),
    ("'e", "é"),
    ("ss", "ß"),
    (",c", "ç"),
    ("*a", "α"),
    ("*W", "Ω"),
    ("dg", "†"),
    ("OK", "✓"),
    ("ua", "↑"),
    ("!=", "≠"),
    ("ne", "≢"),
    ("bu", "·"),
    ("u00e9", "é"),
    // Pandoc knows no name with fewer than four digits.
    ("u41", "\u{fffd}"),
    ("ue", "\u{fffd}"),
    ("xx", "\u{fffd}"),
];

#[test]
fn a_character_name_gives_its_character() {
    for (name, expected) in NAMES {
        for source in [format!("a\\[{name}]b"), format!("a\\C'{name}'b")] {
            if name.contains('\'') && source.contains("\\C") {
                continue;
            }
            assert_eq!(text("man", &source), format!("a{expected}b"), "{source}");
        }
        if name.len() == 2 {
            let source = format!("a\\({name}b");
            assert_eq!(text("man", &source), format!("a{expected}b"), "{source}");
        }
        let source = format!(".Dd January 1, 2026\n.Dt A 1\n.Os\n.Sh A\na\\[{name}]b\n");
        assert_eq!(text("mdoc", &source), format!("a{expected}b"), "{source}");
    }
    for (name, expected) in [("integral", "∫"), ("bracketlefttp", "⎡"), ("tmu", "×")] {
        assert_eq!(
            text("man", &format!("a\\[{name}]b")),
            format!("a{expected}b")
        );
    }
}

#[test]
fn the_reader_knows_the_names_that_the_writer_uses() {
    let words = "Größe naïve café Ελλάδα ± × ÷ § ¿ ∑ ⎧ † ✓ [x] {y} `z` # $";
    let block = Block::Para(vec![Inline::Str(words.into())]);
    let mut options = WriterOptions::default();
    options.prefer_ascii = true;
    let doc = Pandoc {
        blocks: vec![block],
        ..Pandoc::default()
    };
    let source = render("man", &doc, &options, &mut Context::pure()).unwrap();
    assert!(source.is_ascii(), "{source}");
    assert_eq!(text("man", &source), words);
}

const MDOC: &str = ".Dd January 1, 2026\n.Dt A 1\n.Os\n.Sh A\n";

#[test]
fn malformed_character_names_report_the_offending_character_in_compat() {
    for (input, column, unexpected) in [
        (r"a\C'alpha b", 12, '\n'),
        (r"a\C!em!b", 4, '!'),
        (r"a\C'' rest", 5, '\''),
        (r"é\C", 4, '\n'),
    ] {
        for (format, prefix, line, column, ch) in [
            ("man", "", 1, 3, 'C'),
            ("mdoc", MDOC, 5, column, unexpected),
        ] {
            let source = Sources::from_text(format!("{prefix}{input}\n"));
            let err = read(format, &source, &mut Context::pure()).unwrap_err();
            let caret = " ".repeat(column - 1);
            let expected = format!(
                "Error at (line {line}, column {column}):\nunexpected {ch:?}\n{input}\n{caret}^"
            );
            assert!(
                matches!(&err, Error::Parse(message) if message == expected),
                "{err}"
            );
        }
    }
}

#[test]
fn native_keeps_malformed_character_names_and_the_following_text() {
    for input in [r"a\C'alpha b", r"a\C!em!b", r"a\C'' rest", r"é\C"] {
        for (format, prefix) in [("man", ""), ("mdoc", MDOC)] {
            let source = Sources::from_text(format!("{prefix}{input}\n"));
            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let doc = read(format, &source, &mut ctx).unwrap();
            let Some(Block::Para(inlines)) = doc.blocks.last() else {
                panic!("Expected a paragraph for {input:?}.");
            };
            assert_eq!(weavon_core::shared::stringify(inlines), input, "{format}");
        }
    }
}

#[test]
fn quoted_character_names_leave_the_next_escape_intact() {
    for (format, prefix) in [("man", ""), ("mdoc", MDOC)] {
        let source = format!(r"{prefix}a\C'em'\C'integral'\C'u00e9'b\\C!em!");
        assert_eq!(text(format, &source), "a—∫éb\\C!em!");
    }
}
