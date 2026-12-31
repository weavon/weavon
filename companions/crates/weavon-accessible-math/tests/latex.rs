//! LaTeX to canonical MathML.

mod common;

use common::{content, latex};
use weavon_accessible_math::lower;
use weavon_accessible_math::mathml::{Display, MathNode};
use weavon_accessible_math::{Problem, SourceError};

fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        assert_eq!(content(&latex(source)), *expected, "{source}");
    }
}

#[test]
fn scripts() {
    check(&[
        ("x^2", "<msup><mi>x</mi><mn>2</mn></msup>"),
        ("x_i^2", "<msubsup><mi>x</mi><mi>i</mi><mn>2</mn></msubsup>"),
        ("x^2_i", "<msubsup><mi>x</mi><mi>i</mi><mn>2</mn></msubsup>"),
        (
            "x^{-1}",
            "<msup><mi>x</mi><mrow><mo>−</mo><mn>1</mn></mrow></msup>",
        ),
        ("x^12", "<msup><mi>x</mi><mn>1</mn></msup><mn>2</mn>"),
        ("f'", "<msup><mi>f</mi><mo>′</mo></msup>"),
        ("f''_n", "<msubsup><mi>f</mi><mi>n</mi><mo>″</mo></msubsup>"),
        (
            "(a+b)^2",
            "<msup><mrow><mo>(</mo><mi>a</mi><mo>+</mo><mi>b</mi><mo>)</mo></mrow><mn>2</mn></msup>",
        ),
        (
            "{}_6^{14}C",
            "<msubsup><mrow></mrow><mn>6</mn><mn>14</mn></msubsup><mi>C</mi>",
        ),
    ]);
}

#[test]
fn fractions_and_roots() {
    check(&[
        (r"\frac12", "<mfrac><mn>1</mn><mn>2</mn></mfrac>"),
        (r"{a \over b}", "<mfrac><mi>a</mi><mi>b</mi></mfrac>"),
        (
            r"\binom{n}{k}",
            "<mo>(</mo><mfrac linethickness=\"0\"><mi>n</mi><mi>k</mi></mfrac><mo>)</mo>",
        ),
        (r"\sqrt{x}", "<msqrt><mi>x</mi></msqrt>"),
        (r"\sqrt[3]{x}", "<mroot><mi>x</mi><mn>3</mn></mroot>"),
    ]);
}

#[test]
fn operators_with_limits() {
    let limits = "<mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n</mi>";
    check(&[
        (
            r"\sum_{i=1}^n",
            &format!("<munderover><mo>∑</mo>{limits}</munderover>"),
        ),
        (
            r"\int_0^1",
            "<msubsup><mo>∫</mo><mn>0</mn><mn>1</mn></msubsup>",
        ),
        (
            r"\lim_{x\to0}",
            "<munder><mi>lim</mi><mrow><mi>x</mi><mo>→</mo><mn>0</mn></mrow></munder>",
        ),
        (
            r"\operatorname*{argmax}_x",
            "<munder><mi>argmax</mi><mi>x</mi></munder>",
        ),
    ]);
}

#[test]
fn letters_and_fonts() {
    check(&[
        (
            r"\alpha\Gamma",
            "<mi>α</mi><mi mathvariant=\"normal\">Γ</mi>",
        ),
        (r"\mathbf{x}", "<mi>𝐱</mi>"),
        (r"\boldsymbol{\alpha}", "<mi>𝜶</mi>"),
        (r"\mathbb{R}", "<mi>ℝ</mi>"),
        (r"\mathcal{L}", "<mi>ℒ</mi>"),
        (r"\mathfrak{g}", "<mi>𝔤</mi>"),
        (
            r"\mathrm{d}x",
            "<mi mathvariant=\"normal\">d</mi><mi>x</mi>",
        ),
        (r"\mathrm{eff}", "<mi>eff</mi>"),
        (r"{\bf x} y", "<mi>𝐱</mi><mi>y</mi>"),
        ("3.14 x", "<mn>3.14</mn><mi>x</mi>"),
        ("1{,}000", "<mn>1,000</mn>"),
    ]);
}

