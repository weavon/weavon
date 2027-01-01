//! Checks which list items make the MediaWiki writer write an HTML list.

use weavon_ast::{Attr, Block, Format, Inline};

use super::{TestResult, write};

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn code(text: &str) -> Block {
    Block::CodeBlock(Box::new((Attr::default(), text.into())))
}

fn div(blocks: Vec<Block>) -> Block {
    Block::Div(Box::new((Attr::default(), blocks)))
}

#[test]
fn mediawiki_writer_writes_an_html_list_for_items_wiki_lists_cannot_hold_like_pandoc() -> TestResult
{
    let bullets = |items: Vec<Vec<Block>>| Block::BulletList(items);
    let cases = [
        (
            vec![bullets(vec![vec![code("x")]])],
            "<ul>\n<li><pre>x</pre></li></ul>\n",
        ),
        (
            vec![bullets(vec![vec![div(vec![])]])],
            "<ul>\n<li><div>\n</div></li></ul>\n",
        ),
        (
            vec![bullets(vec![vec![div(vec![plain("a")])], vec![plain("b")]])],
            "<ul>\n<li><div>\na\n</div></li>\n<li>b</li></ul>\n",
        ),
        (
            vec![bullets(vec![vec![Block::raw_block(
                Format("html".into()),
                "x".into(),
            )]])],
            "<ul>\n<li>x</li></ul>\n",
        ),
        (
            vec![bullets(vec![vec![plain("a"), plain("b")]])],
            "<ul>\n<li>a\nb</li></ul>\n",
        ),
        (
            vec![bullets(vec![vec![plain("a"), code("x")]])],
            "<ul>\n<li>a\n<pre>x</pre></li></ul>\n",
        ),
        (
            vec![bullets(vec![vec![code("x"), para("a")]])],
            "<ul>\n<li><pre>x</pre>\n<p>a</p></li></ul>\n",
        ),
        (
            vec![bullets(vec![vec![plain("a")], vec![code("x")]])],
            "<ul>\n<li>a</li>\n<li><pre>x</pre></li></ul>\n",
        ),
        (
            vec![bullets(vec![vec![
                plain("a"),
                bullets(vec![vec![plain("b"), plain("c")]]),
            ]])],
            "<ul>\n<li>a\n<ul>\n<li>b\nc</li></ul></li></ul>\n",
        ),
        (
            vec![bullets(vec![vec![
                plain("a"),
                bullets(vec![vec![code("x")]]),
            ]])],
            "<ul>\n<li>a\n<ul>\n<li><pre>x</pre></li></ul></li></ul>\n",
        ),
        (vec![bullets(vec![vec![plain("a")]])], "* a\n"),
        (
            vec![bullets(vec![vec![para("a")], vec![para("b")]])],
            "* a\n* b\n",
        ),
        (
            vec![bullets(vec![vec![
                plain("a"),
                bullets(vec![vec![plain("b")]]),
            ]])],
            "* a\n** b\n",
        ),
        (vec![bullets(vec![vec![]])], "*\n"),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("mediawiki", blocks)?, expected);
    }
    Ok(())
}

#[test]
fn mediawiki_writer_checks_a_definition_list_inside_a_list_item_like_pandoc() -> TestResult {
    let definitions = |definition: Vec<Block>| {
        Block::DefinitionList(vec![(vec![Inline::Str("term".into())], vec![definition])])
    };
    let cases = [
        (
            vec![Block::BulletList(vec![vec![
                para("item"),
                definitions(vec![para("one"), para("two")]),
            ]])],
            "<ul>\n<li><p>item</p>\n<dl>\n<dt>term</dt>\n<dd><p>one</p>\n<p>two</p></dd></dl></li></ul>\n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                para("item"),
                definitions(vec![plain("one")]),
            ]])],
            "* item\n*; term\n*: one\n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                para("a"),
                Block::BulletList(vec![vec![
                    para("b"),
                    definitions(vec![para("c"), code("x")]),
                ]]),
            ]])],
            "<ul>\n<li><p>a</p>\n<ul>\n<li><p>b</p>\n<dl>\n<dt>term</dt>\n<dd><p>c</p>\n<pre>x</pre></dd></dl></li></ul></li></ul>\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("mediawiki", blocks)?, expected);
    }
    Ok(())
}
