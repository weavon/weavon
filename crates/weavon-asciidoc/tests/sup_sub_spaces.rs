//! Spaces in superscript and subscript: plain in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> mode, U+00A0
//! in native mode (Asciidoctor needs them to see the markup).

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use weavon_asciidoc::writer;
use weavon_ast::json;
use weavon_core::{Context, FormatSpec, Output, WriterOptions};

/// The AST that <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> reads from this HTML (`-f html+raw_html`):
///
/// ```html
/// <p>x<sup>a b</sup> y</p>
/// <p>x<sub>a b</sub> y</p>
/// <p>x<sup><b>a b</b></sup> y</p>
/// <p>Text<sup><a id="ref1">[</a> <a href="#fn1">1</a> ]</sup> more.</p>
/// <p>x<sup>ab</sup> y</p>
/// ```
const AST: &str = r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"Superscript","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Space"},{"t":"Str","c":"y"}]},{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"Subscript","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Space"},{"t":"Str","c":"y"}]},{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"Superscript","c":[{"t":"Strong","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Str","c":"b"}]}]},{"t":"Space"},{"t":"Str","c":"y"}]},{"t":"Para","c":[{"t":"Str","c":"Text"},{"t":"Superscript","c":[{"t":"Span","c":[["ref1",[],[]],[{"t":"Str","c":"["}]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"1"}],["#fn1",""]]},{"t":"Space"},{"t":"Str","c":"]"}]},{"t":"Space"},{"t":"Str","c":"more."}]},{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"Superscript","c":[{"t":"Str","c":"ab"}]},{"t":"Space"},{"t":"Str","c":"y"}]}]}"##;

/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> output with `--wrap=none`, the same for all three dialects.
const PANDOC: &str = "x^a b^ y

x~a b~ y

x^*a b*^ y

Text^[#ref1]#++[++# link:#fn1[1] ++]++^ more.

x^ab^ y";

fn write(format: &str, native: bool) -> String {
    let doc = json::from_json(AST).unwrap();
    let mut options = WriterOptions::default();
    options.extensions = FormatSpec::parse(format).extensions().unwrap();
    options.wrap_text = weavon_core::WrapOption::WrapNone;
    options.native_features = native;
    let mut context = Context::pure();
    let Output::Text(text) = writer(format)
        .unwrap()
        .write(&doc, &options, &mut context)
        .unwrap()
    else {
        panic!("Expected text output.");
    };
    text.trim_end().to_string()
}

#[test]
fn compat_mode_keeps_plain_spaces() {
    for format in ["asciidoc", "asciidoctor", "asciidoc_legacy"] {
        assert_eq!(write(format, false), PANDOC, "{format}");
    }
}

#[test]
fn native_mode_uses_no_break_spaces() {
    let expected = PANDOC
        .replace("^a b^", "^a\u{a0}b^")
        .replace("~a b~", "~a\u{a0}b~")
        .replace("^*a b*^", "^*a\u{a0}b*^")
        .replace("# link:#fn1[1] ++", "#\u{a0}link:#fn1[1]\u{a0}++");
    for format in ["asciidoc", "asciidoctor", "asciidoc_legacy"] {
        assert_eq!(write(format, true), expected, "{format}");
    }
}
