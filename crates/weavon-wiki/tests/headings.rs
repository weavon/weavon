//! Checks the heading marks of the MediaWiki and DokuWiki writers.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, Output, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_wiki::writer(format).ok_or("Missing writer.")?;
    let Output::Text(mut text) =
        writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?
    else {
        return Err("Expected text output.".into());
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text.to_string())
}

fn header(level: i64, id: &str) -> Block {
    Block::header(level, Attr::new(id, vec![], vec![]), ast! { "a" })
}

#[test]
fn wiki_writers_write_heading_marks_for_any_level_like_pandoc() -> TestResult {
    let para = || Block::Para(vec![Inline::Str("b".into())]);
    assert_rows! { write("mediawiki")?:
        ast! { Header 6 ["a"] } => "====== a ======\n";
        ast! { Header 7 ["a"] } => "======= a =======\n";
        ast! { Header 0 ["a"] } => "a\n";
        ast! { Header -5 ["a"] } => "a\n";
        ast! { Header 0 ["a"] para() } => "a\n\nb\n";
        ast! { Header 0 {"i"} ["a"] } => "<span id=\"i\"></span>\na\n";
        ast! { Header 7 {"i"} ["a"] } => "<span id=\"i\"></span>\n======= a =======\n";
    }
    assert_rows! { write("dokuwiki")?:
        ast! { Header 6 ["a"] } => "= a =\n";
        ast! { Header 1 ["a"] } => "====== a ======\n";
        ast! { Header 0 ["a"] } => "======= a =======\n";
        ast! { Header -5 ["a"] } => "============ a ============\n";
        ast! { Header 7 ["a"] } => " a \n";
        ast! { Header 100 ["a"] } => " a \n";
    }
    Ok(())
}

#[test]
fn deep_heading_marks_count_against_the_output_limit() {
    assert!(write("mediawiki", vec![header(i64::MAX, "")]).is_err());
    assert!(write("dokuwiki", vec![header(i64::MIN, "")]).is_err());
}
