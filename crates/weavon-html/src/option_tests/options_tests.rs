use super::*;

#[test]
fn wrap_none() {
    let mut options = WriterOptions::default();
    options.wrap_text = WrapOption::WrapNone;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Str", "c": "one"}, {"t": "Space"}, {"t": "Str", "c": "two"}, {"t": "Space"}, {"t": "Str", "c": "three"}, {"t": "Space"}, {"t": "Str", "c": "four"}, {"t": "Space"}, {"t": "Str", "c": "five"}, {"t": "Space"}, {"t": "Str", "c": "six"}, {"t": "Space"}, {"t": "Str", "c": "seven"}, {"t": "Space"}, {"t": "Str", "c": "eight"}, {"t": "SoftBreak"}, {"t": "Str", "c": "nine"}, {"t": "Space"}, {"t": "Str", "c": "ten"}, {"t": "LineBreak"}, {"t": "Str", "c": "end"}]}]}"###;
    let expected = "<p>one two three four five six seven eight nine ten<br />\nend</p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn wrap_preserve() {
    let mut options = WriterOptions::default();
    options.wrap_text = WrapOption::WrapPreserve;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Str", "c": "one"}, {"t": "Space"}, {"t": "Str", "c": "two"}, {"t": "Space"}, {"t": "Str", "c": "three"}, {"t": "Space"}, {"t": "Str", "c": "four"}, {"t": "Space"}, {"t": "Str", "c": "five"}, {"t": "Space"}, {"t": "Str", "c": "six"}, {"t": "Space"}, {"t": "Str", "c": "seven"}, {"t": "Space"}, {"t": "Str", "c": "eight"}, {"t": "SoftBreak"}, {"t": "Str", "c": "nine"}, {"t": "Space"}, {"t": "Str", "c": "ten"}, {"t": "LineBreak"}, {"t": "Str", "c": "end"}]}]}"###;
    let expected = "<p>one two three four five six seven eight\nnine ten<br />\nend</p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn columns_20() {
    let mut options = WriterOptions::default();
    options.columns = 20;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Str", "c": "one"}, {"t": "Space"}, {"t": "Str", "c": "two"}, {"t": "Space"}, {"t": "Str", "c": "three"}, {"t": "Space"}, {"t": "Str", "c": "four"}, {"t": "Space"}, {"t": "Str", "c": "five"}, {"t": "Space"}, {"t": "Str", "c": "six"}, {"t": "Space"}, {"t": "Str", "c": "seven"}, {"t": "Space"}, {"t": "Str", "c": "eight"}, {"t": "SoftBreak"}, {"t": "Str", "c": "nine"}, {"t": "Space"}, {"t": "Str", "c": "ten"}, {"t": "LineBreak"}, {"t": "Str", "c": "end"}]}]}"###;
    let expected = "<p>one two three\nfour five six seven\neight nine ten<br />\nend</p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn section_divs() {
    let mut options = WriterOptions::default();
    options.section_divs = true;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}]}, {"t": "Header", "c": [2, ["u", ["unnumbered"], []], [{"t": "Str", "c": "U"}]]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Div", "c": [["", ["d"], []], [{"t": "Header", "c": [2, ["e", [], []], [{"t": "Str", "c": "E"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "z"}]}]]}]}"###;
    let expected = "<section id=\"a\" class=\"level1\">\n<h1>A</h1>\n<p>x</p>\n<section id=\"b\" class=\"level2\">\n<h2>B</h2>\n<p>y</p>\n</section>\n<section id=\"u\" class=\"level2 unnumbered\">\n<h2 class=\"unnumbered\">U</h2>\n</section>\n</section>\n<section id=\"c\" class=\"level1\">\n<h1>C</h1>\n<section id=\"e\" class=\"level2 d\">\n<h2>E</h2>\n<p>z</p>\n</section>\n</section>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn section_divs_html4() {
    let mut options = WriterOptions::default();
    options.section_divs = true;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}]}, {"t": "Header", "c": [2, ["u", ["unnumbered"], []], [{"t": "Str", "c": "U"}]]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Div", "c": [["", ["d"], []], [{"t": "Header", "c": [2, ["e", [], []], [{"t": "Str", "c": "E"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "z"}]}]]}]}"###;
    let expected = "<div id=\"a\" class=\"section level1\">\n<h1>A</h1>\n<p>x</p>\n<div id=\"b\" class=\"section level2\">\n<h2>B</h2>\n<p>y</p>\n</div>\n<div id=\"u\" class=\"section level2 unnumbered\">\n<h2 class=\"unnumbered\">U</h2>\n</div>\n</div>\n<div id=\"c\" class=\"section level1\">\n<h1>C</h1>\n<div id=\"e\" class=\"section level2 d\">\n<h2>E</h2>\n<p>z</p>\n</div>\n</div>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html4, expected, warnings);
}

