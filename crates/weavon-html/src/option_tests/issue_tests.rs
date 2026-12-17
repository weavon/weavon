use super::*;

#[test]
fn i_html_07_a_deep_heading_gets_a_long_number() {
    let mut options = WriterOptions::default();
    options.number_sections = true;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["", [], []], [{"t": "Str", "c": "a"}]]}, {"t": "Header", "c": [200, ["", [], []], [{"t": "Str", "c": "b"}]]}, {"t": "Header", "c": [1, ["", [], []], [{"t": "Str", "c": "c"}]]}, {"t": "Header", "c": [150, ["", [], []], [{"t": "Str", "c": "d"}]]}]}"###;
    let expected = "<h1 data-number=\"1\"><span class=\"header-section-number\">1</span> a</h1>\n<p class=\"heading\"\ndata-number=\"1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.1\"><span\nclass=\"header-section-number\">1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.1</span>\nb</p>\n<h1 data-number=\"2\"><span class=\"header-section-number\">2</span> c</h1>\n<p class=\"heading\"\ndata-number=\"2.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.1\"><span\nclass=\"header-section-number\">2.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.1</span>\nd</p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_07_a_deep_heading_counts_from_the_offsets() {
    let mut options = WriterOptions::default();
    options.number_sections = true;
    options.number_offset = vec![2, 0, -1];
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [300, ["", [], []], [{"t": "Str", "c": "a"}]]}, {"t": "Header", "c": [2, ["", [], []], [{"t": "Str", "c": "b"}]]}]}"###;
    let expected = "<p class=\"heading\"><span\nclass=\"header-section-number\">2.0.-1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.1</span>\na</p>\n<h2><span class=\"header-section-number\">2.1</span> b</h2>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html4, expected, warnings);
}

#[test]
fn i_html_09_breaks_at_one_space_in_a_name() {
    let mut options = WriterOptions::default();
    options.columns = 1;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Span", "c": [["", [], [["a b", "v w"], [" c", "v"], ["d ", "v"], ["e  f g", "v"]]], [{"t": "Str", "c": "x"}]]}]}]}"###;
    let expected = "<p><span\ndata-a\nb=\"v w\"\ndata-\nc=\"v\"\ndata-d\n=\"v\"\ndata-e  f\ng=\"v\">x</span></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_09_breaks_at_one_space_in_a_name_html4() {
    let mut options = WriterOptions::default();
    options.columns = 1;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Span", "c": [["", [], [["a b", "v w"], [" c", "v"], ["d ", "v"], ["e  f g", "v"]]], [{"t": "Str", "c": "x"}]]}]}]}"###;
    let expected = "<p><span\na\nb=\"v w\"\nc=\"v\"\nd\n=\"v\"\ne  f\ng=\"v\">x</span></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html4, expected, warnings);
}

#[test]
fn i_html_09_a_first_space_joins_the_space_before_the_name() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Span", "c": [["", [], [[" a", "v"]]], [{"t": "Str", "c": "x"}]]}]}]}"###;
    let expected = "<p><span a=\"v\">x</span></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html4, expected, warnings);
}

