//! Tests of math symbols, OpenType MATH layout, color glyphs, embedding
//! rights and vertical text.

use super::*;
use weavon_ast::MathType;

/// Returns the text that Poppler `pdftotext` gives, or `None` when that
/// program is not installed.
fn poppler_text(name: &str, pdf: &[u8]) -> Option<String> {
    let run = |args: &[&std::ffi::OsStr]| {
        std::process::Command::new("pdftotext")
            .args(args)
            .output()
            .ok()
    };
    let banner = run(&["-v".as_ref()])?;
    if !String::from_utf8_lossy(&banner.stderr).contains("poppler") {
        return None;
    }
    let path = std::env::temp_dir().join(format!("weavon-{name}-{}.pdf", std::process::id()));
    std::fs::write(&path, pdf).unwrap();
    let out = run(&["-raw".as_ref(), path.as_os_str(), "-".as_ref()]);
    std::fs::remove_file(&path).unwrap();
    let out = out?;
    assert!(out.status.success(), "{out:?}");
    Some(String::from_utf8(out.stdout).unwrap())
}

fn formula_doc(tex: &str) -> Pandoc {
    doc(
        &[],
        vec![Block::Para(vec![math(MathType::InlineMath, tex)])],
    )
}

#[test]
fn a_reader_extracts_each_math_symbol_that_paths_draw() {
    let cases = [
        (r"\nabla f = 0", "∇f=0"),
        (r"x \in \emptyset", "x∈∅"),
        (r"\forall x \exists y", "∀x∃y"),
        (r"\langle a \rangle", "⟨a⟩"),
        (r"p \Rightarrow q", "p⇒q"),
    ];
    for (tex, expected) in cases {
        let pdf = render(&formula_doc(tex));
        let squeeze = |text: String| text.split_whitespace().collect::<String>();
        assert_eq!(squeeze(extracted_text(&pdf)), expected, "weavon, {tex}");
        if let Some(text) = poppler_text("math-symbols", &pdf) {
            let with_page_number = format!("{expected}1");
            assert_eq!(squeeze(text), with_page_number, "poppler, {tex}");
        }
    }
}

#[path = "../../../weavon-typeset/src/math/fixture.rs"]
mod math_fixture;

/// Writes display formulas with the font `font` as `pdf-font`.
fn formulas_with_font(font: Vec<u8>, formulas: &[&str]) -> (Vec<u8>, Context) {
    let mut context = context_with_files(&[("/fonts/math", font)]);
    let blocks = formulas
        .iter()
        .map(|tex| Block::Para(vec![math(MathType::DisplayMath, tex)]))
        .collect();
    let pdf = write_embedded_pdf(
        &doc(&[("pdf-font", meta_text("/fonts/math"))], blocks),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    (pdf, context)
}

/// Checks the structure, the diagnostics and the two compliance profiles.
fn check_formulas(pdf: &[u8], context: &Context) {
    check_structure(pdf);
    assert_eq!(codes(context), Vec::<String>::new());
    for standard in [
        weavon_pdf::ComplianceStandard::PdfA2u,
        weavon_pdf::ComplianceStandard::PdfUa1,
    ] {
        let report = weavon_pdf::check_pdf_compliance(pdf, standard);
        assert!(report.passed, "{}", report.format_human());
    }
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

#[test]
fn embedded_math_of_a_math_table_extracts_each_symbol_one_time() {
    let rows = ["a"; 12].join(r"\\");
    let tall = format!(r"\left(\begin{{matrix}}{rows}\end{{matrix}}\right.");
    let (pdf, context) = formulas_with_font(
        math_fixture::math_font(),
        &[
            r"\nabla f = 0",
            r"\sum_{i=1}^n x_i",
            r"\frac{a}{b} + \sqrt{c}",
            &tall,
        ],
    );
    check_formulas(&pdf, &context);
    let text = extracted_text(&pdf);
    for (symbol, count) in [('∇', 1), ('∑', 1), ('√', 1), ('=', 2), ('(', 1), ('a', 13)] {
        assert_eq!(text.matches(symbol).count(), count, "{symbol} in {text}");
    }
    if let Some(text) = poppler_text("math-table", &pdf) {
        assert!(squeezed(&text).starts_with("∇f=0"), "{text}");
        for (symbol, count) in [('∑', 1), ('√', 1), ('(', 1), ('a', 13)] {
            assert_eq!(text.matches(symbol).count(), count, "{symbol} in {text}");
        }
    }
}

/// An installed OpenType math font with CFF outlines, or `None`.
fn installed_math_font() -> Option<Vec<u8>> {
    [
        "/System/Library/Fonts/Supplemental/STIXTwoMath.otf",
        "/usr/share/fonts/opentype/stix-two/STIXTwoMath-Regular.otf",
        "/usr/share/texmf/fonts/opentype/public/lm-math/latinmodern-math.otf",
    ]
    .iter()
    .find_map(|path| std::fs::read(path).ok())
}

#[test]
fn embedded_math_of_an_installed_font_extracts_plain_letters() {
    let Some(font) = installed_math_font() else {
        return;
    };
    let (pdf, context) = formulas_with_font(
        font,
        &[
            r"\nabla f = 0",
            r"\int_0^1 \left(\frac{x}{y}\right) dx",
            r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
            r"\hat{x} + \mathbb{R} + \mathbf{A}",
        ],
    );
    check_formulas(&pdf, &context);
    let text = poppler_text("installed-math", &pdf).unwrap_or_else(|| extracted_text(&pdf));
    let text = squeezed(&text);
    assert!(text.starts_with("∇f=0"), "{text}");
    for part in ["∫", "dx", "ℝ", "A"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}