#[test]
fn number_sections() {
    let mut options = WriterOptions::default();
    options.number_sections = true;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}]}, {"t": "Header", "c": [2, ["u", ["unnumbered"], []], [{"t": "Str", "c": "U"}]]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Div", "c": [["", ["d"], []], [{"t": "Header", "c": [2, ["e", [], []], [{"t": "Str", "c": "E"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "z"}]}]]}]}"###;
    let expected = "<h1 data-number=\"1\" id=\"a\"><span class=\"header-section-number\">1</span>\nA</h1>\n<p>x</p>\n<h2 data-number=\"1.1\" id=\"b\"><span\nclass=\"header-section-number\">1.1</span> B</h2>\n<p>y</p>\n<h2 class=\"unnumbered\" id=\"u\">U</h2>\n<h1 data-number=\"2\" id=\"c\"><span class=\"header-section-number\">2</span>\nC</h1>\n<section id=\"e\" class=\"d\" data-number=\"2.1\">\n<h2 data-number=\"2.1\"><span class=\"header-section-number\">2.1</span>\nE</h2>\n<p>z</p>\n</section>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn number_sections_html4() {
    let mut options = WriterOptions::default();
    options.number_sections = true;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}]}, {"t": "Header", "c": [2, ["u", ["unnumbered"], []], [{"t": "Str", "c": "U"}]]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Div", "c": [["", ["d"], []], [{"t": "Header", "c": [2, ["e", [], []], [{"t": "Str", "c": "E"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "z"}]}]]}]}"###;
    let expected = "<h1 id=\"a\"><span class=\"header-section-number\">1</span> A</h1>\n<p>x</p>\n<h2 id=\"b\"><span class=\"header-section-number\">1.1</span> B</h2>\n<p>y</p>\n<h2 class=\"unnumbered\" id=\"u\">U</h2>\n<h1 id=\"c\"><span class=\"header-section-number\">2</span> C</h1>\n<div id=\"e\" class=\"d\" number=\"2.1\">\n<h2><span class=\"header-section-number\">2.1</span> E</h2>\n<p>z</p>\n</div>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html4, expected, warnings);
}

