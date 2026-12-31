use weavon_base::{
    BoundedVec, Fuel,
    hash::{Digest32, Sha256},
};
use weavon_flow::{SP_PER_PT, Sp, TextDirection};
use weavon_office_metrics::{Compat, LineBox, LineMetrics, TextStyle};
use weavon_word_layout::*;
pub const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
pub const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
pub const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
pub const PT: i64 = SP_PER_PT;
pub struct Metrics;
impl Shaper for Metrics {
    fn shape_segment(
        &mut self,
        text: &str,
        s: &TextStyle<'_>,
        _: TextDirection,
        _: Option<&str>,
        f: &mut Fuel,
    ) -> Result<BoundedVec<ShapedGlyph>, WordLayoutError> {
        let mut v = BoundedVec::new();
        for (i, ch) in text.char_indices() {
            f.step(1)?;
            let ratio = if ch == ' ' {
                0.3
            } else if ch as u32 >= 0x2e80 {
                1.
            } else if s.bold {
                0.7
            } else {
                0.6
            };
            v.push(
                ShapedGlyph {
                    glyph_id: ch as u16,
                    cluster_byte: i as u32,
                    x_advance_sp: Sp((s.size * ratio * PT as f64).round() as i64),
                    is_breakable_space: ch == ' ',
                    ..Default::default()
                },
                f,
            )?;
        }
        Ok(v)
    }
    fn line_box(
        &mut self,
        s: &TextStyle<'_>,
        c: &Compat,
        _: bool,
        f: &mut Fuel,
    ) -> Result<LineBox, WordLayoutError> {
        f.step(1)?;
        Ok(LineMetrics {
            units_per_em: 1000.try_into().unwrap(),
            ascent: 800,
            descent: 200,
            leading: 91,
        }
        .line_box(s.size, c))
    }
    fn font_metrics_digest(&self) -> Digest32 {
        Sha256::digest(b"controlled advances 600/700/1000, 800+200+91")
    }
}
pub struct Shapes;
impl DrawingMlPort for Shapes {
    fn measure_drawing(
        &mut self,
        _: &str,
        xml: &str,
        (w, h): (i64, i64),
        f: &mut Fuel,
    ) -> Result<DrawingMeasure, WordLayoutError> {
        f.step(xml.len())?;
        let mut polygon = BoundedVec::new();
        for pt in [(0, 0), (21600, 0), (0, 21600)] {
            polygon.push(pt, f)?;
        }
        Ok(DrawingMeasure {
            width_sp: Sp(w * PT / 12700),
            height_sp: Sp(h * PT / 12700),
            wrap_polygon_21600: polygon,
            paint_digest: Sha256::digest(xml.as_bytes()),
        })
    }
}
pub fn doc(body: &str, compat: &str, extras: &[(&str, &str)]) -> Vec<u8> {
    let content_types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let root = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let document = format!(
        r#"<w:document xmlns:w="{W}" xmlns:wp="{WP}" xmlns:m="{M}" xmlns:r="{R}" xmlns:a="{A}" xmlns:c="{C}"><w:body>{body}</w:body></w:document>"#
    );
    let settings =
        format!(r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#);
    let mut parts = vec![
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root.as_bytes()),
        ("word/document.xml", document.as_bytes()),
        ("word/settings.xml", settings.as_bytes()),
    ];
    parts.extend(extras.iter().map(|(k, v)| (*k, v.as_bytes())));
    weavon_opc_kernel::zip::write(parts, &mut weavon_office_io::session(&mut default_fuel()))
        .unwrap()
}
pub fn mode(n: u8) -> String {
    format!(r#"<w:compatSetting w:name="compatibilityMode" w:val="{n}"/>"#)
}
pub fn page(w: i64, h: i64) -> String {
    format!(
        r#"<w:sectPr><w:pgSz w:w="{}" w:h="{}"/><w:pgMar w:top="0" w:left="0" w:right="0" w:bottom="0"/></w:sectPr>"#,
        w * 20,
        h * 20
    )
}
pub fn p(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}
pub fn anchor(id: usize, wrap: &str, w: i64, h: i64, x: i64, y: i64) -> String {
    format!(
        r#"<w:r><w:drawing><wp:anchor allowOverlap="0"><wp:positionH relativeFrom="column"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>{}</wp:posOffset></wp:positionV><wp:extent cx="{}" cy="{}"/><wp:wrap{wrap}/><wp:docPr id="{id}" name="shape"/><a:graphic><a:graphicData uri="urn:shape"><a:prstGeom prst="triangle"><a:avLst/></a:prstGeom></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#,
        x * 12700,
        y * 12700,
        w * 12700,
        h * 12700
    )
}
pub fn table(float: bool, rows: usize, h: i64) -> String {
    let place = if float {
        r#"<w:tblpPr w:tblpX="0" w:tblpY="0" w:rightFromText="120"/>"#
    } else {
        ""
    };
    let mut xml = format!(
        r#"<w:tbl><w:tblPr>{place}<w:tblLayout w:type="fixed"/><w:tblInd w:w="0"/><w:tblW w:w="1800" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="1800"/></w:tblGrid>"#
    );
    for i in 0..rows {
        let header = if i == 0 { "<w:tblHeader/>" } else { "" };
        xml.push_str(&format!(r#"<w:tr><w:trPr>{header}<w:trHeight w:val="{}" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="1800" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#,h*20,p(&format!("row{i}"))));
    }
    xml.push_str("</w:tbl>");
    xml
}
/// A different geometry for each `i` below 20,000: 100 line heights of the last paragraph, 40
/// widths and 5 heights of the shape. The mode and the row height change with them.
pub fn stress(i: usize) -> Vec<u8> {
    let width = 90 + (i % 40) as i64;
    let shape = anchor(i + 1, "Square", width, 8 + (i / 40 % 5) as i64, 0, -12);
    let float = table(true, 2, 12 + (i % 21) as i64);
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>abcdefghij klmnopqrst</w:t></w:r></w:p><w:p>{shape}<w:r><w:t>anchor {i}</w:t></w:r></w:p>{float}<w:p><w:pPr><w:spacing w:line="{}" w:lineRule="exact"/></w:pPr><w:r><w:t>one two three four five six seven eight nine ten</w:t></w:r></w:p>{}"#,
        200 + i / 200 * 3,
        page(210, 90)
    );
    doc(&body, &mode([12, 14, 15][i % 3]), &[])
}
pub fn render(bytes: &[u8]) -> WordLayoutResult {
    layout_docx(
        bytes,
        &WordLayoutConfig::default(),
        &mut Metrics,
        &mut Shapes,
        &mut default_fuel(),
    )
    .unwrap()
}
pub fn run(body: &str, flags: &str) -> WordLayoutResult {
    render(&doc(body, flags, &[]))
}
pub fn string(r: &WordLayoutResult) -> String {
    r.atoms.iter().map(|a| a.text.as_str()).collect()
}

pub mod controls;
