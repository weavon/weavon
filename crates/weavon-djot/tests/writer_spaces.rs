//! Checks how the Djot writer writes spaces, as Pandoc does.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc, Target};
use weavon_core::{Context, WrapOption, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>, columns: i64, wrap: WrapOption) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let mut options = WriterOptions::default();
    options.columns = columns;
    options.wrap_text = wrap;
    let writer = weavon_djot::writer("djot").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &options, &mut Context::pure())?;
    Ok(String::from_utf8(output.into_bytes())?)
}

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn para(items: Vec<Inline>) -> Vec<Block> {
    vec![Block::Para(items)]
}

#[test]
fn each_space_after_a_space_is_a_literal_space_like_pandoc() -> TestResult {
    let space = || Inline::Space;
    for (items, columns, expected) in rows! {
        ast! { "a" space() space() "b" }, 72 => "a  b";
        ast! { "a" space() space() space() "b" }, 72 => "a   b";
        ast! { "aaaa" space() space() "bbbb" }, 6 => "aaaa\n bbbb";
        ast! { "aaaa" space() space() space() "bbbb" }, 6 => "aaaa\n  bbbb";
        ast! { "a" SoftBreak space() "b" }, 72 => "a  b";
        ast! { "a" space() SoftBreak "b" }, 72 => "a b";
    } {
        let output = write(para(items.clone()), columns, WrapOption::WrapAuto)?;
        assert_eq!(
            output,
            format!("{expected}\n"),
            "{items:?} at {columns} columns"
        );
    }
    let items = vec![s("aaaa"), space(), space(), s("bbbb")];
    assert_eq!(write(para(items), 6, WrapOption::WrapNone)?, "aaaa  bbbb\n");
    Ok(())
}

#[test]
fn a_line_breaks_at_a_space_in_a_string_like_pandoc() -> TestResult {
    let link = Inline::Link(Box::new((
        Attr::default(),
        ast! { "aaaa bbbb" },
        Target {
            url: "u".into(),
            title: Default::default(),
        },
    )));
    for (blocks, expected) in rows! {
        para(ast! { "aaa bbb ccc" }) => "aaa\nbbb\nccc";
        para(ast! { "aaaa  bbbb" }) => "aaaa\n bbbb";
        para(ast! { " 1. a" }) => "{} 1.\na";
        para(vec![link]) => "[aaaa\nbbbb](u)";
        ast! { OrderedList[[Para["x"]] [Para[" 1. a"]]] } => "1. x\n\n2.  1.\n   a";
    } {
        let output = write(blocks.clone(), 6, WrapOption::WrapAuto)?;
        assert_eq!(output, format!("{expected}\n"), "{blocks:?}");
    }
    for (items, expected) in [
        (ast! { "a  b" }, "a  b"),
        (ast! { "a " _ "b" }, "a  b"),
        (ast! { "a  " }, "a  "),
        (ast! { "a  " SoftBreak "b" }, "a   b"),
        (ast! { "a\n b" }, "a\n{} b"),
    ] {
        let output = write(para(items.clone()), 72, WrapOption::WrapAuto)?;
        assert_eq!(output, format!("{expected}\n"), "{items:?}");
    }
    let items = vec![s("aaaa bbbb cccc")];
    assert_rows! { write?:
        para(items.clone()), 6, WrapOption::WrapNone => "aaaa bbbb cccc\n";
        para(items), 6, WrapOption::WrapPreserve => "aaaa bbbb cccc\n";
    }
    Ok(())
}

#[test]
fn a_space_that_starts_a_line_in_a_string_is_breakable_like_pandoc() -> TestResult {
    for (blocks, columns, expected) in rows! {
        para(ast! { " aaaa" }), 6 => "{}\naaaa";
        para(ast! { "  a" }), 4 => "{}\n a";
        para(ast! { " " "x" }), 3 => "{}\nx";
        para(ast! { "x\n aaaa" }), 6 => "x\n{}\naaaa";
        para(ast! { "x" LineBreak " aaaa" }), 6 => "x\\\n{}\naaaa";
        ast! { OrderedList[[Para["x"] Para[" a"]]] }, 6 => "1. x\n\n   {}\n   a";
        ast! { OrderedList[[Para[" a"]]] }, 4 => "1. \n   a";
        ast! { BulletList[[Para[" aaaa"]]] }, 6 => "- \n  aaaa";
        ast! { BlockQuote[Para[" aaaa"]] }, 6 => "> {}\n> aaaa";
        para(ast! { " a" }), 72 => "{} a";
        para(ast! { " " }), 72 => "{}";
        ast! { OrderedList[[Para[" a"]]] }, 72 => "1.  a";
    } {
        let output = write(blocks.clone(), columns, WrapOption::WrapAuto)?;
        assert_eq!(
            output,
            format!("{expected}\n"),
            "{blocks:?} at {columns} columns"
        );
    }
    Ok(())
}

#[test]
fn a_space_after_a_soft_break_stays_breakable_like_pandoc() -> TestResult {
    let soft = || Inline::SoftBreak;
    for (items, columns, expected) in rows! {
        ast! { "aa" soft() _ "bb" }, 3 => "aa \nbb";
        ast! { "aa" soft() " bb" }, 3 => "aa \nbb";
        ast! { "aa" soft() _ _ "bb" }, 3 => "aa \n bb";
        ast! { "a" soft() _ }, 72 => "a ";
        ast! { "a" soft() " " }, 72 => "a ";
        ast! { "a" soft() _ soft() "b" }, 72 => "a  b";
    } {
        let output = write(para(items.clone()), columns, WrapOption::WrapAuto)?;
        assert_eq!(
            output,
            format!("{expected}\n"),
            "{items:?} at {columns} columns"
        );
    }
    Ok(())
}