#[test]
fn number_sections_offset() {
    let mut options = WriterOptions::default();
    options.number_sections = true;
    options.number_offset = vec![3, 2];
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}]}, {"t": "Header", "c": [2, ["u", ["unnumbered"], []], [{"t": "Str", "c": "U"}]]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Div", "c": [["", ["d"], []], [{"t": "Header", "c": [2, ["e", [], []], [{"t": "Str", "c": "E"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "z"}]}]]}]}"###;
    let expected = "<h1 data-number=\"4\" id=\"a\"><span class=\"header-section-number\">4</span>\nA</h1>\n<p>x</p>\n<h2 data-number=\"4.1\" id=\"b\"><span\nclass=\"header-section-number\">4.1</span> B</h2>\n<p>y</p>\n<h2 class=\"unnumbered\" id=\"u\">U</h2>\n<h1 data-number=\"5\" id=\"c\"><span class=\"header-section-number\">5</span>\nC</h1>\n<section id=\"e\" class=\"d\" data-number=\"5.1\">\n<h2 data-number=\"5.1\"><span class=\"header-section-number\">5.1</span>\nE</h2>\n<p>z</p>\n</section>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn number_sections_divs() {
    let mut options = WriterOptions::default();
    options.number_sections = true;
    options.section_divs = true;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}]}, {"t": "Header", "c": [2, ["u", ["unnumbered"], []], [{"t": "Str", "c": "U"}]]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Div", "c": [["", ["d"], []], [{"t": "Header", "c": [2, ["e", [], []], [{"t": "Str", "c": "E"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "z"}]}]]}]}"###;
    let expected = "<section id=\"a\" class=\"level1\" data-number=\"1\">\n<h1 data-number=\"1\"><span class=\"header-section-number\">1</span> A</h1>\n<p>x</p>\n<section id=\"b\" class=\"level2\" data-number=\"1.1\">\n<h2 data-number=\"1.1\"><span class=\"header-section-number\">1.1</span>\nB</h2>\n<p>y</p>\n</section>\n<section id=\"u\" class=\"level2 unnumbered\">\n<h2 class=\"unnumbered\">U</h2>\n</section>\n</section>\n<section id=\"c\" class=\"level1\" data-number=\"2\">\n<h1 data-number=\"2\"><span class=\"header-section-number\">2</span> C</h1>\n<section id=\"e\" class=\"level2 d\" data-number=\"2.1\">\n<h2 data-number=\"2.1\"><span class=\"header-section-number\">2.1</span>\nE</h2>\n<p>z</p>\n</section>\n</section>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn id_prefix() {
    let mut options = WriterOptions::default();
    options.identifier_prefix = "p-".into();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n1"}]}]}]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n2"}]}]}, {"t": "Str", "c": "z"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n3"}]}]}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "w"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n4"}]}]}]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "v"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n5"}]}]}]}, {"t": "BlockQuote", "c": [{"t": "Para", "c": [{"t": "Str", "c": "q"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n6"}]}]}]}]}]}"###;
    let expected = "<h1 id=\"p-a\">A</h1>\n<p>x<a href=\"#p-fn1\" class=\"footnote-ref\" id=\"p-fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a></p>\n<p>y<a href=\"#p-fn2\" class=\"footnote-ref\" id=\"p-fnref2\"\nrole=\"doc-noteref\"><sup>2</sup></a>z<a href=\"#p-fn3\"\nclass=\"footnote-ref\" id=\"p-fnref3\"\nrole=\"doc-noteref\"><sup>3</sup></a></p>\n<h2 id=\"p-b\">B</h2>\n<p>w<a href=\"#p-fn4\" class=\"footnote-ref\" id=\"p-fnref4\"\nrole=\"doc-noteref\"><sup>4</sup></a></p>\n<h1 id=\"p-c\">C</h1>\n<p>v<a href=\"#p-fn5\" class=\"footnote-ref\" id=\"p-fnref5\"\nrole=\"doc-noteref\"><sup>5</sup></a></p>\n<blockquote>\n<p>q<a href=\"#p-fn6\" class=\"footnote-ref\" id=\"p-fnref6\"\nrole=\"doc-noteref\"><sup>6</sup></a></p>\n</blockquote>\n<section id=\"p-footnotes\" class=\"footnotes footnotes-end-of-document\"\nrole=\"doc-endnotes\">\n<hr />\n<ol>\n<li id=\"p-fn1\"><p>n1<a href=\"#p-fnref1\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"p-fn2\"><p>n2<a href=\"#p-fnref2\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"p-fn3\"><p>n3<a href=\"#p-fnref3\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"p-fn4\"><p>n4<a href=\"#p-fnref4\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"p-fn5\"><p>n5<a href=\"#p-fnref5\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"p-fn6\"><p>n6<a href=\"#p-fnref6\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</section>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn q_tags() {
    let mut options = WriterOptions::default();
    options.html_q_tags = true;
    options.html_math_method = HtmlMathMethod::MathJax(weavon_ast::Text::default());
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Quoted", "c": [{"t": "DoubleQuote"}, [{"t": "Str", "c": "q"}]]}, {"t": "Space"}, {"t": "Quoted", "c": [{"t": "SingleQuote"}, [{"t": "Str", "c": "s"}]]}, {"t": "Space"}, {"t": "Str", "c": "\u00e9\u2192"}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "me@x.org"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "mail"}, {"t": "Space"}, {"t": "Str", "c": "me"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "InlineMath"}, "a^2 + b"]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "DisplayMath"}, "x<y"]}]}, {"t": "Para", "c": [{"t": "Span", "c": [["s", [], [["title", "\u00e9"]]], [{"t": "Str", "c": "\u00fc"}]]}]}]}"###;
    let expected = "<p><q>q</q> <q>s</q> é→ <a href=\"mailto:me@x.org\">me@x.org</a> <a\nhref=\"mailto:me@x.org\">mail me</a> <span class=\"math inline\">\\(a^2 +\nb\\)</span> <span class=\"math display\">\\[x&lt;y\\]</span></p>\n<p><span id=\"s\" title=\"é\">ü</span></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn email_references() {
    let mut options = WriterOptions::default();
    options.email_obfuscation = ObfuscationMethod::ReferenceObfuscation;
    options.html_math_method = HtmlMathMethod::MathJax(weavon_ast::Text::default());
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Quoted", "c": [{"t": "DoubleQuote"}, [{"t": "Str", "c": "q"}]]}, {"t": "Space"}, {"t": "Quoted", "c": [{"t": "SingleQuote"}, [{"t": "Str", "c": "s"}]]}, {"t": "Space"}, {"t": "Str", "c": "\u00e9\u2192"}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "me@x.org"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "mail"}, {"t": "Space"}, {"t": "Str", "c": "me"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "InlineMath"}, "a^2 + b"]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "DisplayMath"}, "x<y"]}]}, {"t": "Para", "c": [{"t": "Span", "c": [["s", [], [["title", "\u00e9"]]], [{"t": "Str", "c": "\u00fc"}]]}]}]}"###;
    let expected = "<p>“q” ‘s’ é→ <a\nhref=\"&#x6d;&#x61;&#x69;&#108;&#116;&#x6f;&#58;&#x6d;&#x65;&#64;&#120;&#46;&#x6f;&#114;&#x67;\"\nclass=\"email\">&#x6d;&#x65;&#64;&#120;&#46;&#x6f;&#114;&#x67;</a> <a\nhref=\"&#x6d;&#x61;&#x69;&#108;&#116;&#x6f;&#58;&#x6d;&#x65;&#64;&#120;&#46;&#x6f;&#114;&#x67;\"\nclass=\"email\">&#x6d;&#x61;&#x69;&#108;&#32;&#x6d;&#x65;</a> <span\nclass=\"math inline\">\\(a^2 + b\\)</span> <span\nclass=\"math display\">\\[x&lt;y\\]</span></p>\n<p><span id=\"s\" title=\"é\">ü</span></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn ascii() {
    let mut options = WriterOptions::default();
    options.prefer_ascii = true;
    options.html_math_method = HtmlMathMethod::MathJax(weavon_ast::Text::default());
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Quoted", "c": [{"t": "DoubleQuote"}, [{"t": "Str", "c": "q"}]]}, {"t": "Space"}, {"t": "Quoted", "c": [{"t": "SingleQuote"}, [{"t": "Str", "c": "s"}]]}, {"t": "Space"}, {"t": "Str", "c": "\u00e9\u2192"}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "me@x.org"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "mail"}, {"t": "Space"}, {"t": "Str", "c": "me"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "InlineMath"}, "a^2 + b"]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "DisplayMath"}, "x<y"]}]}, {"t": "Para", "c": [{"t": "Span", "c": [["s", [], [["title", "\u00e9"]]], [{"t": "Str", "c": "\u00fc"}]]}]}]}"###;
    let expected = "<p>&#x201C;q&#x201D; &#x2018;s&#x2019; &#xE9;&#x2192; <a href=\"mailto:me@x.org\">me@x.org</a> <a\nhref=\"mailto:me@x.org\">mail me</a> <span class=\"math inline\">\\(a^2 +\nb\\)</span> <span class=\"math display\">\\[x&lt;y\\]</span></p>\n<p><span id=\"s\" title=\"&#xE9;\">&#xFC;</span></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn mathjax() {
    let mut options = WriterOptions::default();
    options.html_math_method = HtmlMathMethod::MathJax(weavon_ast::Text::default());
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Quoted", "c": [{"t": "DoubleQuote"}, [{"t": "Str", "c": "q"}]]}, {"t": "Space"}, {"t": "Quoted", "c": [{"t": "SingleQuote"}, [{"t": "Str", "c": "s"}]]}, {"t": "Space"}, {"t": "Str", "c": "\u00e9\u2192"}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "me@x.org"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "mail"}, {"t": "Space"}, {"t": "Str", "c": "me"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "InlineMath"}, "a^2 + b"]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "DisplayMath"}, "x<y"]}]}, {"t": "Para", "c": [{"t": "Span", "c": [["s", [], [["title", "\u00e9"]]], [{"t": "Str", "c": "\u00fc"}]]}]}]}"###;
    let expected = "<p>“q” ‘s’ é→ <a href=\"mailto:me@x.org\">me@x.org</a> <a\nhref=\"mailto:me@x.org\">mail me</a> <span class=\"math inline\">\\(a^2 +\nb\\)</span> <span class=\"math display\">\\[x&lt;y\\]</span></p>\n<p><span id=\"s\" title=\"é\">ü</span></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn katex() {
    let mut options = WriterOptions::default();
    options.html_math_method = HtmlMathMethod::KaTex(weavon_ast::Text::default());
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Quoted", "c": [{"t": "DoubleQuote"}, [{"t": "Str", "c": "q"}]]}, {"t": "Space"}, {"t": "Quoted", "c": [{"t": "SingleQuote"}, [{"t": "Str", "c": "s"}]]}, {"t": "Space"}, {"t": "Str", "c": "\u00e9\u2192"}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "me@x.org"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "mail"}, {"t": "Space"}, {"t": "Str", "c": "me"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "InlineMath"}, "a^2 + b"]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "DisplayMath"}, "x<y"]}]}, {"t": "Para", "c": [{"t": "Span", "c": [["s", [], [["title", "\u00e9"]]], [{"t": "Str", "c": "\u00fc"}]]}]}]}"###;
    let expected = "<p>“q” ‘s’ é→ <a href=\"mailto:me@x.org\">me@x.org</a> <a\nhref=\"mailto:me@x.org\">mail me</a> <span class=\"math inline\">a^2 +\nb</span> <span class=\"math display\">x&lt;y</span></p>\n<p><span id=\"s\" title=\"é\">ü</span></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn webtex() {
    let mut options = WriterOptions::default();
    options.html_math_method =
        HtmlMathMethod::WebTex("https://latex.codecogs.com/png.latex?".into());
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Quoted", "c": [{"t": "DoubleQuote"}, [{"t": "Str", "c": "q"}]]}, {"t": "Space"}, {"t": "Quoted", "c": [{"t": "SingleQuote"}, [{"t": "Str", "c": "s"}]]}, {"t": "Space"}, {"t": "Str", "c": "\u00e9\u2192"}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "me@x.org"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "mail"}, {"t": "Space"}, {"t": "Str", "c": "me"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "InlineMath"}, "a^2 + b"]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "DisplayMath"}, "x<y"]}]}, {"t": "Para", "c": [{"t": "Span", "c": [["s", [], [["title", "\u00e9"]]], [{"t": "Str", "c": "\u00fc"}]]}]}]}"###;
    let expected = "<p>“q” ‘s’ é→ <a href=\"mailto:me@x.org\">me@x.org</a> <a\nhref=\"mailto:me@x.org\">mail me</a> <img style=\"vertical-align:middle\"\nsrc=\"https://latex.codecogs.com/png.latex?%5Ctextstyle%20a%5E2%20%2B%20b\"\nalt=\"a^2 + b\" title=\"a^2 + b\" class=\"math inline\" /> <img\nstyle=\"vertical-align:middle\"\nsrc=\"https://latex.codecogs.com/png.latex?%5Cdisplaystyle%20x%3Cy\"\nalt=\"x&lt;y\" title=\"x&lt;y\" class=\"math display\" /></p>\n<p><span id=\"s\" title=\"é\">ü</span></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn webtex_trims_outer_whitespace() {
    let mut options = WriterOptions::default();
    options.html_math_method =
        HtmlMathMethod::WebTex("https://latex.codecogs.com/png.latex?".into());
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Math", "c": [{"t": "DisplayMath"}, "\na + b\n= c\n"]}]}]}"###;
    let expected = "<p><img style=\"vertical-align:middle\"\nsrc=\"https://latex.codecogs.com/png.latex?%5Cdisplaystyle%20a%20%2B%20b%0A%3D%20c\"\nalt=\"a + b\n= c\" title=\"a + b\n= c\" class=\"math display\" /></p>\n";
    check(doc, &options, Version::Html5, expected, &[]);
}

