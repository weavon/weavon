//! Checks how the MediaWiki writer writes a div or a header inside an HTML
//! list item or definition.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

#[test]
fn mediawiki_writer_writes_div_content_in_an_item_as_html_like_pandoc() -> TestResult {
    let attr = Attr {
        id: "i".into(),
        classes: vec!["c".into()],
        attributes: Vec::new(),
    };
    assert_rows! { write("mediawiki")?:
        ast! { BulletList[[Div[Para["a"]]]] } => "<ul>\n<li><div>\n<p>a</p>\n</div></li></ul>\n";
        ast! { BulletList[[Div[Para["a"] Para["b"]]]] }
            => "<ul>\n<li><div>\n<p>a</p>\n<p>b</p>\n</div></li></ul>\n";
        ast! { BulletList[[Div[BulletList[[Plain["a"]]]]]] }
            => "<ul>\n<li><div>\n<ul>\n<li>a</li></ul>\n\n</div></li></ul>\n";
        ast! { BulletList[[Div[HorizontalRule]]] }
            => "<ul>\n<li><div>\n\n-----\n\n</div></li></ul>\n";
        ast! { BulletList[[Div[Div[Para["a"]]]]] }
            => "<ul>\n<li><div>\n<div>\n<p>a</p>\n</div>\n\n</div></li></ul>\n";
        ast! { BulletList[[(Block::Div(Box::new((attr, ast! { Para["a"] }))))]] }
            => "<ul>\n<li><div id=\"i\" class=\"c\">\n<p>a</p>\n</div></li></ul>\n";
        ast! { DefinitionList[["t"] ([Div[Para["a"]]])] }
            => "<dl>\n<dt>t</dt>\n<dd><div>\n<p>a</p>\n</div></dd></dl>\n";
        ast! { BulletList[[Div[Plain["a"]] Plain["c"]]] }
            => "<ul>\n<li><div>\na\n</div>\n\nc</li></ul>\n";
        ast! { BulletList[[Div[] Plain["c"]]] } => "<ul>\n<li><div>\n</div>\n\nc</li></ul>\n";
    }
    Ok(())
}

#[test]
fn mediawiki_writer_leaves_an_empty_line_after_a_header_in_an_item_like_pandoc() -> TestResult {
    let header = Block::header(2, Attr::default(), vec![s("h")]);
    assert_rows! { write("mediawiki")?:
        ast! { BulletList[[header Plain["c"]]] } => "<ul>\n<li>== h ==\n\nc</li></ul>\n";
    }
    Ok(())
}
