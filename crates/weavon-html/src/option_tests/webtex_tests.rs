//! Hand-written tests. `tools/oracle_tests.py` does not write this file.

use super::*;

#[test]
fn webtex_trims_outer_whitespace() {
    let mut options = WriterOptions::default();
    options.html_math_method =
        HtmlMathMethod::WebTex("https://latex.codecogs.com/png.latex?".into());
    let doc = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Math", "c": [{"t": "DisplayMath"}, "\na + b\n= c\n"]}]}]}"###;
    let expected = "<p><img style=\"vertical-align:middle\"\nsrc=\"https://latex.codecogs.com/png.latex?%5Cdisplaystyle%20a%20%2B%20b%0A%3D%20c\"\nalt=\"a + b\n= c\" title=\"a + b\n= c\" class=\"math display\" /></p>\n";
    check(doc, &options, Version::Html5, expected, &[]);
}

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
