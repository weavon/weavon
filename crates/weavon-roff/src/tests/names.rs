use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{Context, WriterOptions};

use super::{parse, render};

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
