//! Checks how the MediaWiki writer writes a line block inside an HTML list
//! item or definition.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn plain(text: &str) -> Block {
    Block::Plain(vec![s(text)])
}

fn lines(lines: &[&str]) -> Block {
    Block::LineBlock(lines.iter().map(|line| vec![s(line)]).collect())
}

#[test]
fn mediawiki_writer_writes_a_line_block_in_an_item_as_a_paragraph_like_pandoc() -> TestResult {
    let code = Block::CodeBlock(Box::new((Default::default(), "x".into())));
    let cases = [
        (
            Block::BulletList(vec![vec![lines(&["a", "b"])]]),
            "<ul>\n<li><p>a<br />\nb</p></li></ul>\n",
        ),
        (
            Block::BulletList(vec![vec![plain("a"), lines(&["b"])]]),
            "<ul>\n<li>a\n<p>b</p></li></ul>\n",
        ),
        (
            Block::BulletList(vec![vec![lines(&["a"]), plain("c")]]),
            "<ul>\n<li><p>a</p>\nc</li></ul>\n",
        ),
        (
            Block::BulletList(vec![vec![lines(&["a"])], vec![plain("b")]]),
            "<ul>\n<li><p>a</p></li>\n<li>b</li></ul>\n",
        ),
        (
            Block::BulletList(vec![vec![lines(&["a"]), code]]),
            "<ul>\n<li><p>a</p>\n<pre>x</pre></li></ul>\n",
        ),
        (
            Block::DefinitionList(vec![(vec![s("t")], vec![vec![lines(&["a", "b"])]])]),
            "<dl>\n<dt>t</dt>\n<dd><p>a<br />\nb</p></dd></dl>\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write("mediawiki", vec![block])?, expected);
    }
    Ok(())
}
