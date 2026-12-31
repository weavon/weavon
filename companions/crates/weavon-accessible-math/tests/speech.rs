//! The words of the built-in English engine.

mod common;

use common::{latex, mathml, words};

fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        assert_eq!(words(&latex(source)), *expected, "{source}");
    }
}

#[test]
fn scripts() {
    check(&[
        ("x^2", "x squared"),
        ("x^3", "x cubed"),
        ("x^n", "x to the power n"),
        ("x^{-1}", "x to the power negative 1"),
        ("x^{n+1}", "x to the power n plus 1 end power"),
        ("x_i", "x sub i"),
        ("x_{i+1}^2", "x sub i plus 1 end sub squared"),
        ("(a+b)^2", "open paren a plus b close paren squared"),
        ("f''(x)", "f double prime open paren x close paren"),
        ("A^T", "cap A superscript cap T"),
        ("x^*", "x star"),
        (r"90^\circ", "90 degrees"),
    ]);
}

#[test]
fn fractions_and_roots() {
    check(&[
        (r"\frac12", "1 half"),
        (r"\frac34", "3 fourths"),
        (r"\frac{a}{b}", "a over b"),
        (
            r"\frac{x+1}{2}",
            "fraction with numerator x plus 1 and denominator 2 end fraction",
        ),
        (r"\sqrt2", "square root of 2"),
        (r"\sqrt{x+1}", "square root of x plus 1 end root"),
        (r"\sqrt[3]{x}", "cube root of x"),
        (r"\sqrt[n]{x}", "n-th root of x"),
        (r"\sqrt[21]{x}", "21st root of x"),
        (r"\binom{n}{k}", "n choose k"),
    ]);
}

#[test]
fn operators_with_limits() {
    check(&[
        (r"\sum_{i=1}^n a_i", "sum from i equals 1 to n of a sub i"),
        (r"\sum_{i\in I} a_i", "sum over i in cap I of a sub i"),
        (r"\int_0^1 x\,dx", "integral from 0 to 1 of x d x"),
        (r"\prod_k k", "product over k of k"),
        (
            r"\lim_{x\to0} f(x)",
            "limit as x approaches 0 of f open paren x close paren",
        ),
        (r"\sin x", "sine of x"),
        (r"\log_2 n", "log sub 2 of n"),
    ]);
}

#[test]
fn letters() {
    check(&[
        ("X", "cap X"),
        (r"\alpha\Omega", "alpha cap omega"),
        (r"\mathbf{X}", "bold cap X"),
        (r"\mathbb{R}", "blackboard bold cap R"),
        (r"\mathcal{L}", "script cap L"),
    ]);
}

#[test]
fn a_sign_has_a_different_word_than_an_operator() {
    check(&[
        ("-x", "negative x"),
        ("a-b", "a minus b"),
        ("a=-b", "a equals negative b"),
        ("(-1)-1", "open paren negative 1 close paren minus 1"),
        ("|a|-1", "absolute value of a end absolute value minus 1"),
        (r"x\pm1", "x plus or minus 1"),
    ]);
}

#[test]
fn bars_are_named_when_they_are_a_pair() {
    check(&[
        ("|x+1|", "absolute value of x plus 1 end absolute value"),
        ("2|x|", "2 absolute value of x end absolute value"),
        (r"\|x\|_2", "norm of x end norm sub 2"),
        (
            "P(A|B)",
            "cap P open paren cap A vertical bar cap B close paren",
        ),
        ("a|b|c", "a vertical bar b vertical bar c"),
    ]);
}

#[test]
fn accents() {
    check(&[
        (r"\hat{x}", "x hat"),
        (r"\overline{ab}", "quantity a b end quantity bar"),
        (r"\vec{v}", "v vector"),
        (r"\overbrace{a}^{n}", "a with brace above with n above"),
    ]);
}

#[test]
fn tables() {
    check(&[
        (
            r"\begin{pmatrix}1&0\\0&\end{pmatrix}",
            "2 by 2 matrix; row 1, column 1: 1; column 2: 0; \
             row 2, column 1: 0; column 2: blank; end matrix",
        ),
        (
            r"\begin{vmatrix}a\end{vmatrix}",
            "determinant of 1 by 1 matrix; row 1, column 1: a; end determinant",
        ),
        (
            r"\begin{cases}1&x>0\\0&\text{otherwise}\end{cases}",
            "2 cases; case 1: 1, x greater than 0; case 2: 0, otherwise; end cases",
        ),
        (
            r"\begin{aligned}a&=b\\&=c\end{aligned}",
            "2 lines; line 1: a equals b; line 2: equals c; end lines",
        ),
    ]);
}

#[test]
fn different_formulas_sound_different() {
    let pairs = [
        ("x^{n+1}", "x^n+1"),
        ("x_{i+1}", "x_i+1"),
        (r"\sqrt{x}+1", r"\sqrt{x+1}"),
        (r"\frac{a}{b+c}", r"\frac{a}{b}+c"),
        (r"\frac{a}{b}c", r"\frac{a}{bc}"),
        ("a^bc", "a^{bc}"),
        ("x_{i^2}", "x_i^2"),
        ("{x^2}_i", "x_i^2"),
        ("X", "x"),
        (r"\mathbf{x}", "x"),
        (r"\overline{ab}", r"a\overline{b}"),
        ("a-b", "a(-b)"),
        (r"\sum_{i=1}^n a", r"\sum_{i=1}^{na}"),
        (r"\cancel{x}", "x"),
        (r"\not\sim", r"\sim"),
    ];
    for (left, right) in pairs {
        let (first, second) = (words(&latex(left)), words(&latex(right)));
        assert_ne!(
            first.replace(',', ""),
            second.replace(',', ""),
            "{left} {right}"
        );
    }
}

#[test]
fn a_rare_symbol_has_its_unicode_name() {
    let symbol = |ch: char| words(&mathml(&format!("<mi>a</mi><mo>{ch}</mo><mi>b</mi>")));
    assert_eq!(symbol('⩍'), "a closed intersection with serifs b");
    assert_eq!(symbol('¡'), "a inverted exclamation mark b");
    assert_eq!(symbol('\u{2aff}'), "a n-ary white vertical bar b");
    assert_eq!(symbol('\u{e000}'), "a symbol U+E000 b");
    assert_eq!(symbol('😀'), "a symbol U+1F600 b");
}

#[test]
fn an_empty_formula_has_no_words() {
    assert_eq!(words(&latex("")), "");
}

#[test]
fn empty_arguments_and_rows_are_audible() {
    for (source, expected) in [
        ("<msub><mi>x</mi><mrow/></msub>", "x sub blank"),
        ("<msup><mi>x</mi><mrow/></msup>", "x to the power blank"),
        (
            "<mfrac><mrow/><mrow/></mfrac>",
            "fraction with numerator blank and denominator blank end fraction",
        ),
        (
            "<mfenced><mtable><mtr/><mtr><mtd/></mtr></mtable></mfenced>",
            "2 by 1 matrix; row 1, blank; row 2, column 1: blank; end matrix",
        ),
        (
            "<mtable><mtr><mtd/></mtr></mtable>",
            "1 line; line 1: blank; end lines",
        ),
    ] {
        assert_eq!(words(&mathml(source)), expected, "{source}");
    }
}
