use super::{MathError, to_mathml, to_omml};
use weavon_ast::MathType::{DisplayMath, InlineMath};

#[test]
fn unbraced_scripts_take_one_token() -> Result<(), MathError> {
    for (tex, body) in [
        (
            "x^23",
            "<mrow><msup><mi>x</mi><mn>2</mn></msup><mn>3</mn></mrow>",
        ),
        (
            "2^10",
            "<mrow><msup><mn>2</mn><mn>1</mn></msup><mn>0</mn></mrow>",
        ),
        (
            "a_110^1",
            "<mrow><msub><mi>a</mi><mn>1</mn></msub><msup><mn>10</mn><mn>1</mn></msup></mrow>",
        ),
        (
            "x_12",
            "<mrow><msub><mi>x</mi><mn>1</mn></msub><mn>2</mn></mrow>",
        ),
        ("x^{23}", "<msup><mi>x</mi><mn>23</mn></msup>"),
        (
            "10^12",
            "<mrow><msup><mn>10</mn><mn>1</mn></msup><mn>2</mn></mrow>",
        ),
        (
            "x^1.2",
            "<mrow><msup><mi>x</mi><mn>1</mn></msup><mn>.2</mn></mrow>",
        ),
        (
            "x^.23",
            "<mrow><msup><mi>x</mi><mi>.</mi></msup><mn>23</mn></mrow>",
        ),
        (
            "x^-12",
            "<mrow><msup><mi>x</mi><mo>−</mo></msup><mn>12</mn></mrow>",
        ),
        (
            "x^2'",
            "<mrow><msup><mi>x</mi><mn>2</mn></msup><mi>′</mi></mrow>",
        ),
        ("x_2'", "<msubsup><mi>x</mi><mn>2</mn><mo>′</mo></msubsup>"),
    ] {
        let mathml = to_mathml(InlineMath, tex, 128)?;
        assert!(
            mathml.contains(&format!("<semantics>{body}<annotation")),
            "{tex}: {mathml}"
        );
    }
    Ok(())
}

