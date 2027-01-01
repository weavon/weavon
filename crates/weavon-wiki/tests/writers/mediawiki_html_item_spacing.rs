//! Checks the empty line that the MediaWiki writer leaves after a nested list
//! or a rule inside an HTML list item or definition.

use weavon_ast::{Block, Inline, ListAttributes};

use super::{TestResult, write};

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn bullets(items: Vec<Vec<Block>>) -> Block {
    Block::BulletList(items)
}

fn definition(blocks: Vec<Block>) -> Block {
    Block::DefinitionList(vec![(vec![Inline::Str("t".into())], vec![blocks])])
}

#[test]
fn mediawiki_writer_leaves_an_empty_line_after_a_nested_list_like_pandoc() -> TestResult {
    let ordered = Block::ordered_list(ListAttributes::default(), vec![vec![plain("b")]]);
    let cases = [
        (
            bullets(vec![vec![
                plain("a"),
                bullets(vec![vec![plain("b")]]),
                para("c"),
            ]]),
            "<ul>\n<li>a\n<ul>\n<li>b</li></ul>\n\n<p>c</p></li></ul>\n",
        ),
        (
            bullets(vec![vec![
                plain("a"),
                bullets(vec![vec![plain("b")]]),
                plain("c"),
            ]]),
            "<ul>\n<li>a\n<ul>\n<li>b</li></ul>\n\nc</li></ul>\n",
        ),
        (
            bullets(vec![vec![plain("a"), ordered, plain("c")]]),
            "<ul>\n<li>a\n<ol>\n<li>b</li></ol>\n\nc</li></ul>\n",
        ),
        (
            definition(vec![bullets(vec![vec![plain("a")]]), para("b")]),
            "<dl>\n<dt>t</dt>\n<dd><ul>\n<li>a</li></ul>\n\n<p>b</p></dd></dl>\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write("mediawiki", vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn mediawiki_writer_surrounds_a_rule_in_an_item_with_empty_lines_like_pandoc() -> TestResult {
    let cases = [
        (
            bullets(vec![vec![plain("a"), Block::HorizontalRule]]),
            "<ul>\n<li>a\n\n-----</li></ul>\n",
        ),
        (
            bullets(vec![vec![plain("a"), Block::HorizontalRule, plain("c")]]),
            "<ul>\n<li>a\n\n-----\n\nc</li></ul>\n",
        ),
        (
            bullets(vec![vec![Block::HorizontalRule, plain("a")]]),
            "<ul>\n<li>\n\n-----\n\na</li></ul>\n",
        ),
        (
            definition(vec![Block::HorizontalRule]),
            "<dl>\n<dt>t</dt>\n<dd>\n\n-----</dd></dl>\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write("mediawiki", vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn mediawiki_writer_keeps_a_code_block_in_an_item_tight() -> TestResult {
    let code = Block::CodeBlock(Box::new((Default::default(), "x".into())));
    assert_eq!(
        write(
            "mediawiki",
            vec![bullets(vec![vec![plain("a"), code, plain("c")]])]
        )?,
        "<ul>\n<li>a\n<pre>x</pre>\nc</li></ul>\n"
    );
    Ok(())
}
