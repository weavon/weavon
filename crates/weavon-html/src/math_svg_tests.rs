//! Tests of the SVG math of ADR 31 (`HtmlMathMethod::MathSvg`).

use weavon_ast::{Block, Inline, MathType, Pandoc};
use weavon_core::{Context, HtmlMathMethod, WriterOptions};
use weavon_templates::Template;

use crate::Version;
use crate::html::write;

include!("../../weavon-native/tests/shared/table.rs");

fn doc(math: Vec<Inline>) -> Pandoc {
    Pandoc {
        blocks: vec![Block::Para(math)],
        ..Default::default()
    }
}

fn svg_options() -> WriterOptions {
    let mut options = WriterOptions::default();
    options.html_math_method = HtmlMathMethod::MathSvg;
    options
}

fn default_template() -> Template {
    let source = weavon_data::default_template("html5").unwrap();
    let mut load = |partial: &str| {
        weavon_data::data_file(&format!("templates/{partial}"))
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .ok_or("no such partial")
    };
    Template::compile("default.html5", source, 64, &mut load).unwrap()
}

/// Writes `doc` and returns the HTML with the rendered warnings.
fn render(doc: &Pandoc, options: &WriterOptions) -> (String, Vec<String>) {
    let mut context = Context::pure();
    let html = write(doc, options, &mut context, Version::Html5).unwrap();
    let log = context
        .log()
        .iter()
        .map(|m| m.render().into_string())
        .collect();
    (html.into_string(), log)
}

#[test]
fn inline_and_display_math_become_svg_elements() {
    let (html, log) = render(
        &doc(ast! { Math InlineMath "x^2" _ Math DisplayMath "\\frac{a}{b}" }),
        &svg_options(),
    );
    assert!(log.is_empty(), "{log:?}");
    assert!(html.starts_with("<p><svg "), "{html}");
    assert_eq!(html.matches("<svg ").count(), 2, "{html}");
    assert_eq!(html.matches("</svg>").count(), 2, "{html}");
    assert!(html.contains("class=\"math inline\""), "{html}");
    assert!(html.contains("class=\"math display\""), "{html}");
    assert!(html.contains("role=\"img\" aria-label=\"x^2\""), "{html}");
    for absent in ["<math", "<script", "\\(", "<span class=\"math"] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
}

#[test]
fn a_standalone_page_has_no_script_and_centres_display_math() {
    let mut options = svg_options();
    options.template = Some(default_template());
    options.variables.insert("pagetitle", "T");
    let (html, _) = render(&doc(ast! { Math DisplayMath "a+b" }), &options);
    assert!(html.contains("<svg "), "{html}");
    assert!(!html.contains("<script"), "{html}");
    assert!(!html.contains("<link rel=\"stylesheet\""), "{html}");
    assert!(html.contains(".display.math{display: block;"), "{html}");
}

#[test]
fn markup_in_tex_text_stays_escaped() {
    let tex = "\\text{<script>alert(1)</script>}";
    let (html, _) = render(
        &doc(vec![Inline::Math(MathType::InlineMath, tex.into())]),
        &svg_options(),
    );
    assert!(!html.contains("<script"), "{html}");
    assert!(!html.contains("</script"), "{html}");
    assert!(html.contains("&lt;script&gt;"), "{html}");
}

#[test]
fn invalid_tex_falls_back_to_the_source_with_a_warning() {
    let (html, log) = render(&doc(ast! { Math InlineMath "x^" }), &svg_options());
    assert_eq!(html, "<p><span class=\"math inline\">$x^$</span></p>");
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(
        log[0].starts_with("[WARNING] Could not convert TeX math x^, rendering as TeX"),
        "{log:?}"
    );
}

#[test]
fn an_email_link_obfuscates_the_svg_text() {
    let mut options = svg_options();
    options.email_obfuscation = weavon_core::ObfuscationMethod::ReferenceObfuscation;
    let link = Inline::link(
        weavon_ast::Attr::default(),
        ast! { Math InlineMath "x" },
        weavon_ast::Target::new("mailto:me@x.org", ""),
    );
    let (html, _) = render(&doc(vec![link]), &options);
    assert!(html.contains("<svg "), "{html}");
    assert!(html.contains("<title>&#120;</title>"), "{html}");
    assert!(html.contains("</svg>"), "{html}");
}
