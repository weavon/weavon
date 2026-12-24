use crate::text::find_any;
use weavon_ast::slicing::SliceExt as _;
use weavon_html_reader_cold::gdocs::verify_google_docs_tokens;
pub use weavon_html_reader_cold::gdocs::{normalize_google_docs_html, unwrap_google_redirect};
use weavon_tagsoup::{CompactKind, CompactTokens};

/// Returns `true` when `input` carries real Google Docs HTML export or clipboard markers.
///
/// Ordinary HTML pages that merely contain a `google.com/url?q=` redirect link
/// or mention marker substrings in body text or HTML comments are NOT classified
/// as Google Docs HTML so their styles and markup stay intact.
pub fn is_google_docs_html(input: &str) -> bool {
    has_marker_text(input) && verify_google_docs_tokens(input)
}

pub(crate) fn is_google_docs_page(input: &str, tokens: &CompactTokens) -> bool {
    has_marker_element(input, tokens) && is_google_docs_html(input)
}

const WIDE_SPAN_LEN: usize = u32::MAX as usize;

fn has_marker_element(input: &str, tokens: &CompactTokens) -> bool {
    for token in &tokens.tokens {
        if token.kind() != CompactKind::Open {
            continue;
        }
        let tlen = token.text.len();
        if (tlen == 5 || tlen == WIDE_SPAN_LEN)
            && tokens.resolve(input, token.text).eq_ignore_ascii_case("style")
        {
            return true;
        }
        let raw = tokens.raw_attrs(token.attr_range());
        if raw.is_empty() {
            continue;
        }
        let is_four = tlen == 4 || tlen == WIDE_SPAN_LEN;
        for attr in raw {
            let klen = attr.key.len();
            let vlen = attr.value.len();
            if klen == 2 {
                if vlen >= 19
                    && tokens
                        .resolve(input, attr.value)
                        .starts_with("docs-internal-guid-")
                {
                    return true;
                }
            } else if klen == 5 {
                if vlen >= 8 {
                    let value = tokens.resolve(input, attr.value);
                    if (value.as_bytes().contains(&b'_') && value.contains("lst-kix_"))
                        || (is_four
                            && value.contains("doc-content")
                            && tokens.resolve(input, token.text).eq_ignore_ascii_case("body"))
                    {
                        return true;
                    }
                }
            } else if klen == 7 {
                if is_four
                    && vlen >= UTF8_CONTENT.len()
                    && tokens.resolve(input, token.text).eq_ignore_ascii_case("meta")
                    && tokens
                        .resolve(input, attr.value)
                        .trim()
                        .eq_ignore_ascii_case(UTF8_CONTENT)
                {
                    return true;
                }
            } else if klen == WIDE_SPAN_LEN {
                let name = tokens.resolve(input, token.text);
                let key = tokens.resolve(input, attr.key);
                let value = tokens.resolve(input, attr.value);
                let matched = match key.len() {
                    2 => value.starts_with("docs-internal-guid-"),
                    5 => {
                        value.as_bytes().contains(&b'_') && value.contains("lst-kix_")
                            || name.eq_ignore_ascii_case("body") && value.contains("doc-content")
                    }
                    7 if name.eq_ignore_ascii_case("meta") => {
                        value.trim().eq_ignore_ascii_case(UTF8_CONTENT)
                    }
                    _ => false,
                };
                if matched {
                    return true;
                }
            }
        }
    }
    false
}

const UTF8_CONTENT: &str = "text/html; charset=utf-8";