/// The images come from the Pandoc oracle. The white space is one of each
/// kind that Pandoc trims, then of each kind that it keeps.
#[test]
fn webtex_trims_unicode_white_space_but_not_line_separators() {
    let mut options = WriterOptions::default();
    options.html_math_method = HtmlMathMethod::WebTex("u?".into());
    for (space, in_url) in [
        (r"\u00a0", None),
        (r"\u2003", None),
        (r"\u3000", None),
        (r"\u000b", None),
        (r"\u0085", Some("%C2%85")),
        (r"\u2028", Some("%E2%80%A8")),
        (r"\u2029", Some("%E2%80%A9")),
    ] {
        let doc = format!(
            r#"{{"pandoc-api-version": [1, 23, 1, 2], "meta": {{}}, "blocks": [{{"t": "Plain", "c": [{{"t": "Math", "c": [{{"t": "InlineMath"}}, "{space}x{space}"]}}]}}]}}"#
        );
        let doc = weavon_ast::json::from_json(&doc).unwrap();
        let html = write(&doc, &options, &mut Context::pure(), Version::Html5).unwrap();
        let kept = in_url.unwrap_or_default();
        assert!(
            html.contains(&format!("u?%5Ctextstyle%20{kept}x{kept}\"")),
            "{space}: {html}"
        );
    }
}

