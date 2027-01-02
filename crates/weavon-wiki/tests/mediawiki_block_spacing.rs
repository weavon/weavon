//! Checks the blank lines and the HTML lists of the MediaWiki writer, as Pandoc does.

use weavon_ast::{Block, Pandoc};
use weavon_core::{Context, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let writer = weavon_wiki::writer(format).ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

#[test]
fn mediawiki_writer_spaces_blocks_and_lists_like_pandoc() -> TestResult {
    assert_rows! { write("mediawiki")?:
        ast! { Plain["a" LineBreak] } => "a<br />\n";
        ast! { Para["a"] Plain["x" LineBreak] Para["b"] } => "a\n\nx<br />\nb\n";
        ast! { Para["a"] Para["x" LineBreak] Para["b"] } => "a\n\nx<br />\n\nb\n";
        ast! { Para["a"] Para["x" LineBreak LineBreak] Para["b"] } => "a\n\nx<br />\n<br />\n\nb\n";
        ast! { Para["a"] Para[LineBreak "x"] Para["b"] } => "a\n\n<br />\nx\n\nb\n";
        ast! { Div[Plain["x" LineBreak]] } => "<div>\nx<br />\n</div>\n";
        ast! { Div[Para["x" LineBreak]] } => "<div>\nx<br />\n\n</div>\n";
        ast! { Div[Plain["x" LineBreak] Plain["y"]] } => "<div>\nx<br />\ny\n</div>\n";
        ast! { BulletList[[Plain[_] BulletList[[Plain["z"]]]]] } => "*\n** z\n";
        ast! { BulletList[[Plain["x" LineBreak]]] } => "* x<br />\n";
        ast! { Para["a"] RawBlock "mediawiki" "\n\n" Para["b"] } => "a\n\nb\n";
        ast! { Para["a"] RawBlock "mediawiki" "x\n" Para["b"] } => "a\n\nx\nb\n";
        ast! { Para["a"] RawBlock "mediawiki" "\nx" Para["b"] } => "a\n\nx\nb\n";
        ast! { Para["a"] RawBlock "mediawiki" "x\n\n\n" Para["b"] } => "a\n\nx\n\n\nb\n";
        ast! { RawBlock "mediawiki" "\n" Para["b"] } => "\nb\n";
        ast! { Para["a"] RawBlock "mediawiki" "\n" } => "a\n";
        ast! { Para["a"] RawBlock "html" "\n" Para["b"] } => "a\n\nb\n";
        ast! { Plain["a"] RawBlock "mediawiki" "\n" Plain["b"] } => "a\n\nb\n";
        ast! { Para["a"] RawBlock "mediawiki" "\n" RawBlock "mediawiki" "\n" Para["b"] }
            => "a\n\nb\n";
        ast! { Div[Para[] Para["x"]] } => "<div>\n\nx\n\n</div>\n";
        ast! { Div[Para[] Para[] Para["x"]] } => "<div>\n\nx\n\n</div>\n";
        ast! { Div[Para["x"] Para[] Para["y"]] } => "<div>\nx\n\ny\n\n</div>\n";
        ast! { Div[Plain["x"] Para[]] } => "<div>\nx\n\n</div>\n";
        ast! { Div[Para["x"] Para[]] } => "<div>\nx\n\n</div>\n";
        ast! { Div[BulletList[] Para["x"]] } => "<div>\n\nx\n\n</div>\n";
        ast! { Div[HorizontalRule] } => "<div>\n\n-----\n\n</div>\n";
        ast! { Div[Plain["x"] HorizontalRule] } => "<div>\nx\n\n-----\n\n</div>\n";
        ast! { Div[Para["x"] HorizontalRule] } => "<div>\nx\n\n-----\n\n</div>\n";
        ast! { HorizontalRule } => "-----\n";
        ast! { Plain["x"] HorizontalRule } => "x\n\n-----\n";
        ast! { Para["a"] Para[] Para["b"] } => "a\n\nb\n";
        ast! { Para["a"] Para[] Para[] Para["b"] } => "a\n\nb\n";
        ast! { BlockQuote[Para[] Para["x"]] } => "<blockquote>\n\nx\n</blockquote>\n";
        ast! { Div[Para["x"] RawBlock "mediawiki" "\n\n" Para["y"]] }
            => "<div>\nx\n\ny\n\n</div>\n";
        ast! { Div[Para["x"] RawBlock "mediawiki" "\nr" Para["y"]] }
            => "<div>\nx\n\nr\ny\n\n</div>\n";
        ast! { Div[Para["x"] RawBlock "mediawiki" "\n"] } => "<div>\nx\n\n</div>\n";
        ast! { Div[Plain["x"] RawBlock "mediawiki" "\n\n" Plain["y"]] }
            => "<div>\nx\n\n\ny\n</div>\n";
        ast! { Div[Para[] RawBlock "mediawiki" "\n" Para["y"]] } => "<div>\n\ny\n\n</div>\n";
        ast! { RawBlock "mediawiki" "\n" Para[] Para["y"] } => "y\n";
        ast! { Plain["x"] Para[] Para["y"] } => "x\n\ny\n";
        ast! { Para[] Para["y"] } => "y\n";
        ast! { BulletList[] Para["y"] } => "y\n";
        ast! { BulletList[[Plain["x"]]] RawBlock "mediawiki" "\n" Para["y"] } => "* x\n\ny\n";
        ast! { Div[BulletList[[Plain["a"]]] Para[]] } => "<div>\n* a\n\n</div>\n";
        ast! { Div[Header 1 ["h"] Para[]] } => "<div>\n= h =\n\n</div>\n";
        ast! { Div[CodeBlock "c" Para[] Para["y"]] } => "<div>\n<pre>c</pre>\n\ny\n\n</div>\n";
        ast! { Div[Div[Para[]] Para["y"]] } => "<div>\n<div>\n\n</div>\n\ny\n\n</div>\n";
        ast! { BulletList[[Div[Plain["a"]]] [Plain["z"]]] }
            => "<ul>\n<li><div>\na\n</div></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[Div[]] [Plain["z"]]] }
            => "<ul>\n<li><div>\n</div></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[Plain["x"] Div[Plain["a"]]] [Plain["z"]]] }
            => "<ul>\n<li>x\n<div>\na\n</div></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[RawBlock "mediawiki" ""] [Plain["z"]]] }
            => "<ul>\n<li></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[RawBlock "mediawiki" "r"] [Plain["z"]]] }
            => "<ul>\n<li>r</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[RawBlock "html" "r"] [Plain["z"]]] }
            => "<ul>\n<li>r</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[RawBlock "latex" "r"] [Plain["z"]]] }
            => "<ul>\n<li></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[Plain["x"] RawBlock "mediawiki" "r"] [Plain["z"]]] }
            => "<ul>\n<li>x\nr</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[CodeBlock "c"] [Plain["z"]]] }
            => "<ul>\n<li><pre>c</pre></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[Plain["x"] CodeBlock "c"] [Plain["z"]]] }
            => "<ul>\n<li>x\n<pre>c</pre></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[HorizontalRule] [Plain["z"]]] }
            => "<ul>\n<li>\n\n-----</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[BlockQuote[Para["a"]]] [Plain["z"]]] }
            => "<ul>\n<li><blockquote><p>a</p>\n</blockquote></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[Header 1 ["h"]] [Plain["z"]]] }
            => "<ul>\n<li>= h =</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[LineBlock[["l"]]] [Plain["z"]]] }
            => "<ul>\n<li><p>l</p></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[Plain["x"] Plain["y"]] [Plain["z"]]] }
            => "<ul>\n<li>x\ny</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[Para["x"] Plain["y"]] [Plain["z"]]] }
            => "<ul>\n<li><p>x</p>\ny</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[] [Plain["z"]]] } => "*\n* z\n";
        ast! { BulletList[[BulletList[[Plain["a"]]]] [Plain["z"]]] } => "* ** a\n* z\n";
        ast! { BulletList[[Plain["x"] BulletList[[Plain["a"]]]] [Plain["z"]]] }
            => "* x\n** a\n* z\n";
        ast! { BulletList[[DefinitionList[["t"] ([Plain["d"]])]] [Plain["z"]]] }
            => "* *; t\n*: d\n* z\n";
        ast! { BulletList[[Plain["x"] DefinitionList[["t"] ([Plain["d"]])]] [Plain["z"]]] }
            => "* x\n*; t\n*: d\n* z\n";
        ast! { OrderedList (1 Decimal Period) [[Div[Plain["a"]]]] }
            => "<ol style=\"list-style-type: decimal;\">\n<li><div>\na\n</div></li></ol>\n";
        ast! { OrderedList (1 Decimal Period) [[RawBlock "mediawiki" ""]] }
            => "<ol style=\"list-style-type: decimal;\">\n<li></li></ol>\n";
        ast! { DefinitionList[["t"] ([Div[Plain["a"]]])] }
            => "<dl>\n<dt>t</dt>\n<dd><div>\na\n</div></dd></dl>\n";
        ast! { BulletList[[Para["x"]] [Plain["z"]]] } => "* x\n* z\n";
        ast! { BulletList[[Plain["x"] BulletList[[Plain["a"]]] BulletList[[Plain["a"]]]]
            [Plain["z"]]] }
            => "<ul>\n<li>x\n<ul>\n<li>a</li></ul>\n\n<ul>\n<li>a</li></ul></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[BulletList[[Plain["a"]]] BulletList[[Plain["a"]]]] [Plain["z"]]] }
            => "<ul>\n<li><ul>\n<li>a</li></ul>\n\n<ul>\n<li>a</li></ul></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[BulletList[[Plain["a"]]] Plain["x"]] [Plain["z"]]] }
            => "<ul>\n<li><ul>\n<li>a</li></ul>\n\nx</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[Para["x"] BulletList[[Plain["a"]]]] [Plain["z"]]] }
            => "* x\n** a\n* z\n";
        ast! { BulletList[[Plain["x"] OrderedList (1 Decimal Period) [[Plain["o"]]]] [Plain["z"]]] }
            => "* x\n*# o\n* z\n";
        ast! { BulletList[[Plain["x"] BulletList[[Plain["a"]]] OrderedList (1 Decimal Period)
            [[Plain["o"]]]] [Plain["z"]]] }
            => "<ul>\n<li>x\n<ul>\n<li>a</li></ul>\n\n<ol style=\"list-style-type: decimal;\">\n<li>o</li></ol></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[Plain["x"] DefinitionList[["t"] ([Plain["d"]])] BulletList[[Plain["a"]]]]
            [Plain["z"]]] }
            => "<ul>\n<li>x\n<dl>\n<dt>t</dt>\n<dd>d</dd></dl>\n\n<ul>\n<li>a</li></ul></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[DefinitionList[["t"] ([Plain["d"]])]] [Plain["z"]]] }
            => "* *; t\n*: d\n* z\n";
        ast! { BulletList[[Plain[]] [Plain["z"]]] } => "*\n* z\n";
        ast! { BulletList[[Para[] BulletList[[Plain["a"]]]] [Plain["z"]]] } => "* ** a\n* z\n";
        ast! { OrderedList (1 Decimal Period) [[Plain["x"] CodeBlock "c"]] }
            => "<ol style=\"list-style-type: decimal;\">\n<li>x\n<pre>c</pre></li></ol>\n";
        ast! { OrderedList (1 Decimal Period) [[CodeBlock "c"]] }
            => "<ol style=\"list-style-type: decimal;\">\n<li><pre>c</pre></li></ol>\n";
        ast! { BlockQuote[Para[]] } => "<blockquote>\n</blockquote>\n";
        ast! { BlockQuote[Para[] Para["x"]] } => "<blockquote>\n\nx\n</blockquote>\n";
        ast! { BlockQuote[Para[] Para[] Para["x"]] } => "<blockquote>\n\nx\n</blockquote>\n";
        ast! { BlockQuote[Para[] Plain["x"]] } => "<blockquote>\n\nx\n</blockquote>\n";
        ast! { BlockQuote[Para["x"] Para[]] } => "<blockquote>x\n</blockquote>\n";
        ast! { BlockQuote[Para["x"] Para[] Para["y"]] } => "<blockquote>x\n\ny\n</blockquote>\n";
        ast! { BlockQuote[Plain["x"] Para[] Para["y"]] } => "<blockquote>x\n\ny\n</blockquote>\n";
        ast! { BlockQuote[Para[] HorizontalRule] } => "<blockquote>\n\n-----\n</blockquote>\n";
        ast! { BlockQuote[Para[] BulletList[[Plain["a"]]]] }
            => "<blockquote>\n\n* a\n</blockquote>\n";
        ast! { BlockQuote[RawBlock "mediawiki" "\n" Para["x"]] }
            => "<blockquote>\nx\n</blockquote>\n";
        ast! { Div[Para[] Para["x"]] } => "<div>\n\nx\n\n</div>\n";
        ast! { RawBlock "mediawiki" "\n" Para[] Para["y"] } => "y\n";
        ast! { RawBlock "mediawiki" "\n\n" Para[] Para["y"] } => "\ny\n";
        ast! { RawBlock "mediawiki" "\n" Para["y"] } => "\ny\n";
        ast! { RawBlock "mediawiki" "\n" Para[] } => "\n";
        ast! { RawBlock "mediawiki" "\n" HorizontalRule } => "-----\n";
        ast! { RawBlock "mediawiki" "x\n" Para[] Para["y"] } => "x\n\ny\n";
        ast! { Para[] RawBlock "mediawiki" "\n" Para["y"] } => "y\n";
        ast! { Para["a"] RawBlock "mediawiki" "\n" Para[] Para["y"] } => "a\n\ny\n";
        ast! { Plain["a"] RawBlock "mediawiki" "\n" Para[] Para["y"] } => "a\n\ny\n";
        ast! { Div[RawBlock "mediawiki" "\n" Para[] Para["y"]] } => "<div>\n\ny\n\n</div>\n";
        ast! { BlockQuote[RawBlock "mediawiki" "\n" Para[] Para["y"]] }
            => "<blockquote>\n\ny\n</blockquote>\n";
        ast! { HorizontalRule Para["y"] } => "-----\n\ny\n";
        ast! { RawBlock "mediawiki" "\n" RawBlock "mediawiki" "\n" Para["y"] } => "\n\ny\n";
        ast! { DefinitionList[["t"] ([Div[Plain["a"]]])] }
            => "<dl>\n<dt>t</dt>\n<dd><div>\na\n</div></dd></dl>\n";
        ast! { DefinitionList[["t"] ([CodeBlock "x"])] }
            => "<dl>\n<dt>t</dt>\n<dd><pre>x</pre></dd></dl>\n";
        ast! { DefinitionList[["t"] ([BlockQuote[Plain["a"]]])] }
            => "<dl>\n<dt>t</dt>\n<dd><blockquote>a\n</blockquote></dd></dl>\n";
        ast! { DefinitionList[["t"] ([HorizontalRule])] }
            => "<dl>\n<dt>t</dt>\n<dd>\n\n-----</dd></dl>\n";
        ast! { DefinitionList[["t"] ([RawBlock "mediawiki" "r"])] }
            => "<dl>\n<dt>t</dt>\n<dd>r</dd></dl>\n";
        ast! { DefinitionList[["t"] ([Para["a"] BulletList[[Plain["b"]]]])] } => "; t\n: a\n;* b\n";
        ast! { DefinitionList[["t"] ([BulletList[[Plain["b"]]]])] } => "; t\n: ;* b\n";
        ast! { DefinitionList[["t"] ([BulletList[[Plain["b"]]] Plain["c"]])] }
            => "<dl>\n<dt>t</dt>\n<dd><ul>\n<li>b</li></ul>\n\nc</dd></dl>\n";
        ast! { DefinitionList[["t"] ([Para["a"] Para["b"]])] }
            => "<dl>\n<dt>t</dt>\n<dd><p>a</p>\n<p>b</p></dd></dl>\n";
        ast! { DefinitionList[["t"] ([])] } => "; t\n: \n";
        ast! { DefinitionList[["t"] ([DefinitionList[["u"] ([Plain["d"]])]])] }
            => "; t\n: ;; u\n;: d\n";
        ast! { BulletList[[HorizontalRule] [Plain["z"]]] }
            => "<ul>\n<li>\n\n-----</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[HorizontalRule Plain["x"]] [Plain["z"]]] }
            => "<ul>\n<li>\n\n-----\n\nx</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[CodeBlock "y" HorizontalRule] [Plain["z"]]] }
            => "<ul>\n<li><pre>y</pre>\n\n-----</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[CodeBlock "y" HorizontalRule Plain["x"]] [Plain["z"]]] }
            => "<ul>\n<li><pre>y</pre>\n\n-----\n\nx</li>\n<li>z</li></ul>\n";
        ast! { BulletList[[LineBlock[["l"]]] [Plain["z"]]] }
            => "<ul>\n<li><p>l</p></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[LineBlock[["l"] ["m"]]] [Plain["z"]]] }
            => "<ul>\n<li><p>l<br />\nm</p></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[CodeBlock "y" LineBlock[["l"] ["m"]]] [Plain["z"]]] }
            => "<ul>\n<li><pre>y</pre>\n<p>l<br />\nm</p></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[CodeBlock "y" DefinitionList[["t"] ([Plain["d"]])]] [Plain["z"]]] }
            => "<ul>\n<li><pre>y</pre>\n<dl>\n<dt>t</dt>\n<dd>d</dd></dl></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[DefinitionList[["t"] ([Plain["d"]])] CodeBlock "y"] [Plain["z"]]] }
            => "<ul>\n<li><dl>\n<dt>t</dt>\n<dd>d</dd></dl>\n\n<pre>y</pre></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[BulletList[[Plain["a"]]] CodeBlock "y"] [Plain["z"]]] }
            => "<ul>\n<li><ul>\n<li>a</li></ul>\n\n<pre>y</pre></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[CodeBlock "y" BulletList[[Plain["a"]]]] [Plain["z"]]] }
            => "<ul>\n<li><pre>y</pre>\n<ul>\n<li>a</li></ul></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[BulletList[[Plain["a"]]] Para["x"]] [Plain["z"]]] }
            => "<ul>\n<li><ul>\n<li>a</li></ul>\n\n<p>x</p></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[CodeBlock "y" Para["x"]] [Plain["z"]]] }
            => "<ul>\n<li><pre>y</pre>\n<p>x</p></li>\n<li>z</li></ul>\n";
        ast! { BulletList[[CodeBlock "y" Plain["x"]] [Plain["z"]]] }
            => "<ul>\n<li><pre>y</pre>\nx</li>\n<li>z</li></ul>\n";
    }
    Ok(())
}
