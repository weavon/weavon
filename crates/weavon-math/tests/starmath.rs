//! Tests for the OpenDocument annotation and the shared TeX parser.

use weavon_ast::MathType;
use weavon_math::{MathMlFlavor, to_mathml_flavor, to_starmath};

#[test]
fn matches_starmath_annotations_in_both_modes() {
    let mut differences = Vec::new();
    // The first line names the oracle of the annotations.
    for line in include_str!("starmath.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let mut fields = line.splitn(3, '\t');
        let mode = fields.next().unwrap();
        let tex = fields.next().unwrap();
        let star = fields.next().unwrap();
        let kind = if mode == "D" {
            MathType::DisplayMath
        } else {
            MathType::InlineMath
        };
        let actual = to_mathml_flavor(kind, tex, 128, MathMlFlavor::Odt);
        if tex == "%" {
            assert!(actual.unwrap().contains(">\n%% TeX: %</annotation>"));
        } else if star.is_empty() {
            if actual
                .as_deref()
                .is_ok_and(|xml| xml.contains("<annotation"))
            {
                differences.push(format!("{mode} {tex}: expected no annotation"));
            }
        } else if !actual.as_deref().is_ok_and(|xml| {
            xml.contains(&format!(
                "<annotation encoding=\"StarMath 5.0\">{star}\n%% TeX: "
            ))
        }) {
            differences.push(format!(
                "{mode} {tex}: expected {star:?}, got {:?}",
                to_starmath(kind, tex, 128)
            ));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn attaches_following_scripts_to_a_pair_with_an_empty_base() {
    let xml = weavon_math::to_mathml(MathType::InlineMath, "x'^a_b^c_d", 128).unwrap();
    assert!(xml.contains(concat!(
        "<msup><mi>x</mi><mo>′</mo></msup>",
        "<msubsup><msubsup><mi></mi><mi>b</mi><mi>a</mi></msubsup><mi>d</mi><mi>c</mi></msubsup>",
    )));
    let xml = weavon_math::to_mathml(MathType::InlineMath, "x^a_b^c", 128).unwrap();
    assert!(xml.contains(
        "<msubsup><mi>x</mi><mi>b</mi><mi>a</mi></msubsup><msup><mi></mi><mi>c</mi></msup>"
    ));
}

#[test]
fn accent_operands_keep_the_annotation() {
    // Each expected value is the StarMath annotation of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
    for (tex, star) in [
        (r"\acute{\sqrt{x}}", r"\acute{\sqrt{x}}"),
        (r"\acute{\sqrt[3]{x}}", r"\acute{\sqrt[3]{x}}"),
        (r"\acute{x}^{\sqrt{2}}", r"{\acute{x}}^{\sqrt{2}}"),
        (r"\acute{\frac{\sqrt{a}}{b}}", r"\acute{\frac{\sqrt{a}}{b}}"),
        (r"\cancel{\sqrt{x}}", r"\cancel{\sqrt{x}}"),
        (r"\overset{\sqrt{a}}{b}", r"\overset{\sqrt{a}}{b}"),
        (r"\binom{\sqrt{a}}{b}", "left ( binom{sqrt {a}}{b} right )"),
        (r"\binom{x^2}{b}", "left ( binom{x^2}{b} right )"),
        (
            r"\binom{\frac{a}{b}}{c}",
            "left ( binom{size*0.7 {a over b}}{c} right )",
        ),
        (r"\binom{\hat{a}}{c}", "left ( binom{hat a}{c} right )"),
    ] {
        let xml = to_mathml_flavor(MathType::InlineMath, tex, 128, MathMlFlavor::Odt).unwrap();
        assert!(
            xml.contains(&format!(
                "<annotation encoding=\"StarMath 5.0\">{star}\n%% TeX: "
            )),
            "{tex}: {xml}"
        );
    }
    // An operand that the TeX fragment cannot write falls back to StarMath:
    // the formula keeps its annotation.
    for tex in [
        r"\acute{\left(x\right)}",
        r"\grave{\hat{x}}",
        r"\cancel{\mathbf{x}}",
    ] {
        let xml = to_mathml_flavor(MathType::InlineMath, tex, 128, MathMlFlavor::Odt).unwrap();
        assert!(
            xml.contains("<annotation encoding=\"StarMath 5.0\">"),
            "{tex}: {xml}"
        );
    }
    let multiline = to_mathml_flavor(
        MathType::DisplayMath,
        "\na + b\n= c\n",
        128,
        MathMlFlavor::Odt,
    )
    .unwrap();
    assert!(
        multiline.contains(
            "<annotation encoding=\"StarMath 5.0\">a + b = c\n%% TeX: \n%% a + b\n%% = c</annotation>"
        ),
        "{multiline}"
    );
}