#[test]
fn gladtex() {
    let mut options = WriterOptions::default();
    options.html_math_method = HtmlMathMethod::GladTex;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Quoted", "c": [{"t": "DoubleQuote"}, [{"t": "Str", "c": "q"}]]}, {"t": "Space"}, {"t": "Quoted", "c": [{"t": "SingleQuote"}, [{"t": "Str", "c": "s"}]]}, {"t": "Space"}, {"t": "Str", "c": "\u00e9\u2192"}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "me@x.org"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Link", "c": [["", [], []], [{"t": "Str", "c": "mail"}, {"t": "Space"}, {"t": "Str", "c": "me"}], ["mailto:me@x.org", ""]]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "InlineMath"}, "a^2 + b"]}, {"t": "Space"}, {"t": "Math", "c": [{"t": "DisplayMath"}, "x<y"]}]}, {"t": "Para", "c": [{"t": "Span", "c": [["s", [], [["title", "\u00e9"]]], [{"t": "Str", "c": "\u00fc"}]]}]}]}"###;
    let expected = "<p>“q” ‘s’ é→ <a href=\"mailto:me@x.org\">me@x.org</a> <a\nhref=\"mailto:me@x.org\">mail me</a> <eq env=\"math\">a^2 + b</eq> <eq\nenv=\"displaymath\">x&lt;y</eq></p>\n<p><span id=\"s\" title=\"é\">ü</span></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn notes_block() {
    let mut options = WriterOptions::default();
    options.reference_location = ReferenceLocation::EndOfBlock;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n1"}]}]}]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n2"}]}]}, {"t": "Str", "c": "z"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n3"}]}]}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "w"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n4"}]}]}]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "v"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n5"}]}]}]}, {"t": "BlockQuote", "c": [{"t": "Para", "c": [{"t": "Str", "c": "q"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n6"}]}]}]}]}]}"###;
    let expected = "<h1 id=\"a\">A</h1>\n<p>x<a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a></p>\n<aside id=\"footnotes\" class=\"footnotes footnotes-end-of-block\"\nrole=\"doc-footnote\">\n<ol>\n<li id=\"fn1\"><p>n1<a href=\"#fnref1\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n<p>y<a href=\"#fn2\" class=\"footnote-ref\" id=\"fnref2\"\nrole=\"doc-noteref\"><sup>2</sup></a>z<a href=\"#fn3\" class=\"footnote-ref\"\nid=\"fnref3\" role=\"doc-noteref\"><sup>3</sup></a></p>\n<aside id=\"footnotes-2\" class=\"footnotes footnotes-end-of-block\"\nrole=\"doc-footnote\">\n<ol start=\"2\">\n<li id=\"fn2\"><p>n2<a href=\"#fnref2\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"fn3\"><p>n3<a href=\"#fnref3\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n<h2 id=\"b\">B</h2>\n<p>w<a href=\"#fn4\" class=\"footnote-ref\" id=\"fnref4\"\nrole=\"doc-noteref\"><sup>4</sup></a></p>\n<aside id=\"footnotes-3\" class=\"footnotes footnotes-end-of-block\"\nrole=\"doc-footnote\">\n<ol start=\"4\">\n<li id=\"fn4\"><p>n4<a href=\"#fnref4\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n<h1 id=\"c\">C</h1>\n<p>v<a href=\"#fn5\" class=\"footnote-ref\" id=\"fnref5\"\nrole=\"doc-noteref\"><sup>5</sup></a></p>\n<aside id=\"footnotes-4\" class=\"footnotes footnotes-end-of-block\"\nrole=\"doc-footnote\">\n<ol start=\"5\">\n<li id=\"fn5\"><p>n5<a href=\"#fnref5\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n<blockquote>\n<p>q<a href=\"#fn6\" class=\"footnote-ref\" id=\"fnref6\"\nrole=\"doc-noteref\"><sup>6</sup></a></p>\n</blockquote>\n<aside id=\"footnotes-5\" class=\"footnotes footnotes-end-of-block\"\nrole=\"doc-footnote\">\n<ol start=\"6\">\n<li id=\"fn6\"><p>n6<a href=\"#fnref6\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn notes_block_html4() {
    let mut options = WriterOptions::default();
    options.reference_location = ReferenceLocation::EndOfBlock;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n1"}]}]}]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n2"}]}]}, {"t": "Str", "c": "z"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n3"}]}]}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "w"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n4"}]}]}]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "v"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n5"}]}]}]}, {"t": "BlockQuote", "c": [{"t": "Para", "c": [{"t": "Str", "c": "q"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n6"}]}]}]}]}]}"###;
    let expected = "<h1 id=\"a\">A</h1>\n<p>x<a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"><sup>1</sup></a></p>\n<div class=\"footnotes footnotes-end-of-block\">\n<ol>\n<li id=\"fn1\"><p>n1<a href=\"#fnref1\" class=\"footnote-back\">↩\u{fe0e}</a></p></li>\n</ol>\n</div>\n<p>y<a href=\"#fn2\" class=\"footnote-ref\" id=\"fnref2\"><sup>2</sup></a>z<a\nhref=\"#fn3\" class=\"footnote-ref\" id=\"fnref3\"><sup>3</sup></a></p>\n<div class=\"footnotes footnotes-end-of-block\">\n<ol start=\"2\">\n<li id=\"fn2\"><p>n2<a href=\"#fnref2\" class=\"footnote-back\">↩\u{fe0e}</a></p></li>\n<li id=\"fn3\"><p>n3<a href=\"#fnref3\" class=\"footnote-back\">↩\u{fe0e}</a></p></li>\n</ol>\n</div>\n<h2 id=\"b\">B</h2>\n<p>w<a href=\"#fn4\" class=\"footnote-ref\" id=\"fnref4\"><sup>4</sup></a></p>\n<div class=\"footnotes footnotes-end-of-block\">\n<ol start=\"4\">\n<li id=\"fn4\"><p>n4<a href=\"#fnref4\" class=\"footnote-back\">↩\u{fe0e}</a></p></li>\n</ol>\n</div>\n<h1 id=\"c\">C</h1>\n<p>v<a href=\"#fn5\" class=\"footnote-ref\" id=\"fnref5\"><sup>5</sup></a></p>\n<div class=\"footnotes footnotes-end-of-block\">\n<ol start=\"5\">\n<li id=\"fn5\"><p>n5<a href=\"#fnref5\" class=\"footnote-back\">↩\u{fe0e}</a></p></li>\n</ol>\n</div>\n<blockquote>\n<p>q<a href=\"#fn6\" class=\"footnote-ref\" id=\"fnref6\"><sup>6</sup></a></p>\n</blockquote>\n<div class=\"footnotes footnotes-end-of-block\">\n<ol start=\"6\">\n<li id=\"fn6\"><p>n6<a href=\"#fnref6\" class=\"footnote-back\">↩\u{fe0e}</a></p></li>\n</ol>\n</div>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html4, expected, warnings);
}