#[test]
fn i_html_09_breaks_in_a_heading_name() {
    let mut options = WriterOptions::default();
    options.columns = 1;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["", [], [["a b", "v"]]], [{"t": "Str", "c": "h"}]]}]}"###;
    let expected = "<h1\ndata-a\nb=\"v\">h</h1>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_12_csl_no_emph_style_in_a_link() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Link", "c": [["", [], []], [{"t": "Span", "c": [["", ["csl-no-emph"], [["style", "s"]]], [{"t": "Str", "c": "x"}]]}], ["u", ""]]}]}]}"###;
    let expected = "<p><a href=\"u\"><span style=\"font-style:normal;\">x</span></a></p>\n";
    let warnings: &[&str] = &["[WARNING] Ignoring duplicate attribute style=\"s\".\n"];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_12_csl_no_strong_style_in_a_mark() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Span", "c": [["", ["mark"], []], [{"t": "Span", "c": [["", ["csl-no-strong"], [["style", "s"]]], [{"t": "Str", "c": "x"}]]}]]}]}]}"###;
    let expected = "<p><mark><span style=\"font-weight:normal;\">x</span></mark></p>\n";
    let warnings: &[&str] = &["[WARNING] Ignoring duplicate attribute style=\"s\".\n"];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_12_csl_no_smallcaps_style_in_small_caps() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "SmallCaps", "c": [{"t": "Span", "c": [["", ["csl-no-smallcaps"], [["style", "s"]]], [{"t": "Str", "c": "x"}]]}]}]}]}"###;
    let expected =
        "<p><span class=\"smallcaps\"><span\nstyle=\"font-variant:normal;\">x</span></span></p>\n";
    let warnings: &[&str] = &["[WARNING] Ignoring duplicate attribute style=\"s\".\n"];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_13_warnings_of_a_note_in_a_note() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Note", "c": [{"t": "Para", "c": [{"t": "Note", "c": [{"t": "Para", "c": [{"t": "Code", "c": [["", [], [["k", "1"], ["k", "2"]]], "c"]}]}]}]}]}]}]}"###;
    let expected = "<p><a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a></p>\n<section id=\"footnotes\" class=\"footnotes footnotes-end-of-document\"\nrole=\"doc-endnotes\">\n<hr />\n<ol>\n<li id=\"fn1\"><p><a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a><a href=\"#fnref1\"\nclass=\"footnote-back\" role=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</section>\n";
    let warnings: &[&str] = &["[WARNING] Ignoring duplicate attribute k=\"2\".\n"];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_13_warnings_of_a_note_in_a_note_html4() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Note", "c": [{"t": "Para", "c": [{"t": "Note", "c": [{"t": "Para", "c": [{"t": "Code", "c": [["", [], [["k", "1"], ["k", "2"]]], "c"]}]}]}]}]}]}]}"###;
    let expected = "<p><a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"><sup>1</sup></a></p>\n<div class=\"footnotes footnotes-end-of-document\">\n<hr />\n<ol>\n<li id=\"fn1\"><p><a href=\"#fn1\" class=\"footnote-ref\"\nid=\"fnref1\"><sup>1</sup></a><a href=\"#fnref1\"\nclass=\"footnote-back\">↩\u{fe0e}</a></p></li>\n</ol>\n</div>\n";
    let warnings: &[&str] = &["[WARNING] Ignoring duplicate attribute k=\"2\".\n"];
    check(doc, &options, Version::Html4, expected, warnings);
}

