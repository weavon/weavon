//! Checks when the MediaWiki writer writes a definition list as HTML.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

fn definitions(terms: Vec<(&str, Vec<Vec<Block>>)>) -> Vec<Block> {
    vec![Block::DefinitionList(
        terms
            .into_iter()
            .map(|(term, defs)| (vec![Inline::Str(term.into())], defs))
            .collect(),
    )]
}

#[test]
fn mediawiki_writer_writes_html_definitions_for_blocks_wiki_markup_cannot_hold_like_pandoc()
-> TestResult {
    assert_rows! { write("mediawiki")?:
        definitions(vec![("t", vec![ast! { CodeBlock "x" }])])
            => "<dl>\n<dt>t</dt>\n<dd><pre>x</pre></dd></dl>\n";
        definitions(vec![("t", vec![ast! { RawBlock "html" "<b>x</b>" }])])
            => "<dl>\n<dt>t</dt>\n<dd><b>x</b></dd></dl>\n";
        definitions(vec![("t", vec![ast! { Plain["a"] }]), ("u", vec![ast! { CodeBlock "x" }])])
            => "<dl>\n<dt>t</dt>\n<dd>a</dd>\n<dt>u</dt>\n<dd><pre>x</pre></dd></dl>\n";
        definitions(vec![("t", vec![ast! { Plain["a"] }, ast! { CodeBlock "x" }])])
            => "<dl>\n<dt>t</dt>\n<dd>a</dd>\n<dd><pre>x</pre></dd></dl>\n";
        definitions(vec![("t", vec![ast! { BulletList[[CodeBlock "x"]] }])])
            => "<dl>\n<dt>t</dt>\n<dd><ul>\n<li><pre>x</pre></li></ul></dd></dl>\n";
        definitions(vec![("t", vec![ast! { OrderedList (2 DefaultStyle DefaultDelim)
            [[Plain["a"]]] }])])
            => "<dl>\n<dt>t</dt>\n<dd><ol start=\"2\">\n<li>a</li></ol></dd></dl>\n";
        definitions(vec![("t", vec![ast! { Plain["a"] }, ast! { Plain["b"] }])])
            => "; t\n: a\n: b\n";
        definitions(vec![("t", vec![ast! { BulletList[[Plain["a"]]] }])]) => "; t\n: ;* a\n";
        definitions(vec![("t", vec![ast! { Plain["a"] BulletList[[Plain["b"]]] }])])
            => "; t\n: a\n;* b\n";
        definitions(vec![("t", vec![vec![]])]) => "; t\n: \n";
    }
    Ok(())
}
