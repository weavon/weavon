//! Checks the empty line that the MediaWiki writer leaves after a nested list
//! or a rule inside an HTML list item or definition.

use weavon_ast::{Block, Inline, ListAttributes};

use super::{TestResult, write};

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

#[test]
fn mediawiki_writer_leaves_an_empty_line_after_a_nested_list_like_pandoc() -> TestResult {
    let ordered = Block::ordered_list(ListAttributes::default(), vec![vec![plain("b")]]);
    assert_rows! { write("mediawiki")?:
        ast! { BulletList[[Plain["a"] BulletList[[Plain["b"]]] Para["c"]]] }
            => "<ul>\n<li>a\n<ul>\n<li>b</li></ul>\n\n<p>c</p></li></ul>\n";
        ast! { BulletList[[Plain["a"] BulletList[[Plain["b"]]] Plain["c"]]] }
            => "<ul>\n<li>a\n<ul>\n<li>b</li></ul>\n\nc</li></ul>\n";
        ast! { BulletList[[Plain["a"] ordered Plain["c"]]] }
            => "<ul>\n<li>a\n<ol>\n<li>b</li></ol>\n\nc</li></ul>\n";
        ast! { DefinitionList[["t"] ([BulletList[[Plain["a"]]] Para["b"]])] }
            => "<dl>\n<dt>t</dt>\n<dd><ul>\n<li>a</li></ul>\n\n<p>b</p></dd></dl>\n";
    }
    Ok(())
}

#[test]
fn mediawiki_writer_surrounds_a_rule_in_an_item_with_empty_lines_like_pandoc() -> TestResult {
    assert_rows! { write("mediawiki")?:
        ast! { BulletList[[Plain["a"] HorizontalRule]] } => "<ul>\n<li>a\n\n-----</li></ul>\n";
        ast! { BulletList[[Plain["a"] HorizontalRule Plain["c"]]] }
            => "<ul>\n<li>a\n\n-----\n\nc</li></ul>\n";
        ast! { BulletList[[HorizontalRule Plain["a"]]] } => "<ul>\n<li>\n\n-----\n\na</li></ul>\n";
        ast! { DefinitionList[["t"] ([HorizontalRule])] }
            => "<dl>\n<dt>t</dt>\n<dd>\n\n-----</dd></dl>\n";
    }
    Ok(())
}

#[test]
fn mediawiki_writer_keeps_a_code_block_in_an_item_tight() -> TestResult {
    let code = Block::CodeBlock(Box::new((Default::default(), "x".into())));
    assert_rows! { write("mediawiki")?:
        ast! { BulletList[[Plain["a"] code Plain["c"]]] }
            => "<ul>\n<li>a\n<pre>x</pre>\nc</li></ul>\n";
    }
    Ok(())
}