fn has_marker_text(input: &str) -> bool {
    let bytes = input.as_bytes();
    let around = |index: usize, before: &[u8], after: &[u8]| {
        bytes.at(..index).ends_with(before) && bytes.at(index..).starts_with(after)
    };
    find_any(bytes, *b"-<", |index| match bytes.get(index + 1) {
        Some(b'g') => around(index, b"docs-internal", b"-guid-"),
        Some(b'c') => around(index, b"doc", b"-content"),
        Some(b'k') => around(index, b"lst", b"-kix_"),
        Some(b's' | b'S') => bytes
            .get(index..index + 6)
            .is_some_and(|tag| tag.eq_ignore_ascii_case(b"<style")),
        Some(b'8') => {
            let end = index + 2;
            index
                .checked_sub(UTF8_CONTENT.len() - 2)
                .and_then(|start| start.checked_sub(9))
                .and_then(|start| bytes.get(start..=end))
                .and_then(|content| content.split_at_checked(8))
                .is_some_and(|(name, value)| {
                    name.eq_ignore_ascii_case(b"content=")
                        && matches!(value.first(), Some(b'"' | b'\''))
                        && value.first() == value.last()
                        && value.get(1..value.len() - 1).is_some_and(|value| {
                            value.eq_ignore_ascii_case(UTF8_CONTENT.as_bytes())
                        })
                })
        }
        _ => false,
    })
    .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwraps_google_redirect_urls_and_rejects_unsafe_schemes() {
        assert_eq!(
            unwrap_google_redirect(
                "https://www.google.com/url?q=https%3A%2F%2Fexample.com%2Fdocs%3Fa%3D1%26b%3D2&sa=D&source=editors&ust=1234&usg=AOvVaw123"
            ),
            "https://example.com/docs?a=1&b=2"
        );
        assert_eq!(
            unwrap_google_redirect("https://example.com/plain"),
            "https://example.com/plain"
        );
        // Never unwrap javascript: targets.
        let unsafe_url = "https://www.google.com/url?q=javascript%3Aalert(1)&sa=D";
        assert_eq!(unwrap_google_redirect(unsafe_url), unsafe_url);
    }

    #[test]
    fn detects_google_docs_markers_without_false_positives() {
        assert!(is_google_docs_html(
            r#"<b id="docs-internal-guid-abc123" style="font-weight:normal;"><p>Hi</p></b>"#
        ));
        assert!(is_google_docs_html(
            r#"<html><head><meta content="text/html; charset=UTF-8" http-equiv="content-type"><style type="text/css">.c0{font-weight:700}</style></head><body class="c1 doc-content"><h1 id="h.abc123" class="c0">Hi</h1></body></html>"#
        ));
        // Ordinary HTML containing a single google.com/url?q= link must NOT trigger full cleanup.
        assert!(!is_google_docs_html(
            r#"<html><head><style>.lead{color:#333}</style></head><body><p class="lead"><a href="https://www.google.com/url?q=https%3A%2F%2Fweavon.org&sa=D">Weavon</a></p></body></html>"#
        ));
        assert!(!is_google_docs_html(
            r#"<html><head><title>Plain</title></head><body><h1 id="intro">Hello</h1><p class="lead">World</p></body></html>"#
        ));
    }

    #[test]
    fn a_page_and_its_tokens_give_the_same_answer_as_its_text() {
        let guid = r#"<b id="docs-internal-guid-1">x</b>"#;
        let kix = r#"<ul class="lst-kix_a-0"><li>x</li></ul>"#;
        for (page, expected) in [
            (guid.to_owned(), true),
            (guid.to_uppercase(), false),
            (kix.to_owned(), true),
            (kix.replace("ul", "body"), true),
            (guid.replace("docs", "&#100;ocs"), false),
            (format!("<!-- {guid} -->"), false),
            (guid.replace('<', "&lt;"), false),
            ("<p>docs-internal-guid-1 lst-kix_a</p>".to_owned(), false),
        ] {
            for before in 0..9 {
                let page = format!("{}{page}", "é".repeat(before));
                let (tokens, _) = weavon_tagsoup::tokenize_compact(&page);
                assert_eq!(is_google_docs_html(&page), expected, "{page}");
                assert_eq!(is_google_docs_page(&page, &tokens), expected, "{page}");
            }
        }
    }

    #[test]
    fn normalizes_spans_links_comments_and_heading_ids() {
        let html = r##"<html><head><meta content="text/html; charset=UTF-8" http-equiv="content-type"><style type="text/css">.c0{color:#000}.c1{font-weight:700}.c2{font-style:italic}.c3{text-decoration:line-through}.c4{font-family:"Courier New"}</style></head><body class="c0 doc-content"><h1 class="c0" id="h.30j0zll"><span class="c1">Overview</span></h1><h2 class="c0" id="h.dup1">Overview</h2><p class="c0"><a href="#h.30j0zll">Top</a> <a href="#h.dup1">Second</a> <span class="c1">Bold</span> <span class="c2">Italic</span> <span class="c2" style="font-style:normal">ResetItalic</span> <span class="c3">Strike</span> <span class="c3" style="text-decoration:none">ResetStrike</span> <span class="c4">code_fn()</span><sup class="c0"><a href="#cmnt1" id="cmnt_ref1">[a]</a></sup> <a class="c0" href="https://www.google.com/url?q=https%3A%2F%2Fexample.com%2Fguide&sa=D&ust=99">Guide</a></p></body></html>"##;
        let out = normalize_google_docs_html(html);
        assert!(out.contains("<h1><strong>Overview</strong></h1>"), "{out}");
        assert!(out.contains(r##"<a href="#overview">Top</a>"##), "{out}");
        assert!(
            out.contains(r##"<a href="#overview-1">Second</a>"##),
            "{out}"
        );
        assert!(out.contains("<strong>Bold</strong>"), "{out}");
        assert!(out.contains("<em>Italic</em>"), "{out}");
        assert!(
            !out.contains("<em>ResetItalic</em>") && out.contains("ResetItalic"),
            "inline font-style:normal must clear class italic: {out}"
        );
        assert!(out.contains("<del>Strike</del>"), "{out}");
        assert!(
            !out.contains("<del>ResetStrike</del>") && out.contains("ResetStrike"),
            "inline text-decoration:none must clear class strike: {out}"
        );
        assert!(out.contains("<code>code_fn()</code>"), "{out}");
        assert!(out.contains(r#"href="https://example.com/guide""#), "{out}");
        assert!(!out.contains("cmnt1"), "{out}");
        assert!(!out.contains("cmnt_ref1"), "{out}");
        assert!(!out.contains("class=\"c0\""), "{out}");
        assert!(!out.contains("h.30j0zll"), "{out}");
        assert!(!out.contains("h.dup1"), "{out}");
    }

    #[test]
    fn detects_and_normalizes_doc_content_body_without_style_tag() {
        let html = concat!(
            r#"<html><head><title>Notes</title></head>"#,
            r#"<body class="c0 doc-content"><p class="c1">"#,
            r#"<span style="font-weight:700">Bold</span> "#,
            r#"<a href="https://www.google.com/url?q=https%3A%2F%2Fexample.com%2Fdocs&amp;sa=D&amp;ust=1">Docs</a>"#,
            r#"</p></body></html>"#,
        );
        assert!(is_google_docs_html(html));
        let out = normalize_google_docs_html(html);
        assert!(out.contains("<strong>Bold</strong>"), "{out}");
        assert!(out.contains(r#"href="https://example.com/docs""#), "{out}");
        assert!(!out.contains("google.com/url"), "{out}");
        assert!(!out.contains("doc-content"), "{out}");
        assert!(!out.contains("class=\"c0\""), "{out}");
        // Plain div.doc-content without style or Google Docs markers must not false-positive.
        assert!(!is_google_docs_html(
            r#"<html><body><div class="doc-content"><p>Normal docs site</p></div></body></html>"#
        ));
        // Ordinary HTML with `<body class="doc-content">` (even with utf-8 meta or plain style)
        // must not trigger Google Docs normalization or strip span IDs.
        for plain in [
            r#"<html><head><meta content="text/html; charset=UTF-8" http-equiv="content-type"></head><body class="doc-content"><p><span id="keep">Text</span></p></body></html>"#,
            r#"<html><head><style>.doc-content{max-width:800px}</style></head><body class="doc-content"><p><span id="keep">Text</span></p></body></html>"#,
        ] {
            assert!(!is_google_docs_html(plain), "false positive on {plain}");
        }
    }
}
