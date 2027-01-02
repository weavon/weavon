//! Checks the style of an HTML ordered list that the MediaWiki writer writes
//! for a list with the default number style.

use weavon_ast::{Block, ListAttributes, ListNumberDelim, ListNumberStyle};

use super::{TestResult, write};

fn ordered(start: i64, style: ListNumberStyle, items: Vec<Vec<Block>>) -> Block {
    Block::ordered_list(
        ListAttributes {
            start,
            style,
            delim: ListNumberDelim::DefaultDelim,
        },
        items,
    )
}

#[test]
fn mediawiki_writer_writes_no_style_for_a_default_style_html_list_like_pandoc() -> TestResult {
    use ListNumberStyle::{Decimal, DefaultStyle};
    assert_rows! { write("mediawiki")?:
        vec![ordered(1, DefaultStyle, vec![ast! { CodeBlock "x" }])]
            => "<ol>\n<li><pre>x</pre></li></ol>\n";
        vec![ordered(1, DefaultStyle, vec![ast! { Plain["a"] CodeBlock "x" }])]
            => "<ol>\n<li>a\n<pre>x</pre></li></ol>\n";
        vec![ordered(2, DefaultStyle, vec![ast! { CodeBlock "x" }])]
            => "<ol start=\"2\">\n<li><pre>x</pre></li></ol>\n";
        vec![ordered(1, DefaultStyle, vec![ast! { Plain["a"] }, ast! { CodeBlock "x" }])]
            => "<ol>\n<li>a</li>\n<li><pre>x</pre></li></ol>\n";
        ast! { BulletList[[Plain["a"] ordered(1, DefaultStyle, vec![ast! { CodeBlock "x" }])]] }
            => "<ul>\n<li>a\n<ol>\n<li><pre>x</pre></li></ol></li></ul>\n";
        vec![ordered(1, Decimal, vec![ast! { CodeBlock "x" }])]
            => "<ol style=\"list-style-type: decimal;\">\n<li><pre>x</pre></li></ol>\n";
        vec![ordered(1, DefaultStyle, vec![ast! { Plain["a"] Plain["b"] }])]
            => "<ol>\n<li>a\nb</li></ol>\n";
    }
    Ok(())
}