#[test]
fn i_html_18_span_then_code() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Span", "c": [["", [], [["a", "1"], ["a", "2"]]], [{"t": "Str", "c": "x"}]]}, {"t": "Code", "c": [["", [], [["b", "1"], ["b", "2"]]], "c"]}]}]}"###;
    let expected = "<p><span data-a=\"1\">x</span><code data-b=\"1\">c</code></p>\n";
    let warnings: &[&str] = &[
        "[WARNING] Ignoring duplicate attribute a=\"2\".\n",
        "[WARNING] Ignoring duplicate attribute b=\"2\".\n",
    ];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_18_span_in_a_link_then_span() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Link", "c": [["", [], [["a", "1"], ["a", "2"]]], [{"t": "Span", "c": [["", [], [["b", "1"], ["b", "2"]]], [{"t": "Str", "c": "x"}]]}], ["u", ""]]}, {"t": "Span", "c": [["", [], [["c", "1"], ["c", "2"]]], [{"t": "Str", "c": "x"}]]}]}]}"###;
    let expected = "<p><a href=\"u\" data-a=\"1\"><span data-b=\"1\">x</span></a><span\ndata-c=\"1\">x</span></p>\n";
    let warnings: &[&str] = &[
        "[WARNING] Ignoring duplicate attribute b=\"2\".\n",
        "[WARNING] Ignoring duplicate attribute a=\"2\".\n",
        "[WARNING] Ignoring duplicate attribute c=\"2\".\n",
    ];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_18_image_then_span() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Image", "c": [["", [], [["a", "1"], ["a", "2"]]], [{"t": "Str", "c": "x"}], ["i.png", ""]]}, {"t": "Span", "c": [["", [], [["b", "1"], ["b", "2"]]], [{"t": "Str", "c": "x"}]]}]}]}"###;
    let expected =
        "<p><img src=\"i.png\" data-a=\"1\" alt=\"x\" /><span data-b=\"1\">x</span></p>\n";
    let warnings: &[&str] = &[
        "[WARNING] Ignoring duplicate attribute a=\"2\".\n",
        "[WARNING] Ignoring duplicate attribute b=\"2\".\n",
    ];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_18_note_then_span() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Note", "c": [{"t": "Para", "c": [{"t": "Span", "c": [["", [], [["a", "1"], ["a", "2"]]], [{"t": "Str", "c": "x"}]]}]}]}, {"t": "Span", "c": [["", [], [["b", "1"], ["b", "2"]]], [{"t": "Str", "c": "x"}]]}]}]}"###;
    let expected = "<p><a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a><span data-b=\"1\">x</span></p>\n<section id=\"footnotes\" class=\"footnotes footnotes-end-of-document\"\nrole=\"doc-endnotes\">\n<hr />\n<ol>\n<li id=\"fn1\"><p><span data-a=\"1\">x</span><a href=\"#fnref1\"\nclass=\"footnote-back\" role=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</section>\n";
    let warnings: &[&str] = &[
        "[WARNING] Ignoring duplicate attribute a=\"2\".\n",
        "[WARNING] Ignoring duplicate attribute b=\"2\".\n",
    ];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_32_text_warnings_come_before_heading_warnings() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["", [], [["k", "v"], ["k", "w"]]], [{"t": "Span", "c": [["", [], [["r", "1"], ["r", "2"]]], [{"t": "Str", "c": "x"}]]}]]}]}"###;
    let expected = "<h1 data-k=\"v\"><span data-r=\"1\">x</span></h1>\n";
    let warnings: &[&str] = &[
        "[WARNING] Ignoring duplicate attribute r=\"2\".\n",
        "[WARNING] Ignoring duplicate attribute k=\"w\".\n",
    ];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_32_text_warnings_come_before_heading_warnings_html4() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["", [], [["k", "v"], ["k", "w"]]], [{"t": "Span", "c": [["", [], [["r", "1"], ["r", "2"]]], [{"t": "Str", "c": "x"}]]}]]}]}"###;
    let expected = "<h1><span r=\"1\">x</span></h1>\n";
    let warnings: &[&str] = &["[WARNING] Ignoring duplicate attribute r=\"2\".\n"];
    check(doc, &options, Version::Html4, expected, warnings);
}