#[test]
fn notes_section() {
    let mut options = WriterOptions::default();
    options.reference_location = ReferenceLocation::EndOfSection;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n1"}]}]}]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n2"}]}]}, {"t": "Str", "c": "z"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n3"}]}]}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "w"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n4"}]}]}]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "v"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n5"}]}]}]}, {"t": "BlockQuote", "c": [{"t": "Para", "c": [{"t": "Str", "c": "q"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n6"}]}]}]}]}]}"###;
    let expected = "<h1 id=\"a\">A</h1>\n<p>x<a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a></p>\n<p>y<a href=\"#fn2\" class=\"footnote-ref\" id=\"fnref2\"\nrole=\"doc-noteref\"><sup>2</sup></a>z<a href=\"#fn3\" class=\"footnote-ref\"\nid=\"fnref3\" role=\"doc-noteref\"><sup>3</sup></a></p>\n<h2 id=\"b\">B</h2>\n<p>w<a href=\"#fn4\" class=\"footnote-ref\" id=\"fnref4\"\nrole=\"doc-noteref\"><sup>4</sup></a></p>\n<aside id=\"footnotes\" class=\"footnotes footnotes-end-of-section\"\nrole=\"doc-footnote\">\n<hr />\n<ol>\n<li id=\"fn1\"><p>n1<a href=\"#fnref1\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"fn2\"><p>n2<a href=\"#fnref2\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"fn3\"><p>n3<a href=\"#fnref3\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"fn4\"><p>n4<a href=\"#fnref4\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n<h1 id=\"c\">C</h1>\n<p>v<a href=\"#fn5\" class=\"footnote-ref\" id=\"fnref5\"\nrole=\"doc-noteref\"><sup>5</sup></a></p>\n<blockquote>\n<p>q<a href=\"#fn6\" class=\"footnote-ref\" id=\"fnref6\"\nrole=\"doc-noteref\"><sup>6</sup></a></p>\n</blockquote>\n<aside id=\"footnotes-2\" class=\"footnotes footnotes-end-of-section\"\nrole=\"doc-footnote\">\n<hr />\n<ol start=\"5\">\n<li id=\"fn5\"><p>n5<a href=\"#fnref5\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"fn6\"><p>n6<a href=\"#fnref6\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn notes_section_divs() {
    let mut options = WriterOptions::default();
    options.reference_location = ReferenceLocation::EndOfSection;
    options.section_divs = true;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "x"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n1"}]}]}]}, {"t": "Para", "c": [{"t": "Str", "c": "y"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n2"}]}]}, {"t": "Str", "c": "z"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n3"}]}]}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "w"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n4"}]}]}]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "v"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n5"}]}]}]}, {"t": "BlockQuote", "c": [{"t": "Para", "c": [{"t": "Str", "c": "q"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n6"}]}]}]}]}]}"###;
    let expected = "<section id=\"a\" class=\"level1\">\n<h1>A</h1>\n<p>x<a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a></p>\n<p>y<a href=\"#fn2\" class=\"footnote-ref\" id=\"fnref2\"\nrole=\"doc-noteref\"><sup>2</sup></a>z<a href=\"#fn3\" class=\"footnote-ref\"\nid=\"fnref3\" role=\"doc-noteref\"><sup>3</sup></a></p>\n<section id=\"b\" class=\"level2\">\n<h2>B</h2>\n<p>w<a href=\"#fn4\" class=\"footnote-ref\" id=\"fnref4\"\nrole=\"doc-noteref\"><sup>4</sup></a></p>\n<aside id=\"footnotes\" class=\"footnotes footnotes-end-of-section\"\nrole=\"doc-footnote\">\n<hr />\n<ol>\n<li id=\"fn1\"><p>n1<a href=\"#fnref1\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"fn2\"><p>n2<a href=\"#fnref2\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"fn3\"><p>n3<a href=\"#fnref3\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"fn4\"><p>n4<a href=\"#fnref4\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n</section>\n</section>\n<section id=\"c\" class=\"level1\">\n<h1>C</h1>\n<p>v<a href=\"#fn5\" class=\"footnote-ref\" id=\"fnref5\"\nrole=\"doc-noteref\"><sup>5</sup></a></p>\n<blockquote>\n<p>q<a href=\"#fn6\" class=\"footnote-ref\" id=\"fnref6\"\nrole=\"doc-noteref\"><sup>6</sup></a></p>\n</blockquote>\n<aside id=\"footnotes-2\" class=\"footnotes footnotes-end-of-section\"\nrole=\"doc-footnote\">\n<hr />\n<ol start=\"5\">\n<li id=\"fn5\"><p>n5<a href=\"#fnref5\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"fn6\"><p>n6<a href=\"#fnref6\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n</section>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn notes_block_in_div() {
    let mut options = WriterOptions::default();
    options.reference_location = ReferenceLocation::EndOfBlock;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Div", "c": [["", ["d"], []], [{"t": "Para", "c": [{"t": "Str", "c": "a"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n1"}]}]}]}, {"t": "Para", "c": [{"t": "Str", "c": "b"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n2"}]}]}]}]]}, {"t": "Para", "c": [{"t": "Str", "c": "c"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n3"}]}]}]}]}"###;
    let expected = "<div class=\"d\">\n<p>a<a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a></p>\n<p>b<a href=\"#fn2\" class=\"footnote-ref\" id=\"fnref2\"\nrole=\"doc-noteref\"><sup>2</sup></a></p>\n</div>\n<aside id=\"footnotes\" class=\"footnotes footnotes-end-of-block\"\nrole=\"doc-footnote\">\n<ol>\n<li id=\"fn1\"><p>n1<a href=\"#fnref1\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n<li id=\"fn2\"><p>n2<a href=\"#fnref2\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n<p>c<a href=\"#fn3\" class=\"footnote-ref\" id=\"fnref3\"\nrole=\"doc-noteref\"><sup>3</sup></a></p>\n<aside id=\"footnotes-2\" class=\"footnotes footnotes-end-of-block\"\nrole=\"doc-footnote\">\n<ol start=\"3\">\n<li id=\"fn3\"><p>n3<a href=\"#fnref3\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn notes_section_in_div() {
    let mut options = WriterOptions::default();
    options.reference_location = ReferenceLocation::EndOfSection;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Div", "c": [["", ["d"], []], [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "a"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n1"}]}]}]}, {"t": "Header", "c": [1, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "b"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n2"}]}]}]}]]}, {"t": "Header", "c": [1, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "c"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n3"}]}]}]}]}"###;
    let expected = "<div class=\"d\">\n<h1 id=\"a\">A</h1>\n<p>a<a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a></p>\n<aside id=\"footnotes\" class=\"footnotes footnotes-end-of-section\"\nrole=\"doc-footnote\">\n<hr />\n<ol>\n<li id=\"fn1\"><p>n1<a href=\"#fnref1\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n<h1 id=\"b\">B</h1>\n<p>b<a href=\"#fn2\" class=\"footnote-ref\" id=\"fnref2\"\nrole=\"doc-noteref\"><sup>2</sup></a></p>\n<aside id=\"footnotes-2\" class=\"footnotes footnotes-end-of-section\"\nrole=\"doc-footnote\">\n<hr />\n<ol start=\"2\">\n<li id=\"fn2\"><p>n2<a href=\"#fnref2\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n</div>\n<h1 id=\"c\">C</h1>\n<p>c<a href=\"#fn3\" class=\"footnote-ref\" id=\"fnref3\"\nrole=\"doc-noteref\"><sup>3</sup></a></p>\n<aside id=\"footnotes-3\" class=\"footnotes footnotes-end-of-section\"\nrole=\"doc-footnote\">\n<hr />\n<ol start=\"3\">\n<li id=\"fn3\"><p>n3<a href=\"#fnref3\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn notes_block_div_section() {
    let mut options = WriterOptions::default();
    options.reference_location = ReferenceLocation::EndOfBlock;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Div", "c": [["", ["d"], []], [{"t": "Header", "c": [2, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "a"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n1"}]}]}]}, {"t": "Para", "c": [{"t": "Str", "c": "b"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n2"}]}]}]}]]}, {"t": "Para", "c": [{"t": "Str", "c": "c"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n3"}]}]}]}]}"###;
    let expected = "<section id=\"a\" class=\"d\">\n<h2>A</h2>\n<p>a<a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a></p>\n<aside id=\"footnotes\" class=\"footnotes footnotes-end-of-block\"\nrole=\"doc-footnote\">\n<ol>\n<li id=\"fn1\"><p>n1<a href=\"#fnref1\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n<p>b<a href=\"#fn2\" class=\"footnote-ref\" id=\"fnref2\"\nrole=\"doc-noteref\"><sup>2</sup></a></p>\n<aside id=\"footnotes-2\" class=\"footnotes footnotes-end-of-block\"\nrole=\"doc-footnote\">\n<ol start=\"2\">\n<li id=\"fn2\"><p>n2<a href=\"#fnref2\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n</section>\n<p>c<a href=\"#fn3\" class=\"footnote-ref\" id=\"fnref3\"\nrole=\"doc-noteref\"><sup>3</sup></a></p>\n<aside id=\"footnotes-3\" class=\"footnotes footnotes-end-of-block\"\nrole=\"doc-footnote\">\n<ol start=\"3\">\n<li id=\"fn3\"><p>n3<a href=\"#fnref3\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn notes_section_divs_deep() {
    let mut options = WriterOptions::default();
    options.reference_location = ReferenceLocation::EndOfSection;
    options.section_divs = true;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["a", [], []], [{"t": "Str", "c": "A"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "a"}, {"t": "Note", "c": [{"t": "Para", "c": [{"t": "Str", "c": "n1"}]}]}]}, {"t": "Header", "c": [2, ["b", [], []], [{"t": "Str", "c": "B"}]]}, {"t": "Header", "c": [3, ["c", [], []], [{"t": "Str", "c": "C"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "c"}]}, {"t": "Header", "c": [2, ["d", [], []], [{"t": "Str", "c": "D"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "d"}]}, {"t": "Header", "c": [1, ["e", [], []], [{"t": "Str", "c": "E"}]]}]}"###;
    let expected = "<section id=\"a\" class=\"level1\">\n<h1>A</h1>\n<p>a<a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a></p>\n<section id=\"b\" class=\"level2\">\n<h2>B</h2>\n<section id=\"c\" class=\"level3\">\n<h3>C</h3>\n<p>c</p>\n<aside id=\"footnotes\" class=\"footnotes footnotes-end-of-section\"\nrole=\"doc-footnote\">\n<hr />\n<ol>\n<li id=\"fn1\"><p>n1<a href=\"#fnref1\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</aside>\n</section>\n</section>\n<section id=\"d\" class=\"level2\">\n<h2>D</h2>\n<p>d</p>\n</section>\n</section>\n<section id=\"e\" class=\"level1\">\n<h1>E</h1>\n</section>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn empty_paragraphs() {
    let mut options = WriterOptions::default();
    options.extensions.enable(Extension::EmptyParagraphs);
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": []}, {"t": "Para", "c": [{"t": "Str", "c": "x"}]}]}"###;
    let expected = "<p></p>\n<p>x</p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}
