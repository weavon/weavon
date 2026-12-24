//! Checks the text next to markup, white space and addresses. The expected
//! trees are the output of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

use weavon_ast::{Attr, Block, Inline, Target};
use weavon_core::{Context, Reader, ReaderOptions, Sources, default_extensions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn read(format: &str, input: &str) -> TestResult<Vec<Block>> {
    let Some(Reader::Text(reader)) = weavon_light::reader(format) else {
        return Err("Missing reader.".into());
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(format);
    let doc = reader.read(&Sources::from_text(input), &options, &mut Context::pure())?;
    Ok(doc.blocks)
}

/// Splits the text into words. A line break in the text is `line`.
fn words(text: &str, line: &Inline) -> Vec<Inline> {
    text.split_inclusive([' ', '\n'])
        .flat_map(|part| {
            let word = part.trim_end_matches([' ', '\n']);
            let space = match part.strip_prefix(word) {
                Some(" ") => Some(Inline::Space),
                Some("\n") => Some(line.clone()),
                _ => None,
            };
            [Some(Inline::Str(word.into())), space]
        })
        .flatten()
        .collect()
}

#[test]
fn text_without_markup_is_words() -> TestResult {
    let cases = [
        (
            "textile",
            "one\ttwo  \nthree_x_ four.",
            "one two\nthree_x_ four.",
        ),
        ("textile", "say xABC(all b) now", "say xABC(all b) now"),
        (
            "muse",
            "one#two\t three\nfour.five",
            "one#two three\nfour.five",
        ),
        ("t2t", "one_two a-b\ntwo.", "one_two a-b\ntwo."),
        ("haddock", "one#two a_b\nfive", "one#two a_b\nfive"),
    ];
    for (format, input, expected) in cases {
        let line = if format == "textile" {
            Inline::LineBreak
        } else {
            Inline::SoftBreak
        };
        let expected = vec![Block::Para(words(expected, &line))];
        assert_eq!(read(format, input)?, expected, "{format} {input:?}");
    }
    Ok(())
}

#[test]
fn markup_ends_the_text_before_it() -> TestResult {
    let str = |text: &str| Inline::Str(text.into());
    let link = |label: &str, url: &str| {
        Inline::link(Attr::default(), vec![str(label)], Target::new(url, ""))
    };
    let cases = [
        (
            "textile",
            "say ABC(all b) now",
            vec![
                str("say"),
                Inline::Space,
                str("ABC (all b)"),
                Inline::Space,
                str("now"),
            ],
        ),
        (
            "haddock",
            "three/four/ a",
            vec![
                str("three"),
                Inline::Emph(vec![str("four")]),
                Inline::Space,
                str("a"),
            ],
        ),
        (
            "t2t",
            "one www.a.org, x@y.org --c--",
            vec![
                str("one"),
                Inline::Space,
                link("www.a.org,", "www.a.org,"),
                Inline::Space,
                link("mailto:x@y.org", "x@y.org"),
                Inline::Space,
                Inline::Strikeout(vec![str("c")]),
            ],
        ),
    ];
    for (format, input, expected) in cases {
        assert_eq!(
            read(format, input)?,
            [Block::Para(expected)],
            "{format} {input:?}"
        );
    }
    Ok(())
}
