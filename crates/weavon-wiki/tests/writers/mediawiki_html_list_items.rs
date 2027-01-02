//! Checks which list items make the MediaWiki writer write an HTML list.

use weavon_ast::Block;

use super::{TestResult, write};

#[test]
fn mediawiki_writer_writes_an_html_list_for_items_wiki_lists_cannot_hold_like_pandoc() -> TestResult
{
    assert_rows! { write("mediawiki")?:
        ast! { BulletList[[CodeBlock "x"]] } => "<ul>\n<li><pre>x</pre></li></ul>\n";
        ast! { BulletList[[Div[]]] } => "<ul>\n<li><div>\n</div></li></ul>\n";
        ast! { BulletList[[Div[Plain["a"]]] [Plain["b"]]] }
            => "<ul>\n<li><div>\na\n</div></li>\n<li>b</li></ul>\n";
        ast! { BulletList[[RawBlock "html" "x"]] } => "<ul>\n<li>x</li></ul>\n";
        ast! { BulletList[[Plain["a"] Plain["b"]]] } => "<ul>\n<li>a\nb</li></ul>\n";
        ast! { BulletList[[Plain["a"] CodeBlock "x"]] } => "<ul>\n<li>a\n<pre>x</pre></li></ul>\n";
        ast! { BulletList[[CodeBlock "x" Para["a"]]] }
            => "<ul>\n<li><pre>x</pre>\n<p>a</p></li></ul>\n";
        ast! { BulletList[[Plain["a"]] [CodeBlock "x"]] }
            => "<ul>\n<li>a</li>\n<li><pre>x</pre></li></ul>\n";
        ast! { BulletList[[Plain["a"] BulletList[[Plain["b"] Plain["c"]]]]] }
            => "<ul>\n<li>a\n<ul>\n<li>b\nc</li></ul></li></ul>\n";
        ast! { BulletList[[Plain["a"] BulletList[[CodeBlock "x"]]]] }
            => "<ul>\n<li>a\n<ul>\n<li><pre>x</pre></li></ul></li></ul>\n";
        ast! { BulletList[[Plain["a"]]] } => "* a\n";
        ast! { BulletList[[Para["a"]] [Para["b"]]] } => "* a\n* b\n";
        ast! { BulletList[[Plain["a"] BulletList[[Plain["b"]]]]] } => "* a\n** b\n";
        ast! { BulletList[[]] } => "*\n";
    }
    Ok(())
}

#[test]
fn mediawiki_writer_checks_a_definition_list_inside_a_list_item_like_pandoc() -> TestResult {
    let definitions =
        |definition: Vec<Block>| Block::DefinitionList(vec![(ast! { "term" }, vec![definition])]);
    assert_rows! { write("mediawiki")?:
        ast! { BulletList[[Para["item"] definitions(ast! { Para["one"] Para["two"] })]] }
            => "<ul>\n<li><p>item</p>\n<dl>\n<dt>term</dt>\n<dd><p>one</p>\n<p>two</p></dd></dl></li></ul>\n";
        ast! { BulletList[[Para["item"] definitions(ast! { Plain["one"] })]] }
            => "* item\n*; term\n*: one\n";
        ast! { BulletList[[Para["a"] BulletList[[Para["b"]
            definitions(ast! { Para["c"] CodeBlock "x" })]]]] }
            => "<ul>\n<li><p>a</p>\n<ul>\n<li><p>b</p>\n<dl>\n<dt>term</dt>\n<dd><p>c</p>\n<pre>x</pre></dd></dl></li></ul></li></ul>\n";
    }
    Ok(())
}
