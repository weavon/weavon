//! The Pandoc oracle gave each expected document.

use weavon_ast::{Block, Inline};
use weavon_core::{Context, PureHost};

use super::read;

fn inlines(input: &str) -> Vec<Inline> {
    let doc = read(input, &mut Context::new(Box::new(PureHost::default()))).expect("read");
    match <[Block; 1]>::try_from(doc.blocks) {
        Ok([Block::Para(inlines)]) => inlines,
        other => panic!("unexpected blocks {other:?}"),
    }
}

#[test]
fn emphasis_ends_at_the_first_marker() {
    let emph = Inline::Emph;
    let strong = Inline::Strong;
    for (input, expected) in rows! {
        "*a *b" => ast! { emph(ast! { "a" }) "b" };
        "*a ** b*" => ast! { emph(ast! { "a" }) "*" _ "b*" };
        "*a*b c*" => ast! { emph(ast! { "a" }) "b" _ "c*" };
        "*a\n*b*" => ast! { emph(ast! { "a" }) "b*" };
        "(*a *)" => ast! { "(" emph(ast! { "a" }) ")" };
        "*a ``b*c`` d*" => ast! { emph(ast! { "a" _ "``b" }) "c``" _ "d*" };
        "*a :sub:`x` *" => vec![emph(ast! { "a" _ ":sub:`x`" })];
        "**a **b** c**" => ast! { strong(ast! { "a" }) "b**" _ "c**" };
        "***a***" => ast! { strong(ast! { "*a" }) "*" };
        "*a ***b*** c*" => ast! { emph(ast! { "a" }) strong(ast! { "b" }) "*" _ "c*" };
        "**a *b*" => ast! { "**a" _ emph(ast! { "b" }) };
    } {
        assert_eq!(inlines(input), expected, "{input}");
    }
}

#[test]
fn adjacent_inlines_of_one_kind_join() {
    let emph = Inline::Emph;
    for (input, expected) in rows! {
        "*a **b** c*" => ast! { emph(ast! { "a" "b" }) "*" _ "c*" };
        "*a*\\ *b*\\ *c*" => vec![emph(ast! { "a" "b" "c" })];
        ":sub:`a`\\ :sub:`b`" => ast! { Subscript["a" "b"] };
        ":sup:`a`\\ :sup:`b`" => ast! { Superscript["a" "b"] };
        "**a**\\ **b**" => ast! { Strong["a" "b"] };
        "**a**\\ *b*" => ast! { Strong["a"] emph(ast! { "b" }) };
    } {
        assert_eq!(inlines(input), expected, "{input}");
    }
}
