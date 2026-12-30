mod support;
use support::Metrics;
use weavon_drawingml::*;
fn shape(input: &str, f: &mut Fuel) -> Result<EvaluatedDrawing, DrawingError> {
    evaluate_shape_xml(input, (10000, 20000), &ThemePalette::default(), f)
}
fn chart(input: &str, f: &mut Fuel) -> Result<EvaluatedDrawing, DrawingError> {
    evaluate_chart_xml(
        input,
        (5000000, 3000000),
        &ThemePalette::default(),
        &mut Metrics,
        f,
    )
}
#[test]
fn caller_budgets_survive_every_exit() {
    let input = "<grpSp><sp><spPr><prstGeom prst='roundRect'/></spPr></sp></grpSp>";
    for (bytes, steps, depth, error) in [
        (0, 1000000, 64, BudgetError::BytesExhausted),
        (1000000, 1, 64, BudgetError::StepsExhausted),
        (1000000, 1000000, 2, BudgetError::DepthExceeded),
    ] {
        let mut f = Fuel::new(bytes, steps, depth);
        f.enter().unwrap();
        assert_eq!(shape(input, &mut f), Err(DrawingError::Budget(error)));
        assert_eq!(f.depth(), 1);
        f.leave().unwrap();
    }
    let mut full = default_fuel();
    let initial = (full.bytes_left(), full.steps_left());
    let expected = shape(input, &mut full).unwrap();
    assert_eq!(full.depth(), 0);
    let cost = (initial.0 - full.bytes_left(), initial.1 - full.steps_left());
    for i in 0..32 {
        let mut f = Fuel::new(cost.0 * i / 32, initial.1, 64);
        match shape(input, &mut f) {
            Ok(d) => assert_eq!(d, expected),
            Err(e) => assert_eq!(e, DrawingError::Budget(BudgetError::BytesExhausted)),
        }
        assert_eq!(f.depth(), 0);
        let mut f = Fuel::new(initial.0, cost.1 * i / 32, 64);
        assert!(matches!(
            shape(input, &mut f),
            Err(DrawingError::Budget(BudgetError::StepsExhausted))
        ));
        assert_eq!(f.depth(), 0);
    }
}
#[test]
fn guides_commands_and_depth_have_inclusive_limits() {
    for excess in [0, 1] {
        let guides = "<gd name='x' fmla='val 1'/>".repeat(2048 + excess);
        let xml = format!(
            "<custGeom><gdLst>{guides}</gdLst><pathLst><path><moveTo><pt x='x' y='0'/></moveTo></path></pathLst></custGeom>"
        );
        let mut f = default_fuel();
        let result = shape(&xml, &mut f);
        if excess == 0 {
            assert!(result.is_ok())
        } else {
            assert_eq!(result, Err(DrawingError::InvalidGeometry("guide limit")))
        }
        assert_eq!(f.depth(), 0);
        let ops = "<lnTo><pt x='1' y='2'/></lnTo>".repeat(16383 + excess);
        let xml = format!(
            "<custGeom><pathLst><path><moveTo><pt x='0' y='0'/></moveTo>{ops}</path></pathLst></custGeom>"
        );
        let result = shape(&xml, &mut f);
        if excess == 0 {
            assert_eq!(result.unwrap().paths[0].ops.len(), 16384)
        } else {
            assert_eq!(
                result,
                Err(DrawingError::InvalidGeometry("path command limit"))
            )
        }
        assert_eq!(f.depth(), 0);
        let xml = format!(
            "{}<prstGeom prst='rect'/>{}",
            "<grpSp>".repeat(32 + excess),
            "</grpSp>".repeat(32 + excess)
        );
        let result = shape(&xml, &mut f);
        if excess == 0 {
            assert!(result.is_ok())
        } else {
            assert_eq!(result, Err(DrawingError::NestingLimit))
        }
        assert_eq!(f.depth(), 0);
    }
}
#[test]
fn point_cap_covers_sparse_and_combined_series() {
    for n in [4096, 4097] {
        let points = "<pt><v>1</v></pt>".repeat(n);
        let xml = format!(
            "<plotArea><barChart><ser><val><numCache>{points}</numCache></val></ser></barChart></plotArea>"
        );
        let mut f = default_fuel();
        let d = chart(&xml, &mut f);
        if n == 4096 {
            assert_eq!(
                d.unwrap()
                    .chart_boxes
                    .iter()
                    .filter(|b| b.role == ChartBoxRole::DataMark)
                    .count(),
                4096
            )
        } else {
            assert_eq!(d, Err(DrawingError::InvalidChart("point limit")))
        }
        assert_eq!(f.depth(), 0);
    }
    for points in ["<pt idx='4096'/>", "<ptCount val='2049'/>"] {
        let s = format!("<ser><val>{points}</val></ser>");
        assert_eq!(
            chart(
                &format!("<plotArea><barChart>{s}{s}</barChart></plotArea>"),
                &mut default_fuel()
            ),
            Err(DrawingError::InvalidChart("point limit"))
        );
    }
}
#[test]
fn xml_errors_and_undefined_inputs() {
    for input in [
        "",
        "<sp>",
        "<a></b>",
        "<sp/> junk",
        "<!DOCTYPE a><a/>",
        "<a/> <a/>",
        "<a x='1' x='2'/>",
    ] {
        let mut f = default_fuel();
        assert!(matches!(shape(input, &mut f), Err(DrawingError::Xml(_))));
        assert_eq!(f.depth(), 0);
    }
    assert_eq!(
        shape("<prstGeom prst='missing'/>", &mut default_fuel()),
        Err(DrawingError::UnknownPreset("missing".into()))
    );
    assert_eq!(
        shape(
            "<custGeom><gdLst><gd name='a' fmla='val missing'/></gdLst></custGeom>",
            &mut default_fuel()
        ),
        Err(DrawingError::UndefinedGuide("missing".into()))
    );
}
#[test]
fn seeded_xml_mutations_balance_depth() {
    let mut seed = 93741491u64;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    let cases = [
        "<grpSp><sp><spPr><prstGeom prst='gear9'/></spPr></sp></grpSp>",
        "<custGeom><pathLst><path><arcTo wR='1' hR='2' stAng='0' swAng='cd2'/></path></pathLst></custGeom>",
        "<plotArea><lineChart><ser><val><numCache><pt idx='0'><v>2</v></pt></numCache></val></ser></lineChart></plotArea>",
        "<dataModel><ptLst><pt modelId='1'><t>Example</t></pt></ptLst></dataModel>",
    ];
    for i in 0..4096 {
        let mut bytes = cases[i % 4].as_bytes().to_vec();
        for _ in 0..1 + rand() % 5 {
            let n = rand() % bytes.len();
            bytes[n] = (rand() % 128) as u8
        }
        let s = std::str::from_utf8(&bytes).unwrap();
        let mut f = Fuel::new(1000000, 200000, 64);
        f.enter().unwrap();
        let _ = match i % 4 {
            2 => chart(s, &mut f),
            3 => evaluate_smartart(
                "data",
                s,
                "<layoutDef><alg type='cycle'/></layoutDef>",
                None,
                (10000, 10000),
                &ThemePalette::default(),
                &mut Metrics,
                &mut f,
            ),
            _ => shape(s, &mut f),
        };
        assert_eq!(f.depth(), 1);
    }
}
#[test]
fn huge_point_indices_fail_on_every_word_size() {
    for points in [
        "<ptCount val='18446744073709551616'/>",
        "<pt idx='4294967296'><v>1</v></pt>",
        "<pt idx='-1'/>",
    ] {
        let xml =
            format!("<plotArea><lineChart><ser><val>{points}</val></ser></lineChart></plotArea>");
        assert_eq!(
            chart(&xml, &mut default_fuel()),
            Err(DrawingError::InvalidChart("point limit"))
        );
    }
}
