#[path = "mod.rs"]
mod support;
use support::Metrics;
use weavon_base::hash::{Digest32, Sha256};
use weavon_drawingml::*;

pub fn run() -> Vec<Digest32> {
    let mut digests = Vec::with_capacity(230);
    let size = (6858000, 4572000);
    let theme = ThemePalette::default();
    let mut add = |d: EvaluatedDrawing| {
        assert!(!d.paths.is_empty());
        digests.push(d.geometry_digest);
    };
    for name in presets::names() {
        let xml = format!("<a:prstGeom prst='{name}'/>");
        add(evaluate_shape_xml(&xml, size, &theme, &mut default_fuel()).unwrap());
    }
    for k in 1..=25 {
        let xml = format!(
            "<spPr><xfrm rot='{}'/><custGeom><gdLst><gd name='a' fmla='at2 13 {k}'/><gd name='x' fmla='cat2 wd2 13 {k}'/><gd name='y' fmla='sat2 hd2 13 {k}'/></gdLst><pathLst><path><moveTo><pt x='x' y='y'/></moveTo><arcTo wR='wd4' hR='hd4' stAng='a' swAng='{}'/><close/></path></pathLst></custGeom><solidFill><schemeClr val='accent3'><tint val='{}'/></schemeClr></solidFill></spPr>",
            k * 127000,
            700000 * k,
            3000 * k
        );
        add(evaluate_shape_xml(&xml, size, &theme, &mut default_fuel()).unwrap());
    }
    let series = "<ser><tx><v>Label</v></tx><val><numCache><pt idx='0'><v>2</v></pt><pt idx='1'><v>8</v></pt><pt idx='2'><v>5</v></pt></numCache></val></ser>";
    for (kind, extra) in [
        ("barChart", "<barDir val='col'/>"),
        ("barChart", "<barDir val='bar'/>"),
        ("barChart", "<grouping val='stacked'/>"),
        ("barChart", "<grouping val='percentStacked'/>"),
        ("areaChart", ""),
        ("lineChart", ""),
        ("scatterChart", ""),
        ("bubbleChart", ""),
        ("pieChart", ""),
        ("doughnutChart", "<holeSize val='35'/>"),
    ] {
        let data = if matches!(kind, "scatterChart" | "bubbleChart") {
            series.replace("<val>","<xVal><numLit><pt><v>1</v></pt><pt><v>10</v></pt><pt><v>100</v></pt></numLit></xVal><yVal>").replace("</val>","</yVal>")
        } else {
            series.to_owned()
        };
        let axes = if matches!(kind, "scatterChart" | "bubbleChart") {
            "<valAx><axId val='x'/><scaling><logBase val='10'/></scaling></valAx><valAx><axId val='y'/></valAx>"
        } else {
            ""
        };
        let chart = format!(
            "<chartSpace><chart><legend><legendPos val='b'/></legend><plotArea><{kind}>{extra}{data}{data}</{kind}>{axes}</plotArea></chart></chartSpace>"
        );
        let d =
            evaluate_chart_xml(&chart, size, &theme, &mut Metrics, &mut default_fuel()).unwrap();
        assert!(
            d.chart_boxes
                .iter()
                .any(|b| b.role == ChartBoxRole::DataMark)
        );
        add(d)
    }
    let data = "<dataModel><ptLst><pt modelId='a'><t>North</t></pt><pt modelId='b'><t>South</t></pt><pt modelId='c'><t>West</t></pt></ptLst><cxnLst><cxn srcId='a' destId='b'/><cxn srcId='a' destId='c'/></cxnLst></dataModel>";
    for alg in [
        "lin",
        "snake",
        "hierChild",
        "hierRoot",
        "cycle",
        "pyra",
        "conn",
        "composite",
    ] {
        let layout = format!(
            "<layoutDef><layoutNode><alg type='{alg}'/><shape type='roundRect'/></layoutNode></layoutDef>"
        );
        let d = evaluate_smartart(
            "data",
            data,
            &layout,
            None,
            size,
            &theme,
            &mut Metrics,
            &mut default_fuel(),
        )
        .unwrap();
        assert_eq!(d.labels.len(), 3);
        add(d);
    }
    assert_eq!(digests.len(), 230);
    digests
}
pub fn verify(digests: &[Digest32]) -> Digest32 {
    let mut hash = Sha256::new();
    let mut pins = include_str!("../geometry.sha256").lines();
    for (i, digest) in digests.iter().enumerate() {
        let pin = pins.next().unwrap();
        assert_eq!(Digest32::from_hex(pin).unwrap(), *digest, "case {i}");
        hash.update(digest.as_bytes());
    }
    assert!(pins.next().is_none());
    hash.finalize()
}
