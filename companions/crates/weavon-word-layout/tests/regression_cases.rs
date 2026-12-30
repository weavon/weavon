//! Regression tests for the Pass 1 audit of `weavon-word-layout`.
//! Copy this file to `weavon-word-layout/tests/`. It needs no other file.
use weavon_base::{
    BoundedVec, Fuel,
    hash::{Digest32, Sha256},
};
use weavon_flow::{SP_PER_PT as PT, Sp, TextDirection};
use weavon_office_metrics::{Compat, LineBox, LineMetrics, TextStyle};
use weavon_word_layout::*;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
const DRAW: &str = "http://schemas.openxmlformats.org/drawingml/2006";
const FIXED: &str = r#"<w:tblLayout w:type="fixed"/>"#;
type Out = Result<WordLayoutResult, WordLayoutError>;

/// Each glyph is half an em wide and a CJK glyph is one em wide. At the
/// default 11 pt a glyph is 5.5 pt wide and a line is 13.2 pt high.
struct Mono(Option<&'static str>);
impl Shaper for Mono {
    fn shape_segment(
        &mut self,
        text: &str,
        s: &TextStyle<'_>,
        _: TextDirection,
        _: Option<&str>,
        f: &mut Fuel,
    ) -> Result<BoundedVec<ShapedGlyph>, WordLayoutError> {
        if self.0 == Some(s.family) {
            return Err(WordLayoutError::MissingRequiredFont(s.family.into()));
        }
        let mut out = BoundedVec::new();
        for (i, ch) in text.char_indices() {
            let em = if ch as u32 >= 0x2e80 { 1.0 } else { 0.5 };
            out.push(
                ShapedGlyph {
                    glyph_id: ch as u16,
                    cluster_byte: i as u32,
                    x_advance_sp: Sp((s.size * em * PT as f64) as i64),
                    is_breakable_space: ch == ' ',
                    ..Default::default()
                },
                f,
            )?;
        }
        Ok(out)
    }
    fn line_box(
        &mut self,
        s: &TextStyle<'_>,
        c: &Compat,
        _: bool,
        _: &mut Fuel,
    ) -> Result<LineBox, WordLayoutError> {
        if self.0 == Some(s.family) {
            return Err(WordLayoutError::MissingRequiredFont(s.family.into()));
        }
        Ok(LineMetrics {
            units_per_em: 1000.try_into().unwrap(),
            ascent: 1000,
            descent: 200,
            leading: 0,
        }
        .line_box(s.size, c))
    }
    fn font_metrics_digest(&self) -> Digest32 {
        Sha256::digest(b"mono")
    }
}
struct Port;
impl DrawingMlPort for Port {
    fn measure_drawing(
        &mut self,
        _: &str,
        xml: &str,
        (w, h): (i64, i64),
        _: &mut Fuel,
    ) -> Result<DrawingMeasure, WordLayoutError> {
        Ok(DrawingMeasure {
            width_sp: Sp(w * PT / 12700),
            height_sp: Sp(h * PT / 12700),
            wrap_polygon_21600: BoundedVec::new(),
            paint_digest: Sha256::digest(xml.as_bytes()),
        })
    }
}
fn zip(files: &[(&str, String)]) -> Vec<u8> {
    weavon_opc_kernel::zip::write(
        files.iter().map(|(n, d)| (*n, d.as_bytes())),
        &mut weavon_office_io::session(&mut Fuel::new(1 << 30, 1 << 30, 96)),
    )
    .unwrap()
}
fn types(main: &str) -> String {
    format!(
        r#"<Types xmlns="{PKG}/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/{main}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#
    )
}
fn rels(items: &str) -> String {
    format!(r#"<Relationships xmlns="{PKG}/relationships">{items}</Relationships>"#)
}
fn rel(id: &str, kind: &str, target: &str) -> String {
    format!(r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#)
}
fn part(root: &str, inner: &str) -> String {
    format!(
        r#"<w:{root} xmlns:w="{W}" xmlns:m="{M}" xmlns:r="{R}" xmlns:wp="{DRAW}/wordprocessingDrawing" xmlns:a="{DRAW}/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">{inner}</w:{root}>"#
    )
}
/// `parts` holds `(relationship type, file name, xml)`. The file stem is the relationship id.
fn docx(body: &str, flags: &str, parts: &[(&str, &str, String)]) -> Vec<u8> {
    let links: String = parts
        .iter()
        .map(|(kind, file, _)| rel(file.trim_end_matches(".xml"), kind, file))
        .collect();
    let names: Vec<String> = parts
        .iter()
        .map(|(_, file, _)| format!("word/{file}"))
        .collect();
    let compat = format!(
        r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/>{flags}</w:compat>"#
    );
    let mut files = vec![
        ("[Content_Types].xml", types("word/document.xml")),
        (
            "_rels/.rels",
            rels(&rel("rId1", "officeDocument", "word/document.xml")),
        ),
        (
            "word/document.xml",
            part("document", &format!("<w:body>{body}</w:body>")),
        ),
        ("word/_rels/document.xml.rels", rels(&links)),
        ("word/settings.xml", part("settings", &compat)),
    ];
    files.extend(
        names
            .iter()
            .zip(parts)
            .map(|(n, (_, _, xml))| (n.as_str(), xml.clone())),
    );
    zip(&files)
}
fn run(bytes: &[u8], config: WordLayoutConfig, shaper: &mut Mono, fuel: &mut Fuel) -> Out {
    layout_docx(bytes, &config, shaper, &mut Port, fuel)
}
fn lay(body: &str, flags: &str, parts: &[(&str, &str, String)]) -> WordLayoutResult {
    run(
        &docx(body, flags, parts),
        WordLayoutConfig::default(),
        &mut Mono(None),
        &mut default_fuel(),
    )
    .unwrap()
}
fn plain(body: &str) -> WordLayoutResult {
    lay(body, "", &[])
}

/// A page in points without margins.
fn page(w: i64, h: i64, more: &str) -> String {
    format!(
        r#"<w:sectPr>{more}<w:pgSz w:w="{}" w:h="{}"/><w:pgMar w:top="0" w:bottom="0" w:left="0" w:right="0" w:header="0" w:footer="0"/></w:sectPr>"#,
        w * 20,
        h * 20
    )
}
fn r(t: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#)
}
fn p(t: &str) -> String {
    format!("<w:p>{}</w:p>", r(t))
}
fn pp(props: &str, t: &str) -> String {
    format!("<w:p><w:pPr>{props}</w:pPr>{}</w:p>", r(t))
}
fn tab(props: &str, a: &str, b: &str) -> String {
    format!(
        "<w:p><w:pPr>{props}</w:pPr>{}<w:r><w:tab/></w:r>{}</w:p>",
        r(a),
        r(b)
    )
}
fn chr(kind: &str) -> String {
    format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#)
}
fn code(t: &str) -> String {
    format!("<w:r><w:instrText>{t}</w:instrText></w:r>")
}
fn simple(instr: &str, cached: &str) -> String {
    format!(
        r#"<w:fldSimple w:instr="{instr}">{}</w:fldSimple>"#,
        r(cached)
    )
}
fn note(id: u32) -> String {
    format!(r#"<w:r><w:footnoteReference w:id="{id}"/></w:r>"#)
}
fn notes(items: &[(u32, String)]) -> [(&'static str, &'static str, String); 1] {
    [(
        "footnotes",
        "footnotes.xml",
        part(
            "footnotes",
            &items
                .iter()
                .map(|(id, x)| format!(r#"<w:footnote w:id="{id}">{x}</w:footnote>"#))
                .collect::<String>(),
        ),
    )]
}
fn styles(xml: &str) -> [(&'static str, &'static str, String); 1] {
    [("styles", "styles.xml", part("styles", xml))]
}
fn tc(props: &str, inner: &str) -> String {
    format!("<w:tc><w:tcPr>{props}</w:tcPr>{inner}</w:tc>")
}
fn tr(cells: &str) -> String {
    format!("<w:tr>{cells}</w:tr>")
}
fn tbl(props: &str, grid: &[i64], rows: &str) -> String {
    format!(
        "<w:tbl><w:tblPr>{props}</w:tblPr><w:tblGrid>{}</w:tblGrid>{rows}</w:tbl>",
        grid.iter()
            .map(|w| format!(r#"<w:gridCol w:w="{w}"/>"#))
            .collect::<String>()
    )
}
fn picture(kind: &str, attrs: &str, wrap: &str, w: i64, h: i64) -> String {
    format!(
        r#"<w:r><w:drawing><wp:{kind} {attrs}><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="{}" cy="{}"/><wp:wrap{wrap}/><wp:docPr id="1" name="s"/><a:graphic/></wp:{kind}></w:drawing></w:r>"#,
        w * 12700,
        h * 12700
    )
}
fn text(x: &WordLayoutResult) -> String {
    x.atoms.iter().map(|a| a.text.as_str()).collect()
}
/// Characters of one page in visual order, without spaces and bidi controls.
fn visual(x: &WordLayoutResult) -> String {
    let mut v: Vec<_> = x
        .atoms
        .iter()
        .map(|a| (a.bbox.x.0, a.text.clone()))
        .collect();
    v.sort();
    v.into_iter()
        .flat_map(|a| a.1.chars().collect::<Vec<_>>())
        .filter(|c| !c.is_whitespace() && !matches!(*c as u32, 0x202a..=0x202e | 0x2066..=0x2069))
        .collect()
}
/// `(page, left, top, right, bottom)` in points of the text that starts with `t` in a single paragraph, note or cell.
fn at(x: &WordLayoutResult, t: &str) -> (u64, f64, f64, f64, f64) {
    for i in 0..x.atoms.len() {
        let (mut s, mut last) = (String::new(), &x.atoms[i]);
        for a in x.atoms[i..].iter().take_while(|a| {
            a.page == x.atoms[i].page && a.block == x.atoms[i].block && a.kind == x.atoms[i].kind
        }) {
            s += &a.text;
            last = a;
            if s.len() >= t.len() {
                break;
            }
        }
        if !t.is_empty() && s.starts_with(t) {
            let (b, e) = (x.atoms[i].bbox_pt(), last.bbox_pt());
            return (x.atoms[i].page, b[0], b[1], e[2], e[3]);
        }
    }
    panic!("no atom shows {t:?} in {:?}", text(x))
}
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.15
}
fn line_ends(x: &WordLayoutResult) -> Vec<usize> {
    x.replay.lines.iter().map(|l| l.end_item_index).collect()
}

mod control {
    use super::*;
    #[test]
    fn helpers_read_a_plain_document() {
        let x = plain(&format!("{}{}{}", p("ab"), p("cd"), page(100, 100, "")));
        assert_eq!(text(&x), "abcd");
        let (pg, l, t, rt, b) = at(&x, "cd");
        assert!(pg == 1 && near(l, 0.0) && near(t, 13.2) && near(rt, 11.0) && near(b, 26.4));
    }
    #[test]
    fn tall_text_moves_to_the_next_page() {
        assert_eq!(
            at(
                &plain(&format!("{}{}", p("a").repeat(5), page(100, 53, ""))),
                "a"
            )
            .0,
            1
        );
        assert_eq!(
            plain(&format!("{}{}", p("a").repeat(5), page(100, 53, "")))
                .replay
                .pages
                .len(),
            2
        );
    }
}

mod f01_text_loss {
    use super::*;
    fn shows(body: &str, want: &str) {
        let x = plain(&format!("{body}{}", page(400, 200, "")));
        assert!(
            text(&x).contains(want),
            "{want:?} is missing. The atoms show {:?}",
            text(&x)
        );
    }
    #[test]
    fn nested_table() {
        shows(
            &tbl(
                FIXED,
                &[3000],
                &tr(&tc(
                    "",
                    &format!(
                        "{}{}<w:p/>",
                        p("outer"),
                        tbl(FIXED, &[1000], &tr(&tc("", &p("INNER"))))
                    ),
                )),
            ),
            "INNER",
        );
    }
    #[test]
    fn row_in_a_content_control() {
        shows(
            &tbl(
                FIXED,
                &[3000],
                &format!(
                    "<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>",
                    tr(&tc("", &p("ROW")))
                ),
            ),
            "ROW",
        );
    }
    #[test]
    fn cell_paragraph_in_a_content_control() {
        shows(
            &tbl(
                FIXED,
                &[3000],
                &tr(&tc(
                    "",
                    &format!(
                        "<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt><w:p/>",
                        p("CELL")
                    ),
                )),
            ),
            "CELL",
        );
    }
    #[test]
    fn equation_in_a_cell() {
        shows(
            &tbl(
                FIXED,
                &[3000],
                &tr(&tc(
                    "",
                    "<w:p><m:oMath><m:r><m:t>EQ</m:t></m:r></m:oMath></w:p>",
                )),
            ),
            "EQ",
        );
    }
    #[test]
    fn toc_entry_with_a_nested_field() {
        shows(
            &format!(
                "<w:p>{}{}{}{}{}{}{}{}{}{}</w:p>",
                chr("begin"),
                code("TOC \\o"),
                chr("separate"),
                r("Introduction"),
                chr("begin"),
                code("PAGEREF _T1"),
                chr("separate"),
                r("3"),
                chr("end"),
                chr("end")
            ),
            "Introduction",
        );
    }
    #[test]
    fn field_result_over_two_paragraphs() {
        shows(
            &format!(
                "<w:p>{}{}{}{}</w:p><w:p>{}{}</w:p>",
                chr("begin"),
                code("ADDIN BIBL"),
                chr("separate"),
                r("First entry"),
                r("Second entry"),
                chr("end")
            ),
            "First entry",
        );
    }
    #[test]
    fn direction_containers() {
        shows(
            &format!(
                r#"<w:p><w:dir w:val="ltr">{}</w:dir><w:bdo w:val="ltr">{}</w:bdo></w:p>"#,
                r("DIR"),
                r("BDO")
            ),
            "DIRBDO",
        );
    }
    #[test]
    fn ruby_base() {
        shows(
            &format!(
                "<w:p><w:r><w:ruby><w:rt>{}</w:rt><w:rubyBase>{}</w:rubyBase></w:ruby></w:r></w:p>",
                r("rt"),
                r("BASE")
            ),
            "BASE",
        );
    }
    #[test]
    fn no_break_hyphen() {
        shows(
            "<w:p><w:r><w:t>a</w:t><w:noBreakHyphen/><w:t>b</w:t></w:r></w:p>",
            "a\u{2011}b",
        );
    }
    #[test]
    fn text_after_a_comment_node() {
        shows(
            "<w:p><w:r><w:t>Hello <!-- c -->world</w:t></w:r></w:p>",
            "Hello world",
        );
    }
}

#[test]
fn f02_docdefaults_walk_is_charged() {
    let steps = |children: usize, paragraphs: usize| {
        let st = styles(&format!(
            "<w:docDefaults><w:rPrDefault><w:rPr>{}</w:rPr></w:rPrDefault></w:docDefaults>",
            "<w:x/>".repeat(children)
        ));
        let bytes = docx(
            &tbl("", &[], &tr(&tc("", &"<w:p/>".repeat(paragraphs)))),
            "",
            &st,
        );
        let mut fuel = Fuel::new(usize::MAX / 4, usize::MAX / 4, 96);
        let before = fuel.steps_left();
        run(
            &bytes,
            WordLayoutConfig::default(),
            &mut Mono(None),
            &mut fuel,
        )
        .unwrap();
        before - fuel.steps_left()
    };
    let n = 4000;
    let product = steps(n, n).saturating_sub(steps(n, 1) + steps(1, n));
    assert!(
        product >= n * n / 2,
        "{} element visits cost {product} steps",
        n * n
    );
}
#[test]
fn f03_main_part_comes_from_the_package_relationship() {
    let doc = |t: &str| part("document", &format!("<w:body>{}</w:body>", p(t)));
    let bytes = zip(&[
        ("[Content_Types].xml", types("word/document2.xml")),
        (
            "_rels/.rels",
            rels(&rel("rId1", "officeDocument", "word/document2.xml")),
        ),
        ("word/document2.xml", doc("REAL")),
        ("word/document.xml", doc("STALE")),
    ]);
    assert_eq!(
        text(
            &run(
                &bytes,
                WordLayoutConfig::default(),
                &mut Mono(None),
                &mut default_fuel()
            )
            .unwrap()
        ),
        "REAL"
    );
}

mod f04_live_fields {
    use super::*;
    #[test]
    fn page_uses_the_section_start_and_format() {
        let x = plain(&format!(
            "<w:p>{}</w:p>{}",
            simple("PAGE", "v"),
            page(300, 200, r#"<w:pgNumType w:fmt="lowerRoman" w:start="5"/>"#)
        ));
        assert_eq!(x.fields[0].value, "v", "state {:?}", x.fields[0].state);
    }
    #[test]
    fn pageref_follows_a_moved_paragraph() {
        let x = plain(&format!(
            r#"{}<w:p><w:pPr><w:keepLines/></w:pPr><w:bookmarkStart w:id="0" w:name="T"/>{}<w:r><w:br/></w:r>{}</w:p><w:p>{}</w:p>{}"#,
            p("a").repeat(3),
            r("TARGET"),
            r("two"),
            simple("PAGEREF T", "2"),
            page(300, 53, "")
        ));
        assert_eq!(at(&x, "TARGET").0, 2);
        assert_eq!(x.fields[0].value, "2", "state {:?}", x.fields[0].state);
    }
}

mod f05_footnotes {
    use super::*;
    fn two() -> [(&'static str, &'static str, String); 1] {
        notes(&[(2, p("NoteA")), (7, p("NoteB"))])
    }
    #[test]
    fn first_note_shows_one() {
        assert_eq!(
            text(&lay(
                &format!("<w:p>{}{}</w:p>{}", r("x"), note(2), page(300, 200, "")),
                "",
                &notes(&[(2, "<w:p/>".into())])
            )),
            "x1"
        );
    }
    #[test]
    fn notes_keep_reference_order() {
        let x = lay(
            &format!(
                "<w:p>{}{}</w:p><w:p>{}{}</w:p>{}",
                r("one"),
                note(2),
                r("two"),
                note(7),
                page(300, 200, "")
            ),
            "",
            &two(),
        );
        assert!(
            at(&x, "NoteA").2 < at(&x, "NoteB").2,
            "A is at {} and B is at {}",
            at(&x, "NoteA").2,
            at(&x, "NoteB").2
        );
    }
    #[test]
    fn note_is_on_the_page_of_its_reference() {
        let body: String = (0..6)
            .map(|i| format!("{}<w:r><w:br/></w:r>", r(&format!("L{i}"))))
            .collect();
        let x = lay(
            &format!(
                r#"<w:p><w:pPr><w:widowControl w:val="0"/></w:pPr>{body}{}{}</w:p>{}"#,
                r("ref"),
                note(2),
                page(300, 60, "")
            ),
            "",
            &two(),
        );
        assert_eq!(at(&x, "NoteA").0, at(&x, "ref").0);
    }
    #[test]
    fn reference_in_a_cell_has_a_note() {
        let x = lay(
            &format!(
                "{}{}",
                tbl(
                    FIXED,
                    &[3000],
                    &tr(&tc("", &format!("<w:p>{}{}</w:p>", r("cell"), note(2))))
                ),
                page(300, 200, "")
            ),
            "",
            &two(),
        );
        assert!(text(&x).contains("NoteA"), "{:?}", text(&x));
    }
    #[test]
    fn tall_note_stays_on_the_page() {
        let x = lay(
            &format!("<w:p>{}{}</w:p>{}", r("x"), note(2), page(100, 60, "")),
            "",
            &notes(&[(2, p("n").repeat(12))]),
        );
        let top = x.atoms.iter().map(|a| a.bbox_pt()[1]).fold(0.0, f64::min);
        assert!(top >= 0.0, "a note line is at y = {top:.2}");
    }
}
#[test]
fn f06_justified_lines_reach_the_right_edge() {
    let x = plain(&format!(
        "{}{}",
        pp(r#"<w:jc w:val="both"/>"#, "aaa bbb ccc ddd eee"),
        page(60, 200, "")
    ));
    let right = at(&x, "bbb").3;
    assert!(
        near(right, 60.0),
        "the first line ends at {right:.2} pt in a 60 pt measure"
    );
}

mod f07_tabs {
    use super::*;
    #[test]
    fn right_tab_aligns_the_end() {
        let x = plain(&format!(
            "{}{}",
            tab(
                r#"<w:tabs><w:tab w:val="right" w:pos="4000"/></w:tabs>"#,
                "a",
                "bb"
            ),
            page(300, 200, "")
        ));
        assert!(
            near(at(&x, "bb").3, 200.0),
            "text ends at {:.2}",
            at(&x, "bb").3
        );
    }
    #[test]
    fn position_is_measured_from_the_margin() {
        let x = plain(&format!(
            "{}{}",
            tab(
                r#"<w:tabs><w:tab w:val="left" w:pos="2000"/></w:tabs><w:ind w:left="1000"/>"#,
                "a",
                "bb"
            ),
            page(300, 200, "")
        ));
        assert!(
            near(at(&x, "bb").1, 100.0),
            "text starts at {:.2}",
            at(&x, "bb").1
        );
    }
    #[test]
    fn clear_is_not_a_stop() {
        let x = plain(&format!(
            "{}{}",
            tab(
                r#"<w:tabs><w:tab w:val="clear" w:pos="500"/></w:tabs>"#,
                "a",
                "bb"
            ),
            page(300, 200, "")
        ));
        assert!(
            near(at(&x, "bb").1, 36.0),
            "text starts at {:.2}",
            at(&x, "bb").1
        );
    }
    #[test]
    fn direct_tabs_add_to_style_tabs() {
        let st = styles(
            r#"<w:style w:type="paragraph" w:styleId="H"><w:pPr><w:tabs><w:tab w:val="left" w:pos="1000"/></w:tabs></w:pPr></w:style>"#,
        );
        let x = lay(
            &format!(
                "{}{}",
                tab(
                    r#"<w:pStyle w:val="H"/><w:tabs><w:tab w:val="left" w:pos="4000"/></w:tabs>"#,
                    "a",
                    "bb"
                ),
                page(300, 200, "")
            ),
            "",
            &st,
        );
        assert!(
            near(at(&x, "bb").1, 50.0),
            "text starts at {:.2}",
            at(&x, "bb").1
        );
    }
    #[test]
    fn hanging_indent_is_a_stop() {
        let x = plain(&format!(
            "{}{}",
            tab(r#"<w:ind w:left="720" w:hanging="360"/>"#, "1.", "bb"),
            page(300, 200, "")
        ));
        assert!(
            near(at(&x, "bb").1, 36.0),
            "text starts at {:.2}",
            at(&x, "bb").1
        );
    }
}

mod f08_keep_rules {
    use super::*;
    #[test]
    fn widow_control_from_the_page_top() {
        let body: String = (0..5)
            .map(|i| {
                format!(
                    "{}{}",
                    r(&format!("L{i}")),
                    if i < 4 { "<w:r><w:br/></w:r>" } else { "" }
                )
            })
            .collect();
        let x = plain(&format!("<w:p>{body}</w:p>{}", page(300, 53, "")));
        assert_eq!(
            x.replay
                .pages
                .iter()
                .map(|p| p.line_count)
                .collect::<Vec<_>>(),
            [3, 2]
        );
    }
    #[test]
    fn keep_next_chain() {
        let x = plain(&format!(
            "{}{}{}{}{}",
            p("a").repeat(2),
            pp("<w:keepNext/>", "H1"),
            pp("<w:keepNext/>", "H2"),
            p("body"),
            page(300, 53, "")
        ));
        assert_eq!([at(&x, "H1").0, at(&x, "H2").0], [at(&x, "body").0; 2]);
    }
    #[test]
    fn keep_next_before_a_table() {
        let x = plain(&format!(
            "{}{}{}{}",
            p("a").repeat(3),
            pp("<w:keepNext/>", "CAPTION"),
            tbl(FIXED, &[2000], &tr(&tc("", &p("cell")))),
            page(300, 53, "")
        ));
        assert_eq!(at(&x, "CAPTION").0, at(&x, "cell").0);
    }
    #[test]
    fn keep_next_with_an_anchored_drawing() {
        let x = plain(&format!(
            "{}<w:p><w:pPr><w:keepNext/></w:pPr>{}{}</w:p>{}{}",
            p("a").repeat(3),
            picture("anchor", "", "None", 10, 10),
            r("HEAD"),
            p("body"),
            page(300, 53, "")
        ));
        assert_eq!(at(&x, "HEAD").0, at(&x, "body").0);
    }
}
#[test]
fn f09_continuous_section_starts_below_both_columns() {
    let two = format!(
        "<w:p><w:pPr>{}</w:pPr>{}</w:p>",
        page(300, 100, r#"<w:cols w:num="2" w:space="0"/>"#),
        r("L8")
    );
    let x = plain(&format!(
        "{}{two}{}{}",
        (0..8).map(|i| p(&format!("L{i}"))).collect::<String>(),
        p("AFTER"),
        page(300, 100, r#"<w:type w:val="continuous"/>"#)
    ));
    let after = at(&x, "AFTER");
    let hit = x.atoms.iter().find(|a| {
        let b = a.bbox_pt();
        !"AFTER".contains(&a.text)
            && a.page == after.0
            && b[0] < after.3
            && b[2] > after.1
            && b[1] < after.4 - 0.1
            && b[3] > after.2 + 0.1
    });
    assert!(
        hit.is_none(),
        "AFTER at y = {:.2} covers {:?}",
        after.2,
        hit.map(|a| (&a.text, a.block))
    );
}

mod f10_tables {
    use super::*;
    #[test]
    fn tall_row_splits() {
        let x = plain(&format!(
            "{}{}",
            tbl(FIXED, &[3000], &tr(&tc("", &p("c").repeat(12)))),
            page(300, 60, "")
        ));
        let low = x.atoms.iter().map(|a| a.bbox_pt()[3]).fold(0.0, f64::max);
        assert!(
            low <= 60.1,
            "a cell ends at {low:.2} on a 60 pt page, overflow_boxes = {}",
            x.replay.pages[0].overflow_boxes
        );
    }
    #[test]
    fn vertical_merge_spans_rows() {
        let rows = format!(
            "{}{}",
            tr(&format!(
                "{}{}",
                tc(r#"<w:vMerge w:val="restart"/>"#, &p("m").repeat(4)),
                tc("", &p("r1"))
            )),
            tr(&format!(
                "{}{}",
                tc("<w:vMerge/>", "<w:p/>"),
                tc("", &p("r2"))
            ))
        );
        let x = plain(&format!(
            "{}{}",
            tbl(FIXED, &[1000, 1000], &rows),
            page(300, 200, "")
        ));
        assert!(
            near(at(&x, "r2").2, 13.2),
            "row 2 starts at {:.2}",
            at(&x, "r2").2
        );
    }
    #[test]
    fn cell_margins_reduce_the_measure() {
        let props = format!(
            r#"{FIXED}<w:tblCellMar><w:left w:w="400" w:type="dxa"/><w:right w:w="400" w:type="dxa"/></w:tblCellMar>"#
        );
        let x = plain(&format!(
            "{}{}",
            tbl(&props, &[1400], &tr(&tc("", &p("aaaa bbbb")))),
            page(300, 200, "")
        ));
        let (_, _, top, _, bottom) = at(&x, "aaaa bbbb");
        assert!(
            near(bottom - top, 26.4),
            "the row is {:.2} pt high",
            bottom - top
        );
    }
    #[test]
    fn grid_before_moves_the_first_cell() {
        let x = plain(&format!(
            "{}{}",
            tbl(
                FIXED,
                &[1000, 1000],
                &format!(
                    r#"<w:tr><w:trPr><w:gridBefore w:val="1"/></w:trPr>{}</w:tr>"#,
                    tc("", &p("second"))
                )
            ),
            page(300, 200, "")
        ));
        assert!(
            near(at(&x, "second").1, 50.0),
            "the cell starts at {:.2}",
            at(&x, "second").1
        );
    }
}
#[test]
fn f11_default_fuel_covers_a_long_plain_document() {
    let para = pp(
        r#"<w:spacing w:after="120"/>"#,
        &"The quick brown fox jumps over the lazy dog and keeps going. ".repeat(8),
    );
    let out = run(
        &docx(&para.repeat(800), "", &[]),
        WordLayoutConfig::default(),
        &mut Mono(None),
        &mut default_fuel(),
    );
    assert!(out.is_ok(), "{:?}", out.err());
}

mod f12_bidi {
    use super::*;
    fn order(rtl: bool, t: &str) -> String {
        visual(&plain(&format!(
            "{}{}",
            pp(if rtl { "<w:bidi/>" } else { "" }, t),
            page(300, 200, "")
        )))
    }
    #[test]
    fn w4_common_separator_in_a_date() {
        assert_eq!(order(true, "א 12/25/2026"), "12/25/2026א");
    }
    #[test]
    fn w5_terminator_before_a_number() {
        assert_eq!(order(true, "א #5"), "#5א");
    }
    #[test]
    fn n0_bracket_pair() {
        assert_eq!(order(true, "א a(b)"), "a(b)א");
    }
    #[test]
    fn x6a_unmatched_pdi_is_ignored() {
        assert_eq!(order(false, "\u{202e}ab\u{2069}cd"), "dcba");
    }
    #[test]
    fn x5c_first_strong_stops_at_the_matching_pdi() {
        assert_eq!(order(false, "\u{2068}1\u{2069}א"), "1א");
    }
    #[test]
    fn n1_isolate_is_a_neutral_between_rtl_and_a_number() {
        assert_eq!(order(false, "א \u{2066}x\u{2069} 5"), "5xא");
    }
}

mod f13_line_breaks {
    use super::*;
    fn widest(t: &str, w: i64) -> f64 {
        plain(&format!("{}{}", p(t), page(w, 200, "")))
            .atoms
            .iter()
            .map(|a| a.bbox_pt()[2])
            .fold(0.0, f64::max)
    }
    #[test]
    fn long_word_breaks_at_the_margin() {
        let w = widest(&"a".repeat(40), 60);
        assert!(w <= 60.1, "text reaches {w:.2} pt in a 60 pt measure");
    }
    #[test]
    fn zero_width_space() {
        let w = widest("aaaaaaaa\u{200b}bbbbbbbb", 60);
        assert!(w <= 60.1, "text reaches {w:.2} pt");
    }
    #[test]
    fn em_dash() {
        let w = widest("aaaaaaaa\u{2014}bbbbbbbb", 60);
        assert!(w <= 66.1, "text reaches {w:.2} pt");
    }
    #[test]
    fn combining_mark_stays_with_its_base() {
        let x = plain(&format!("{}{}", p("日か\u{3099}語"), page(22, 200, "")));
        assert!(
            !line_ends(&x).contains(&2),
            "a line ends between the base and U+3099, ends {:?}",
            line_ends(&x)
        );
    }
    #[test]
    fn kinsoku_covers_an_ascii_comma() {
        let x = plain(&format!("{}{}", p("日本, 語"), page(22, 200, "")));
        assert!(at(&x, ",").1 > 0.1, "the comma starts a line");
    }
}

mod f14_compat_flags {
    use super::*;
    #[test]
    fn split_page_break_moves_the_mark() {
        let x = lay(
            &format!(
                r#"<w:p><w:r><w:t>one</w:t><w:br w:type="page"/></w:r></w:p>{}{}"#,
                p("two"),
                page(300, 200, "")
            ),
            "<w:splitPgBreakAndParaMark/>",
            &[],
        );
        assert!(
            near(at(&x, "two").2, 13.2),
            "the next paragraph is at y = {:.2}",
            at(&x, "two").2
        );
    }
    #[test]
    fn wrap_trail_spaces_wraps_them() {
        let x = lay(
            &format!("{}{}", p("ABC   D"), page(21, 60, "")),
            "<w:wrapTrailSpaces/>",
            &[],
        );
        assert!(
            at(&x, "D").1 > 0.1,
            "D starts the line, ends {:?}",
            line_ends(&x)
        );
    }
    #[test]
    fn underlined_trailing_spaces_do_not_change_overflow() {
        let run = |flag| {
            lay(&format!("{}{}", p("ABC   D"), page(21, 60, "")), flag, &[])
                .replay
                .pages[0]
                .overflow_boxes
        };
        assert_eq!(run("<w:ulTrailSpace/>"), run(""));
    }
    #[test]
    fn unbroken_floating_table_stays_on_the_first_page() {
        let t = tbl(
            &format!(r#"<w:tblpPr w:tblpX="0" w:tblpY="0"/>{FIXED}"#),
            &[1000],
            &tr(&tc("", &p("F"))).repeat(3),
        );
        assert_eq!(
            at(
                &lay(
                    &format!("{}{t}{}", p("x").repeat(3), page(300, 66, "")),
                    "<w:doNotBreakWrappedTables/>",
                    &[]
                ),
                "F"
            )
            .0,
            1
        );
    }
    #[test]
    fn preferred_width_holds_without_the_autofit_flag() {
        let rows = format!(
            "{}{}",
            tr(&format!(
                "{}{}",
                tc("", &p("w w w w w w w w w w")),
                tc("", &p("z"))
            )),
            tr(&format!(
                "{}{}",
                tc(r#"<w:tcW w:w="720" w:type="dxa"/>"#, &p("f")),
                tc("", &p("z"))
            ))
        );
        let (_, left, _, right, _) = at(
            &plain(&format!(
                "{}{}",
                tbl("", &[720, 720], &rows),
                page(300, 200, "")
            )),
            "f",
        );
        assert!(
            near(right - left, 36.0),
            "the column is {:.2} pt wide",
            right - left
        );
    }
}
#[test]
fn f15_header_picture_behind_text_takes_no_room() {
    let hdr = [(
        "header",
        "header1.xml",
        part(
            "hdr",
            &format!(
                "<w:p>{}{}</w:p>",
                picture("anchor", r#"behindDoc="1""#, "None", 200, 200),
                r("H")
            ),
        ),
    )];
    let x = lay(
        &format!(
            "{}{}",
            p("body"),
            page(
                300,
                300,
                r#"<w:headerReference w:type="default" r:id="header1"/>"#
            )
        ),
        "",
        &hdr,
    );
    assert!(
        near(at(&x, "body").2, 13.2),
        "the body starts at {:.2}",
        at(&x, "body").2
    );
}
#[test]
fn f16_second_list_with_an_empty_override_does_not_restart_at_one() {
    let num = [(
        "numbering",
        "numbering.xml",
        part(
            "numbering",
            r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="4"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"/></w:num>"#,
        ),
    )];
    let item = |n: u32, t: &str| {
        pp(
            &format!(r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{n}"/></w:numPr>"#),
            t,
        )
    };
    let shown = text(&lay(
        &format!(
            "{}{}{}{}",
            item(1, "a"),
            item(1, "b"),
            item(2, "c"),
            page(300, 200, "")
        ),
        "",
        &num,
    ));
    assert!(
        shown.starts_with("4.\ta5.\tb") && !shown.contains("1.\tc"),
        "{shown:?}"
    );
}
#[test]
fn f17_lines_that_fill_the_page_exactly_stay_on_it() {
    let line = pp(
        r#"<w:widowControl w:val="0"/><w:spacing w:line="276" w:lineRule="exact"/>"#,
        "a",
    );
    let sect = r#"<w:sectPr><w:pgSz w:w="4000" w:h="828"/><w:pgMar w:top="0" w:bottom="0" w:left="0" w:right="0" w:header="0" w:footer="0"/></w:sectPr>"#;
    let x = plain(&format!("{}{sect}", line.repeat(3)));
    assert_eq!(
        x.replay
            .pages
            .iter()
            .map(|p| p.line_count)
            .collect::<Vec<_>>(),
        [3]
    );
}
#[test]
fn f18_deep_indent_beside_a_picture_still_lays_out() {
    let body = |pic: &str| {
        format!(
            "<w:p>{pic}{}</w:p>{}{}",
            r("a"),
            pp(r#"<w:ind w:firstLine="4400"/>"#, "b"),
            page(200, 200, "")
        )
    };
    let go = |pic: &str| {
        run(
            &docx(&body(pic), "", &[]),
            WordLayoutConfig::default(),
            &mut Mono(None),
            &mut default_fuel(),
        )
    };
    assert!(go("").is_ok(), "control without the picture");
    let out = go(&picture("anchor", "", "Square", 10, 10));
    assert!(out.is_ok(), "{:?}", out.err());
}

mod f19_omml {
    use super::*;
    const X: &str = "<m:r><m:t>x</m:t></m:r>";
    fn size(xml: &str) -> [i64; 3] {
        let b = omml::measure(
            &format!(r#"<m:oMath xmlns:m="{M}">{xml}</m:oMath>"#),
            Sp(12 * PT),
            &mut Mono(None),
            &mut default_fuel(),
        )
        .unwrap();
        [b.width_sp.0, b.ascent_sp.0, b.descent_sp.0]
    }
    #[test]
    fn zero_width_phantom() {
        assert_eq!(
            size(&format!(
                r#"<m:phant><m:phantPr><m:zeroWid m:val="1"/></m:phantPr><m:e>{X}</m:e></m:phant>"#
            ))[0],
            0
        );
    }
    #[test]
    fn empty_delimiters_have_no_width() {
        assert_eq!(
            size(&format!(
                r#"<m:d><m:dPr><m:begChr m:val=""/><m:endChr m:val=""/></m:dPr><m:e>{X}</m:e></m:d>"#
            ))[0],
            size(X)[0]
        );
    }
    #[test]
    fn group_character_adds_height() {
        let g = size(&format!(
            "<m:groupChr><m:groupChrPr><m:chr m:val=\"\u{23df}\"/></m:groupChrPr><m:e>{X}</m:e></m:groupChr>"
        ));
        let x = size(X);
        assert!(g[1] + g[2] > x[1] + x[2], "{g:?} {x:?}");
    }
    #[test]
    fn hidden_limits_take_no_room() {
        let nary = |hide: &str| {
            size(&format!(
                r#"<m:nary><m:naryPr><m:limLoc m:val="undOvr"/>{hide}</m:naryPr><m:sub>{X}</m:sub><m:sup>{X}</m:sup><m:e>{X}</m:e></m:nary>"#
            ))
        };
        assert_ne!(
            nary(r#"<m:subHide m:val="1"/><m:supHide m:val="1"/>"#),
            nary("")
        );
    }
    #[test]
    fn forty_nested_fractions_fit_the_depth_limit() {
        let xml = format!(
            r#"<m:oMath xmlns:m="{M}">{}{X}{}</m:oMath>"#,
            "<m:f><m:num>".repeat(40),
            "</m:num><m:den/></m:f>".repeat(40)
        );
        let out = omml::measure(&xml, Sp(12 * PT), &mut Mono(None), &mut default_fuel());
        assert!(out.is_ok(), "{:?}", out.err());
    }
}
#[test]
fn f20_missing_math_font_falls_back_when_not_strict() {
    let bytes = docx(
        &format!(
            "<w:p><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:p>{}",
            page(300, 200, "")
        ),
        "",
        &[],
    );
    let out = run(
        &bytes,
        WordLayoutConfig {
            strict_missing_fonts: false,
            ..Default::default()
        },
        &mut Mono(Some("Cambria Math")),
        &mut default_fuel(),
    );
    assert!(out.is_ok(), "{:?}", out.err());
}
#[test]
fn f21_atom_digest_binds_paint() {
    let digest = |props: &str| {
        plain(&format!(
            "<w:p><w:r><w:rPr>{props}</w:rPr><w:t>secret</w:t></w:r></w:p>{}",
            page(300, 200, "")
        ))
        .page_atoms_digest
    };
    let same: Vec<_> = [
        r#"<w:color w:val="FFFFFF"/>"#,
        "<w:strike/>",
        r#"<w:highlight w:val="black"/>"#,
    ]
    .into_iter()
    .filter(|v| digest(v) == digest(""))
    .collect();
    assert!(same.is_empty(), "no digest change for {same:?}");
}
#[test]
fn f22_paragraph_style_wins_over_table_style() {
    let st = styles(
        r#"<w:style w:type="paragraph" w:styleId="P"><w:rPr><w:sz w:val="40"/></w:rPr></w:style><w:style w:type="table" w:styleId="T"><w:rPr><w:sz w:val="16"/></w:rPr></w:style>"#,
    );
    let x = lay(
        &format!(
            "{}{}",
            tbl(
                &format!(r#"<w:tblStyle w:val="T"/>{FIXED}"#),
                &[5000],
                &tr(&tc("", &pp(r#"<w:pStyle w:val="P"/>"#, "X")))
            ),
            page(300, 200, "")
        ),
        "",
        &st,
    );
    let (_, _, top, _, bottom) = at(&x, "X");
    assert!(
        near(bottom - top, 24.0),
        "20 pt text has a {:.2} pt row",
        bottom - top
    );
}
#[test]
fn f23_unknown_choice_uses_the_fallback() {
    let x = plain(&format!(
        r#"<w:p><mc:AlternateContent><mc:Choice Requires="zz" xmlns:zz="urn:unknown">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent></w:p>{}"#,
        r("CHOICE"),
        r("FALLBACK"),
        page(300, 200, "")
    ));
    assert_eq!(text(&x), "FALLBACK");
}

mod f24_direct_formatting {
    use super::*;
    #[test]
    fn hanging_wins_over_first_line() {
        let x = plain(&format!(
            "{}{}",
            pp(
                r#"<w:ind w:left="1000" w:firstLine="400" w:hanging="600"/>"#,
                "X"
            ),
            page(300, 200, "")
        ));
        assert!(near(at(&x, "X").1, 20.0), "x = {:.2}", at(&x, "X").1);
    }
    #[test]
    fn character_spacing_adds_width() {
        let x = plain(&format!(
            r#"<w:p><w:r><w:rPr><w:spacing w:val="200"/></w:rPr><w:t>ab</w:t></w:r></w:p>{}"#,
            page(300, 200, "")
        ));
        assert!(
            near(at(&x, "ab").3 - at(&x, "b").1, 15.5) || at(&x, "b").1 > 15.0,
            "b starts at {:.2}",
            at(&x, "b").1
        );
    }
    #[test]
    fn universal_measure() {
        let x = plain(&format!(
            "{}{}",
            pp(r#"<w:ind w:left="50pt"/>"#, "X"),
            page(300, 200, "")
        ));
        assert!(near(at(&x, "X").1, 50.0), "x = {:.2}", at(&x, "X").1);
    }
}
#[test]
fn f25_auto_space_is_on_by_default() {
    let end = |props: &str| {
        let x = plain(&format!("{}{}", pp(props, "字A"), page(300, 200, "")));
        at(&x, "字A").3
    };
    assert!(
        near(end(""), end("<w:autoSpaceDE/>")),
        "default {:.2}, explicit {:.2}",
        end(""),
        end("<w:autoSpaceDE/>")
    );
}
#[test]
fn f26_header_part_name_is_free() {
    let hdr = [("header", "pageHeader.xml", part("hdr", &p("H")))];
    assert!(
        text(&lay(
            &format!(
                "{}{}",
                p("body"),
                page(
                    300,
                    300,
                    r#"<w:headerReference w:type="default" r:id="pageHeader"/>"#
                )
            ),
            "",
            &hdr
        ))
        .contains('H')
    );
}
#[test]
fn f27_floating_table_uses_its_vertical_anchor() {
    let t = tbl(
        &format!(
            r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="page" w:tblpX="2000" w:tblpY="200"/>{FIXED}"#
        ),
        &[1000],
        &tr(&tc("", &p("F"))),
    );
    let x = plain(&format!(
        "{}{t}{}{}",
        p("x").repeat(5),
        p("after"),
        page(300, 200, "")
    ));
    assert!(
        near(at(&x, "F").2, 10.0),
        "the table is at y = {:.2}",
        at(&x, "F").2
    );
}
#[test]
fn f28_moved_from_text_is_absent_from_cells() {
    let x = plain(&format!(
        "{}{}",
        tbl(
            FIXED,
            &[3000],
            &tr(&tc(
                "",
                &format!(
                    "<w:p><w:moveFrom>{}</w:moveFrom>{}</w:p>",
                    r("GONE"),
                    r("kept")
                )
            ))
        ),
        page(300, 200, "")
    ));
    assert_eq!(text(&x), "kept");
}
