//! Checks the text next to markup, white space and addresses. The expected
//! trees are the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Attr, Block, Inline, Target};
use weavon_core::{Context, Reader, ReaderOptions, Sources, default_extensions};

include!("../../weavon-native/tests/shared/table.rs");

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
    for (format, input, expected) in rows! {
        "textile", "one\ttwo  \nthree_x_ four." => "one two\nthree_x_ four.";
        "textile", "say xABC(all b) now" => "say xABC(all b) now";
        "muse", "one#two\t three\nfour.five" => "one#two three\nfour.five";
        "t2t", "one_two a-b\ntwo." => "one_two a-b\ntwo.";
        "haddock", "one#two a_b\nfive" => "one#two a_b\nfive";
    } {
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
    for (format, input, expected) in rows! {
        "textile", "say ABC(all b) now" => ast! { "say" _ "ABC (all b)" _ "now" };
        "haddock", "three/four/ a" => ast! { "three" Emph["four"] _ "a" };
        "t2t", "one www.a.org, x@y.org --c--"
            => ast! { "one" _ link("www.a.org,", "www.a.org,") _ link("mailto:x@y.org", "x@y.org") _
                Strikeout["c"] };
    } {
        assert_eq!(
            read(format, input)?,
            [Block::Para(expected)],
            "{format} {input:?}"
        );
    }
    Ok(())
}
