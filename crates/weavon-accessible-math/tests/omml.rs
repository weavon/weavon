//! Word formulas (OMML) to canonical MathML.

mod common;

use common::{content, latex, mathml, omml, words};
use weavon_accessible_math::lower;
use weavon_accessible_math::mathml::{Display, MathNode};

fn run(text: &str) -> String {
    format!("<m:r><m:t>{text}</m:t></m:r>")
}

fn upright(text: &str) -> String {
    format!("<m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>{text}</m:t></m:r>")
}

fn part(name: &str, text: &str) -> String {
    format!("<m:{name}>{}</m:{name}>", run(text))
}

#[test]
fn structures() {
    let e = |text| part("e", text);
    let sum = "<m:naryPr><m:chr m:val=\"∑\"/><m:limLoc m:val=\"undOvr\"/></m:naryPr>";
    let cases = [
        (
            format!("<m:f>{}{}</m:f>", part("num", "a"), part("den", "b")),
            r"\frac{a}{b}",
        ),
        (
            format!("<m:sSup>{}{}</m:sSup>", e("x"), part("sup", "2")),
            "x^2",
        ),
        (
            format!("<m:sSub>{}{}</m:sSub>", e("x"), part("sub", "i")),
            "x_i",
        ),
        (
            format!(
                "<m:sSubSup>{}{}{}</m:sSubSup>",
                e("x"),
                part("sub", "i"),
                part("sup", "2")
            ),
            "x_i^2",
        ),
        (
            format!(
                "<m:sPre>{}{}{}</m:sPre>",
                part("sub", "6"),
                part("sup", "14"),
                e("C")
            ),
            "{}_6^{14}C",
        ),
        (
            format!("<m:rad>{}{}</m:rad>", part("deg", "3"), e("x")),
            r"\sqrt[3]{x}",
        ),
        (
            format!(
                "<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/>{}</m:rad>",
                e("x")
            ),
            r"\sqrt{x}",
        ),
        (
            format!(
                "<m:nary>{sum}{}{}{}</m:nary>",
                part("sub", "i=1"),
                part("sup", "n"),
                e("i")
            ),
            r"\sum_{i=1}^n i",
        ),
        (
            format!(
                "<m:func><m:fName>{}</m:fName>{}</m:func>",
                upright("sin"),
                e("x")
            ),
            r"\sin x",
        ),
        (
            format!(
                "<m:func><m:fName><m:limLow><m:e>{}</m:e>{}</m:limLow></m:fName>{}</m:func>",
                upright("lim"),
                part("lim", "x→0"),
                e("x")
            ),
            r"\lim_{x\to0} x",
        ),
        (
            "<m:acc><m:accPr><m:chr m:val=\"̃\"/></m:accPr>".to_owned() + &e("x") + "</m:acc>",
            r"\tilde{x}",
        ),
        (
            "<m:bar><m:barPr><m:pos m:val=\"top\"/></m:barPr>".to_owned() + &e("x") + "</m:bar>",
            r"\bar{x}",
        ),
        (
            format!(
                "<m:m><m:mr>{}{}</m:mr><m:mr>{}{}</m:mr></m:m>",
                e("1"),
                e("0"),
                e("0"),
                e("1")
            ),
            r"\begin{matrix}1&0\\0&1\end{matrix}",
        ),
        (
            format!("<m:borderBox>{}</m:borderBox>", e("x")),
            r"\boxed{x}",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(
            content(&omml(&source)),
            content(&latex(expected)),
            "{source}"
        );
    }
}

/// Word leaves out a setting that has its default value.
#[test]
fn settings_have_the_defaults_of_the_standard() {
    let e = part("e", "x");
    let cases = [
        (format!("<m:d>{e}</m:d>"), "<mo>(</mo><mi>x</mi><mo>)</mo>"),
        (
            format!("<m:d>{e}{e}</m:d>"),
            "<mo>(</mo><mi>x</mi><mo>|</mo><mi>x</mi><mo>)</mo>",
        ),
        (
            format!("<m:d><m:dPr><m:begChr m:val=\"{{\"/><m:endChr m:val=\"\"/></m:dPr>{e}</m:d>"),
            "<mo>{</mo><mi>x</mi>",
        ),
        (format!("<m:nary>{e}</m:nary>"), "<mo>∫</mo><mi>x</mi>"),
        (
            format!("<m:acc>{e}</m:acc>"),
            "<mover><mi>x</mi><mo>^</mo></mover>",
        ),
        (
            format!("<m:groupChr>{e}</m:groupChr>"),
            "<munder><mi>x</mi><mo>⏟</mo></munder>",
        ),
        (
            format!("<m:bar>{e}</m:bar>"),
            "<munder><mi>x</mi><mo>¯</mo></munder>",
        ),
        // A phantom is hidden only when its setting says so.
        (format!("<m:phant>{e}</m:phant>"), "<mi>x</mi>"),
        (
            format!("<m:phant><m:phantPr><m:show m:val=\"0\"/></m:phantPr>{e}</m:phant><m:r/>"),
            "",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(omml(&source), mathml(expected), "{source}");
    }
}

#[test]
fn text_in_several_runs_is_one_number_or_one_name() {
    let cases = [
        (run("1") + &run("2.") + &run("5"), "<mn>12.5</mn>"),
        (upright("s") + &upright("in"), "<mi>sin</mi>"),
        (
            upright("e") + "<w:proofErr w:type=\"spellStart\"/>" + &upright("ff"),
            "<mi>eff</mi>",
        ),
        (run("ab"), "<mi>a</mi><mi>b</mi>"),
        (upright("dim") + &upright("ker"), "<mi>dim</mi><mi>ker</mi>"),
        (
            "<m:r><m:rPr><m:nor/></m:rPr><m:t>if x</m:t></m:r>".to_owned(),
            "<mtext>if x</mtext>",
        ),
        (
            "<m:r><m:rPr><m:scr m:val=\"double-struck\"/></m:rPr><m:t>R</m:t></m:r>".to_owned(),
            "<mi>ℝ</mi>",
        ),
        (
            "<m:r><m:rPr><m:sty m:val=\"b\"/></m:rPr><m:t>x</m:t></m:r>".to_owned(),
            "<mi>𝐱</mi>",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(omml(&source), mathml(expected), "{source}");
    }
}

/// Word writes a tracked change around a run, in a run, or in the control
/// properties of a structure.
#[test]
fn a_tracked_change_shows_the_new_formula() {
    let inserted = "<m:r><w:ins w:id=\"1\"><m:t>b</m:t></w:ins></m:r>";
    let deleted = "<m:r><w:del w:id=\"2\"><m:t>c</m:t></w:del></m:r>";
    let around = "<w:ins w:id=\"3\"><m:r><m:t>d</m:t></m:r></w:ins>\
                  <w:del w:id=\"4\"><m:r><m:t>e</m:t></m:r></w:del>";
    let structure = "<m:nary><m:naryPr><m:ctrlPr><w:del w:id=\"5\"/></m:ctrlPr></m:naryPr>\
                     <m:sub/><m:sup/><m:e/></m:nary>";
    let source = run("a") + inserted + deleted + around + structure;
    assert_eq!(content(&omml(&source)), "<mi>a</mi><mi>b</mi><mi>d</mi>");
}

/// The fraction bar is deleted, and only one of the two parts.
#[test]
fn a_part_survives_the_deletion_of_its_structure() {
    let source = format!(
        "<m:f><m:fPr><m:ctrlPr><w:del w:id=\"1\"/></m:ctrlPr></m:fPr>\
         <m:num><m:r><w:del w:id=\"2\"><m:t>a</m:t></w:del></m:r></m:num>{}</m:f>",
        part("den", "b")
    );
    assert_eq!(content(&omml(&source)), "<mi>b</mi>");
}

#[test]
fn an_equation_array_has_one_line_for_each_equation() {
    let source = format!(
        "<m:eqArr>{}{}</m:eqArr>",
        part("e", "a&amp;=b"),
        part("e", "c&amp;=d")
    );
    assert_eq!(
        words(&omml(&source)),
        "2 lines; line 1: a equals b; line 2: c equals d; end lines"
    );
}

#[test]
fn a_math_paragraph_is_a_displayed_formula() {
    let source = format!(
        "<m:oMathPara><m:oMathParaPr/><m:oMath>{}</m:oMath></m:oMathPara>",
        run("x")
    );
    let formula = lower::omml(&source).unwrap();
    let expected = MathNode::Math {
        display: Display::Block,
        body: vec![MathNode::mi("x")],
    };
    assert_eq!(formula, expected);
}

#[test]
fn an_unknown_part_is_an_error() {
    for source in [
        "<m:oMath><m:unknown/></m:oMath>",
        "<m:oMath><m:unknownPr/></m:oMath>",
        "<m:oMath><m:r><w:drawing/></m:r></m:oMath>",
        "<m:oMath><m:r><w:sym w:char=\"F061\"/></m:r></m:oMath>",
        "<m:oMath><m:r></m:oMath>",
        "<w:p/>",
        "",
    ] {
        assert!(lower::omml(source).is_err(), "{source}");
    }
}