#[test]
fn fences_and_accents() {
    check(&[
        (
            r"\left(\frac{a}{b}\right]",
            "<mo>(</mo><mfrac><mi>a</mi><mi>b</mi></mfrac><mo>]</mo>",
        ),
        (r"\left. x \right|", "<mi>x</mi><mo>|</mo>"),
        (r"\big( x \Big)", "<mo>(</mo><mi>x</mi><mo>)</mo>"),
        (r"\langle x \rangle", "<mo>⟨</mo><mi>x</mi><mo>⟩</mo>"),
        (
            r"\hat{x}",
            "<mover accent=\"true\"><mi>x</mi><mo>^</mo></mover>",
        ),
        (
            r"\underbrace{x}_n",
            "<munder><munder accentunder=\"true\"><mi>x</mi><mo>⏟</mo></munder><mi>n</mi></munder>",
        ),
        (r"\not=", "<mo>≠</mo>"),
        (
            r"\boxed{x}",
            "<menclose notation=\"box\"><mi>x</mi></menclose>",
        ),
        (r"\xrightarrow{f}", "<mover><mo>→</mo><mi>f</mi></mover>"),
    ]);
}

#[test]
fn tables() {
    let cell = |body: &str| format!("<mtd>{body}</mtd>");
    let row = |cells: &[&str]| -> String {
        let cells: String = cells.iter().map(|body| cell(body)).collect();
        format!("<mtr>{cells}</mtr>")
    };
    let matrix = row(&["<mn>1</mn>", "<mn>0</mn>"]) + &row(&["<mn>0</mn>", "<mi>a</mi>"]);
    let lines = row(&["<mi>a</mi>", "<mo>=</mo><mi>b</mi>"]) + &row(&["", "<mo>=</mo><mi>c</mi>"]);
    check(&[
        (
            r"\begin{pmatrix}1&0\\0&a\end{pmatrix}",
            &format!("<mo>(</mo><mtable>{matrix}</mtable><mo>)</mo>"),
        ),
        (
            r"\begin{bmatrix}1&0\\0&a\\\end{bmatrix}",
            &format!("<mo>[</mo><mtable>{matrix}</mtable><mo>]</mo>"),
        ),
        (
            r"\begin{array}{c|c}1&0\\\hline 0&a\end{array}",
            &format!("<mtable>{matrix}</mtable>"),
        ),
        (
            r"\begin{aligned}a&=b\\&=c\end{aligned}",
            &format!("<mtable>{lines}</mtable>"),
        ),
    ]);
}

#[test]
fn text_keeps_its_spaces_and_its_math() {
    check(&[
        (
            r"x \text{ if } y",
            "<mi>x</mi><mtext>\u{a0}if\u{a0}</mtext><mi>y</mi>",
        ),
        (
            r"\text{for $n$ odd}",
            "<mtext>for\u{a0}</mtext><mi>n</mi><mtext>\u{a0}odd</mtext>",
        ),
    ]);
}

#[test]
fn spaces_and_comments_have_no_effect() {
    for source in [
        "a+b",
        " a + b ",
        r"a\,+\;b",
        "a % the first\n + b",
        r"{a}+{{b}}",
    ] {
        assert_eq!(latex(source), latex("a+b"), "{source}");
    }
}

#[test]
fn the_display_mode_goes_into_the_tree() {
    let formula = lower::latex("x", Display::Block).unwrap();
    assert!(matches!(
        formula,
        MathNode::Math {
            display: Display::Block,
            ..
        }
    ));
}

#[test]
fn an_unknown_part_is_an_error_with_its_position() {
    let error = |source| lower::latex(source, Display::Inline).unwrap_err();
    let cases = [
        (r"x+\foo{y}", 2, Problem::UnsupportedCommand(r"\foo".into())),
        (
            r"\begin{tikzcd}\end{tikzcd}",
            6,
            Problem::UnsupportedEnvironment("tikzcd".into()),
        ),
        ("x^2^3", 3, Problem::DoubleScript),
        ("x_1_2", 3, Problem::DoubleScript),
        (r"\frac{1}", 8, Problem::UnexpectedEnd),
        ("{x", 2, Problem::UnexpectedEnd),
    ];
    for (source, offset, problem) in cases {
        assert_eq!(error(source), SourceError { offset, problem }, "{source}");
    }
    for source in [
        "x}",
        "x & y }",
        r"\left( x",
        r"x \right)",
        r"\end{matrix}",
        "x^",
        "$x$",
    ] {
        assert!(lower::latex(source, Display::Inline).is_err(), "{source}");
    }
}