#[test]
fn upgreek_and_fint_match_pandoc() -> Result<(), MathError> {
    for (tex, body) in [
        (r"\upbeta", "<mi>β</mi>"),
        (r"\upgamma", "<mi>γ</mi>"),
        (r"\upGamma", r#"<mi mathvariant="normal">Γ</mi>"#),
        (r"\upepsilon", "<mi>ε</mi>"),
        (r"\upvarepsilon", "<mi>ϵ</mi>"),
        (
            r"\fint_0^1 f",
            "<mrow><msubsup><mo>⨏</mo><mn>0</mn><mn>1</mn></msubsup><mi>f</mi></mrow>",
        ),
        (
            r"\fint\limits_0^1 f",
            "<mrow><munderover><mo>⨏</mo><mn>0</mn><mn>1</mn></munderover><mi>f</mi></mrow>",
        ),
    ] {
        for kind in [InlineMath, DisplayMath] {
            let mathml = to_mathml(kind, tex, 128)?;
            assert!(
                mathml.contains(&format!("<semantics>{body}<annotation")),
                "{tex}: {mathml}"
            );
        }
    }
    assert!(to_mathml(InlineMath, r"\Upgamma", 128).is_err());
    Ok(())
}

#[test]
fn amsmath_spaces_match_mathml_and_office_math() -> Result<(), MathError> {
    for (name, width, office_text) in [
        ("thinspace", "0.167em", "\u{2009}"),
        ("negthinspace", "-0.167em", "\u{200b}"),
        ("medspace", "", "\u{205f}"),
        ("negmedspace", "-0.222em", "\u{200b}"),
        ("thickspace", "0.278em", "\u{2004}"),
        ("negthickspace", "-0.278em", "\u{200b}"),
    ] {
        let tex = format!("a\\{name} b");
        let (space, properties) = if name == "medspace" {
            (
                "<mi>\u{205f}</mi>".to_owned(),
                r#"<m:rPr><m:sty m:val="p" /></m:rPr>"#,
            )
        } else {
            (format!(r#"<mspace width="{width}"></mspace>"#), "")
        };
        let mathml = to_mathml(InlineMath, &tex, 128)?;
        assert!(
            mathml.contains(&format!("<mrow><mi>a</mi>{space}<mi>b</mi></mrow>")),
            "{tex}: {mathml}"
        );
        assert_eq!(
            to_omml(InlineMath, &tex, 128)?,
            format!(
                "<m:oMath><m:r><m:t>a</m:t></m:r><m:r>{properties}<m:t>{office_text}</m:t></m:r><m:r><m:t>b</m:t></m:r></m:oMath>"
            ),
            "{tex}"
        );
    }
    Ok(())
}

#[test]
fn a_command_reads_the_same_in_ascii_and_other_formulas() {
    for tex in [
        r"\alpha \, x_1 \over \beta Q",
        r"\displaystyle a \choose Q",
        r"\scriptstyle\textstyle Q",
        r"a \atop b \over Q",
        r"\left( a \middle| b \right) \lVert c \rVert Q",
        r"\begin{array}{l|r} \hline a & \rVert \\ b \cr c & d \end{array} Q",
        r"\sum\limits_i \label{x} \allowbreak \operatorname{ab} Q",
        r"\operatorname{a \displaystyle b} Q",
        r"\right) \end \text{a \(b\) c} Q",
        r"\unknown Q",
        r"\newcommand{\f}[1]{#1^2} \f{\frac{a}{b}} Q",
    ] {
        let read = |tex: &str| to_mathml(InlineMath, tex, 128).map_err(|error| error.detail(tex));
        let swap = |text: String| text.replace('Q', "é");
        assert_eq!(
            read(tex).map(swap).map_err(swap),
            read(&swap(tex.to_string())),
            "{tex}"
        );
    }
}

#[test]
fn siunitx_commands_match_pandoc_across_renderers() -> Result<(), MathError> {
    for (tex, body) in [
        (
            r"\SI{9.81}{\meter\per\second\squared}",
            r#"<mrow><mn>9.81</mn><mspace width="0.222em"></mspace><mrow><mtext mathvariant="normal">m</mtext><mtext mathvariant="normal">/</mtext><msup><mtext mathvariant="normal">s</mtext><mn>2</mn></msup></mrow></mrow>"#,
        ),
        (
            r"\qty{5}{\kilo\meter}",
            r#"<mrow><mn>5</mn><mspace width="0.222em"></mspace><mrow><mtext mathvariant="normal">k</mtext><mtext mathvariant="normal">m</mtext></mrow></mrow>"#,
        ),
        (
            r"\SI{5}[\$]{\meter}",
            r#"<mrow><mi>$</mi><mspace width="0.222em"></mspace><mn>5</mn><mspace width="0.222em"></mspace><mtext mathvariant="normal">m</mtext></mrow>"#,
        ),
        (
            r"\si{\newton\meter}",
            r#"<mrow><mtext mathvariant="normal">N</mtext><mtext mathvariant="normal">m</mtext></mrow>"#,
        ),
        (r"\unit{\joule}", r#"<mtext mathvariant="normal">J</mtext>"#),
        (
            r"\si{\square\meter}",
            r#"<msup><mtext mathvariant="normal">m</mtext><mn>2</mn></msup>"#,
        ),
        (
            r"\si{\meter\tothe{-2}}",
            r#"<msup><mtext mathvariant="normal">m</mtext><mrow><mi>−</mi><mn>2</mn></mrow></msup>"#,
        ),
        (
            r"\si{\raisetothe{4}\meter}",
            r#"<msup><mtext mathvariant="normal">m</mtext><mn>4</mn></msup>"#,
        ),
        (
            r"\ang{10;20;30}",
            r#"<mrow><mn>10</mn><mtext mathvariant="normal">°</mtext><mn>20</mn><mtext mathvariant="normal">′</mtext><mn>30</mn><mtext mathvariant="normal">″</mtext></mrow>"#,
        ),
        (
            r"\ang{10;;30}",
            r#"<mrow><mn>10</mn><mtext mathvariant="normal">°</mtext><mn>30</mn><mtext mathvariant="normal">″</mtext></mrow>"#,
        ),
        (
            r"\numrange{1}{10}",
            r#"<mrow><mn>1</mn><mtext mathvariant="normal">–</mtext><mn>10</mn></mrow>"#,
        ),
        (
            r"\SIrange{0}{100}{\celsius}",
            r#"<mrow><mn>0</mn><mspace width="0.222em"></mspace><mtext mathvariant="normal">°C</mtext><mtext mathvariant="normal">–</mtext><mn>100</mn><mspace width="0.222em"></mspace><mtext mathvariant="normal">°C</mtext></mrow>"#,
        ),
        (
            r"\qtyrange{1}{2}{\second}",
            r#"<mrow><mn>1</mn><mspace width="0.222em"></mspace><mtext mathvariant="normal">s</mtext><mtext mathvariant="normal">–</mtext><mn>2</mn><mspace width="0.222em"></mspace><mtext mathvariant="normal">s</mtext></mrow>"#,
        ),
        (
            r"\numlist{1;2;3}",
            r#"<mrow><mn>1</mn><mrow><mtext mathvariant="normal">, </mtext><mspace width="0.333em"></mspace></mrow><mn>2</mn><mrow><mtext mathvariant="normal">, &amp; </mtext><mspace width="0.333em"></mspace></mrow><mn>3</mn></mrow>"#,
        ),
        (r"\num{1.23(45)}", "<mn>1.23\u{a0}±\u{a0}.45</mn>"),
        (r"\num{1.234(5)}", "<mn>1.234\u{a0}±\u{a0}0.005</mn>"),
        (
            r"\si{\bohr}",
            r#"<msup><mtext mathvariant="italic">𝑎</mtext><mn>0</mn></msup>"#,
        ),
    ] {
        let mathml = to_mathml(InlineMath, tex, 128)?;
        assert!(
            mathml.contains(&format!("<semantics>{body}<annotation")),
            "{tex}: {mathml}"
        );
        assert!(
            super::to_inlines(InlineMath, tex, 128).is_ok(),
            "inlines {tex}"
        );
        assert!(to_omml(InlineMath, tex, 128).is_ok(), "omml {tex}");
        assert!(
            super::to_starmath(InlineMath, tex, 128).is_ok(),
            "starmath {tex}"
        );
        assert!(super::to_typst(InlineMath, tex, 128).is_ok(), "typst {tex}");
        assert!(
            super::layout_tex(tex, false, 128, &super::EstimatedMetrics).is_ok(),
            "layout {tex}"
        );
    }
    assert!(to_mathml(InlineMath, r"\si[a]{\meter}", 128).is_err());
    assert!(to_mathml(InlineMath, r"\unit[a]{\meter}", 128).is_err());
    Ok(())
}

#[test]
fn siunitx_unit_powers_optional_units_empty_list_fields_and_uncertainty_match_pandoc()
-> Result<(), crate::MathError> {
    use crate::to_starmath;

    for (tex, expected_starmath) in [
        (r"\si{\square m}", "▫m"),
        (r"\si{\square\alpha}", "▫%ialpha"),
        (r"\si{\square m^2}", "▫m^2"),
        (r"\si{\square{m}}", "▫m"),
        (r"\si{\square\meter\cubed}", "{\"m\"^3}^2"),
        (
            r"\si{\square\meter\cubed\per\second}",
            "{\"m\"^3}^2\"/\"\"s\"",
        ),
        (r"\si{\square\square\meter}", "{\"m\"^2}^2"),
        (r"\SI{2}", "2"),
        (r"\qty{1}", "1"),
        (r"\SI{3}x", "{3}x"),
        (r"\SI{3} + 4", "{3} + 4"),
        (r"\SI{3}[]", "3"),
        (r"\SI{3}[X]", "X 3"),
        (r"\SI{3}[]{}", "3 {}"),
        (r"\SI{3}[X][Y]{m}", "{X 3}[Y] m"),
        (r"\SI{1}[]{\meter}", "1 \"m\""),
        (r"\qty{5}[]{m}", "5 m"),
        (r"\SIrange{1}{2}", "1\"–\"2"),
        (r"\qtyrange{1}{2}", "1\"–\"2"),
        (r"\SIrange{3}[x]{4}", "x 3\"–\"4"),
        (r"\SIrange{3}{4}[y]", "3\"–\"y 4"),
        (r"\numlist{1;;3}", r#"1", "{}", & "3"#),
        (r"\numlist{1;2;}", r#"1", "2", & "{}"#),
        (r"\numlist{;1;2}", r#"{}", "1", & "2"#),
        (r"\numlist{;}", r#"{}", & "{}"#),
        (r"\num{3.(1)}", "3.\u{a0}±\u{a0}1"),
        (r"\num{1.(2)}", "1.\u{a0}±\u{a0}2"),
    ] {
        let got = to_starmath(InlineMath, tex, 128)?;
        assert_eq!(got, expected_starmath, "{tex}");
    }

    for rejected in [
        r"\si{m\squared}",
        r"\si{\meter\squared\squared}",
        r"\si{\meter\squared\cubed}",
        r"\si{\meter\cubed\tothe{4}}",
        r"\si{\cubic m}",
        r"\si{\cubic{m}}",
        r"\si{\raisetothe{3}m}",
        r"\si{\square{\meter}}",
        r"\SIrange{1}[]{2}[]{\second}",
        r"\SIrange{3}[]{4}{m}",
        r"\SIrange{3}{4}[]{m}",
        r"\qtyrange{3}[]{4}[]{m}",
    ] {
        assert!(
            to_mathml(InlineMath, rejected, 128).is_err(),
            "expected error for {rejected}"
        );
    }
    Ok(())
}
