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
