pub mod common;
#[path = "../../weavon-office-metrics/tests/common/mod.rs"]
mod fonts;
use common::*;
use weavon_base::{BudgetError, Fuel};
use weavon_flow::Sp;
use weavon_word_layout::{omml::*, *};

const X: &str = "<m:r><m:t>x</m:t></m:r>";
fn equation(content: &str) -> String {
    format!(r#"<m:oMath xmlns:m="{M}">{content}</m:oMath>"#)
}
fn geometry(content: &str) -> MathBox {
    measure(
        &equation(content),
        Sp(12 * PT),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap()
}
#[test]
fn family_geometry() {
    let run = geometry(X);
    assert_eq!(run.axis_sp, Sp(3 * PT));
    let base = format!("<m:e>{X}</m:e>");
    let sub = format!("<m:sub>{X}</m:sub>");
    let sup = format!("<m:sup>{X}</m:sup>");
    let limit = format!("<m:lim>{X}</m:lim>");
    let row = format!("<m:mr>{base}{base}</m:mr>");
    for (name, body, wider, taller, deeper) in [
        (
            "f",
            format!("<m:num>{X}</m:num><m:den>{X}</m:den>"),
            true,
            true,
            true,
        ),
        (
            "rad",
            format!("<m:deg>{X}</m:deg>{base}"),
            true,
            true,
            false,
        ),
        ("sSup", format!("{base}{sup}"), true, true, false),
        ("sSub", format!("{base}{sub}"), true, false, true),
        ("sSubSup", format!("{base}{sub}{sup}"), true, true, true),
        ("sPre", format!("{sub}{sup}{base}"), true, true, true),
        ("nary", format!("{sub}{sup}{base}"), true, true, true),
        ("d", base.clone(), true, false, true),
        ("m", format!("{row}{row}"), true, true, true),
        ("acc", base.clone(), false, true, false),
        ("bar", base.clone(), false, true, false),
        ("box", base.clone(), false, false, false),
        ("eqArr", format!("{base}{base}"), false, true, true),
        (
            "func",
            format!("<m:fName>{X}</m:fName>{base}"),
            true,
            false,
            false,
        ),
        ("limLow", format!("{base}{limit}"), false, false, true),
        ("limUpp", format!("{base}{limit}"), false, true, false),
    ] {
        let g = geometry(&format!("<m:{name}>{body}</m:{name}>"));
        assert_eq!(
            (
                g.width_sp > run.width_sp,
                g.ascent_sp > run.ascent_sp,
                g.descent_sp > run.descent_sp
            ),
            (wider, taller, deeper),
            "{name}: {g:?} {run:?}"
        );
    }
}
#[test]
fn inline_and_display() {
    let frac = format!("<m:f><m:num>{X}</m:num><m:den>{X}</m:den></m:f>");
    let result = run(
        &format!(
            "<w:p><w:r><w:t>lead</w:t></w:r><m:oMath>{frac}</m:oMath></w:p><w:p><m:oMathPara><m:oMath>{frac}</m:oMath></m:oMathPara></w:p>"
        ),
        "",
    );
    let atoms: Vec<_> = result
        .atoms
        .iter()
        .filter(|a| a.kind == AtomKind::Math)
        .collect();
    assert_eq!(atoms.len(), 2);
    assert_eq!(atoms[0].text, "xx");
    assert!(atoms[1].bbox.x > atoms[0].bbox.x);
    assert!(atoms[0].bbox.height.0 > 16 * PT);
}
#[test]
fn recursion_charges_each_cell_once_and_unwinds() {
    let tree = |n: usize| {
        equation(&format!(
            "{}{X}{}",
            "<m:m><m:mr><m:e>".repeat(n),
            "</m:e></m:mr></m:m>".repeat(n)
        ))
    };
    let mut f = Fuel::new(8 << 20, 1_000_000, 128);
    assert!(measure(&tree(18), Sp(12 * PT), &mut Metrics, &mut f).is_ok());
    assert_eq!(f.depth(), 0);
    assert!(matches!(
        measure(&tree(22), Sp(12 * PT), &mut Metrics, &mut f),
        Err(WordLayoutError::Budget(BudgetError::DepthExceeded))
    ));
    assert_eq!(f.depth(), 0);
}
#[test]
fn reads_math_value_records_in_design_units() {
    let mut tables = fonts::arial().tables();
    let mut math = vec![0u8; 256];
    for (offset, value) in [
        (0, 1u16),
        (4, 10),
        (10, 63),
        (16, 1700),
        (22, 480),
        (18 + 34 * 4, 80),
        (18 + 45 * 4, 100),
    ] {
        math[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
    }
    tables.push((*b"MATH", math));
    let data = fonts::assemble([0, 1, 0, 0], &tables, 0);
    let face = weavon_office_metrics::FontMetrics::parse(&data, 0).unwrap();
    let c = MathConstants::from_face(&face, Sp(2048)).unwrap();
    assert_eq!(
        (
            c.axis,
            c.rule,
            c.radical_gap,
            c.display_min,
            c.script_percent
        ),
        (480, 80, 100, 1700, 63)
    );
}