#[test]
fn i_html_32_text_warnings_come_before_section_warnings() {
    let mut options = WriterOptions::default();
    options.section_divs = true;
    options.number_sections = true;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [2, ["h", [], [["k", "v"], ["k", "w"]]], [{"t": "Span", "c": [["", [], [["r", "1"], ["r", "2"]]], [{"t": "Str", "c": "x"}]]}]]}, {"t": "Para", "c": [{"t": "Span", "c": [["", [], [["p", "1"], ["p", "2"]]], [{"t": "Str", "c": "x"}]]}]}]}"###;
    let expected = "<section id=\"h\" class=\"level2\" data-number=\"1\" data-k=\"v\">\n<h2 data-number=\"1\" data-k=\"v\"><span\nclass=\"header-section-number\">1</span> <span data-r=\"1\">x</span></h2>\n<p><span data-p=\"1\">x</span></p>\n</section>\n";
    let warnings: &[&str] = &[
        "[WARNING] Ignoring duplicate attribute r=\"2\".\n",
        "[WARNING] Ignoring duplicate attribute k=\"w\".\n",
        "[WARNING] Ignoring duplicate attribute p=\"2\".\n",
        "[WARNING] Ignoring duplicate attribute k=\"w\".\n",
    ];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_24_figure_in_a_definition_list() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "DefinitionList", "c": [[[{"t": "Str", "c": "t"}], [[{"t": "Figure", "c": [["", [], [["role", "1"], ["role", "2"]]], [null, []], [{"t": "Plain", "c": [{"t": "Str", "c": "x"}]}]]}]]]]}]}"###;
    let expected = "<dl>\n<dt>t</dt>\n<dd>\n<figure role=\"1\">\nx\n</figure>\n</dd>\n</dl>\n";
    let warnings: &[&str] = &["[WARNING] Ignoring duplicate attribute role=\"2\".\n"];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_24_code_in_an_image_description() {
    let options = WriterOptions::default();
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Image", "c": [["", [], []], [{"t": "Code", "c": [["", [], [["data-x", "1"], ["data-x", "2"]]], "c"]}], ["i.png", ""]]}]}]}"###;
    let expected = "<p><img src=\"i.png\" alt=\"c\" /></p>\n";
    let warnings: &[&str] = &[];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_24_reduced_tree_45() {
    let mut options = WriterOptions::default();
    options.columns = 40;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Note", "c": [{"t": "Para", "c": [{"t": "Note", "c": [{"t": "LineBlock", "c": [[{"t": "Code", "c": [["1a", [], [["role", "50%"], ["role", "v"]]], "c"]}]]}]}]}]}]}]}"###;
    let expected = "<p><a href=\"#fn1\" class=\"footnote-ref\"\nid=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a></p>\n<section id=\"footnotes\"\nclass=\"footnotes footnotes-end-of-document\"\nrole=\"doc-endnotes\">\n<hr />\n<ol>\n<li id=\"fn1\"><p><a href=\"#fn1\"\nclass=\"footnote-ref\" id=\"fnref1\"\nrole=\"doc-noteref\"><sup>1</sup></a><a\nhref=\"#fnref1\" class=\"footnote-back\"\nrole=\"doc-backlink\">↩\u{fe0e}</a></p></li>\n</ol>\n</section>\n";
    let warnings: &[&str] = &["[WARNING] Ignoring duplicate attribute role=\"v\".\n"];
    check(doc, &options, Version::Html5, expected, warnings);
}

#[test]
fn i_html_24_reduced_tree_277() {
    let mut options = WriterOptions::default();
    options.wrap_text = WrapOption::WrapPreserve;
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Note", "c": [{"t": "Para", "c": [{"t": "Note", "c": [{"t": "Para", "c": [{"t": "Code", "c": [["x y", [], [["data-x", "10"], ["data-x", "50%"]]], "c"]}]}]}]}, {"t": "Table", "c": [["", [], []], [null, []], [[{"t": "AlignRight"}, {"t": "ColWidthDefault"}]], [["", [], []], [[["", [], []], [[["", [], []], {"t": "AlignLeft"}, 2, 1, [{"t": "Plain", "c": [{"t": "Code", "c": [["i", [], [["title", "2in"], ["title", "v"]]], "a b"]}]}]], [["", [], []], {"t": "AlignCenter"}, 1, 2, []]]]]], [[["", [], []], 0, [[["", [], []], []]], [[["", [], []], []]]]], [["", [], []], []]]}]}]}]}"###;
    let expected = "<p><a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\" role=\"doc-noteref\"><sup>1</sup></a></p>\n<section id=\"footnotes\" class=\"footnotes footnotes-end-of-document\" role=\"doc-endnotes\">\n<hr />\n<ol>\n<li id=\"fn1\"><p><a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\" role=\"doc-noteref\"><sup>1</sup></a></p>\n<table>\n<thead>\n<tr>\n<th style=\"text-align: left;\"><code id=\"i\" title=\"2in\">a b</code></th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<th style=\"text-align: right;\"></th>\n</tr>\n\n<tr>\n<td style=\"text-align: right;\"></td>\n</tr>\n</tbody>\n</table>\n<a href=\"#fnref1\" class=\"footnote-back\" role=\"doc-backlink\">↩\u{fe0e}</a></li>\n</ol>\n</section>\n";
    let warnings: &[&str] = &[
        "[WARNING] Ignoring duplicate attribute data-x=\"50%\".\n",
        "[WARNING] Ignoring duplicate attribute title=\"v\".\n",
    ];
    check(doc, &options, Version::Html5, expected, warnings);
}
