//! The Pandoc oracle gave each expected text.

use weavon_ast::{Block, Inline};
use weavon_core::WriterOptions;

use super::write;

#[test]
fn a_comment_separates_one_pair_of_blocks() {
    let list = Block::BulletList(vec![vec![Block::Plain(vec![Inline::Str("a".into())])]]);
    let code = Block::code_block(Default::default(), "x".into());
    for (blocks, expected) in rows! {
        ast! { BlockQuote[Para["a"]] BlockQuote[Para["b"]] BlockQuote[Para["c"]]
            BlockQuote[Para["d"]] }
            => "   a\n\n..\n\n   b\n\n   c\n\n..\n\n   d\n";
        ast! { list BlockQuote[Para["b"]] BlockQuote[Para["c"]] } => "- a\n\n..\n\n   b\n\n   c\n";
        ast! { code BlockQuote[Para["b"]] BlockQuote[Para["c"]] }
            => "::\n\n   x\n\n..\n\n   b\n\n   c\n";
    } {
        assert_eq!(write(blocks, &WriterOptions::default()), expected);
    }
}

#[test]
fn an_empty_block_keeps_the_blank_line_before_it() {
    for (blocks, expected) in rows! {
        ast! { Para["p"] RawBlock "rst" "" Para["q"] } => "p\n\nq\n";
        ast! { BlockQuote[Para["a"]] RawBlock "rst" "" BlockQuote[Para["b"]] }
            => "   a\n\n..\n\n   b\n";
        ast! { BlockQuote[Para["a"]] RawBlock "rst" "" Plain["q"] } => "   a\n\nq";
        ast! { BlockQuote[Para["a"]] Plain[] BlockQuote[Para["b"]] } => "   a\n\n   b\n";
    } {
        assert_eq!(write(blocks, &WriterOptions::default()), expected);
    }
}
