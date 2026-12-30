pub mod common;
use common::*;
use weavon_base::Fuel;
use weavon_drawingml as dm;
use weavon_flow::Sp;
use weavon_word_layout::*;

struct Labels;
impl dm::LabelMeasurer for Labels {
    fn measure_text_emu(
        &mut self,
        text: &str,
        _: &str,
        size: i32,
        _: bool,
        _: bool,
        f: &mut Fuel,
    ) -> Result<(i64, i64), dm::DrawingError> {
        f.step(text.len() + 1)?;
        Ok((
            text.chars().count() as i64 * i64::from(size) * 50,
            i64::from(size) * 100,
        ))
    }
}
#[derive(Default)]
struct DrawingPort {
    vertices: usize,
    boxes: usize,
}
impl DrawingMlPort for DrawingPort {
    fn measure_drawing(
        &mut self,
        path: &str,
        xml: &str,
        extent: (i64, i64),
        f: &mut Fuel,
    ) -> Result<DrawingMeasure, WordLayoutError> {
        let theme = dm::ThemePalette::default();
        let scene = if path == "word/charts/chart1.xml" {
            let scene = dm::evaluate_chart_xml(xml, extent, &theme, &mut Labels, f).unwrap();
            self.boxes = scene.chart_boxes.len();
            scene
        } else {
            let start = xml.find("<a:prstGeom").unwrap();
            let end = xml.find("</a:prstGeom>").unwrap() + "</a:prstGeom>".len();
            let scene = dm::evaluate_shape_xml(&xml[start..end], extent, &theme, f).unwrap();
            self.vertices = scene.wrap_polygon_21600.len();
            assert!(
                scene
                    .wrap_polygon_21600
                    .iter()
                    .all(|&(x, y)| (0..=21600).contains(&x) && (0..=21600).contains(&y))
            );
            scene
        };
        Ok(DrawingMeasure {
            width_sp: Sp(extent.0 * PT / 12700),
            height_sp: Sp(extent.1 * PT / 12700),
            wrap_polygon_21600: scene.wrap_polygon_21600,
            paint_digest: scene.geometry_digest,
        })
    }
}
#[test]
fn tight_and_through_follow_shape_outline() {
    let mut port = DrawingPort::default();
    let mut positions = Vec::new();
    for wrap in ["Tight", "Through", "Square", "TopAndBottom"] {
        let bytes = doc(
            &format!(
                "<w:p>{}<w:r><w:t>body</w:t></w:r></w:p>",
                anchor(1, wrap, 120, 120, 0, 0)
            ),
            "",
            &[],
        );
        let r = layout_docx(
            &bytes,
            &WordLayoutConfig::default(),
            &mut Metrics,
            &mut port,
            &mut default_fuel(),
        )
        .unwrap();
        assert!(port.vertices >= 3);
        let l = &r.replay.lines[0];
        positions.push((l.x_left_sp, l.y_top_sp));
    }
    assert_eq!(positions[0], positions[1]);
    assert!(positions[0].0 < positions[2].0);
    assert!(positions[3].1 > positions[2].1);
}
#[test]
fn chart_relationship_resolves_to_a_measured_inline_object() {
    let rel = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="chartId" Target="charts/chart1.xml" Type="{R}/chart"/></Relationships>"#
    );
    let chart = format!(
        r#"<c:chartSpace xmlns:c="{C}"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:val><c:numRef><c:numCache><c:ptCount val="1"/><c:pt idx="0"><c:v>5</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#
    );
    let body = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="2540000" cy="1270000"/><a:graphic><a:graphicData><c:chart r:id="chartId"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let bytes = doc(
        body,
        "",
        &[
            ("word/_rels/document.xml.rels", &rel),
            ("word/charts/chart1.xml", &chart),
        ],
    );
    let mut port = DrawingPort::default();
    let r = layout_docx(
        &bytes,
        &WordLayoutConfig::default(),
        &mut Metrics,
        &mut port,
        &mut default_fuel(),
    )
    .unwrap();
    assert!(port.boxes >= 3);
    assert_eq!(r.atoms[0].kind, AtomKind::Drawing);
    assert_eq!(r.atoms[0].bbox.width, Sp(200 * PT));
}
