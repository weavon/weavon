//! The layout model of an XLSX workbook, through the public reader.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::sync::Arc;
use weavon_scene::SceneContext as _;

use weavon_align::TreeIx;
use weavon_archive::zip::ArchiveWriter;
use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{CompatMode, Context, Reader, ReaderOptions};
use weavon_scene::tree::{NodeRef, PandocCell};
use weavon_scene::{
    Attach, Baseline, Border, BorderStyle, CellHAlign, CellPos, CellRange, CellRotation, CellText,
    CellVAlign, CellValue, ColIx, Color, ColorRef, ColumnWidth, DigitWidths, FieldKind, Fill,
    Fraction, GridIndex, Length, Orientation, RowHeight, RowIx, RunKind, SceneDoc, SheetCell,
    SheetScaling, SheetSection, SheetStyle, SignedLength, Span, StoryId, Strike,
};

const S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

/// The parts of a workbook. An empty part is not in the package.
#[derive(Default)]
struct Book<'a> {
    names: &'a str,
    strings: &'a str,
    styles: &'a str,
    theme: &'a str,
    hidden: bool,
    sheets: &'a [&'a str],
}

impl Book<'_> {
    fn bytes(&self) -> Vec<u8> {
        let mut zip = ArchiveWriter::new();
        let mut part = |name: &str, body: String| {
            zip.write_deflated(name, body.as_bytes()).unwrap();
        };
        part(
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
            ),
        );
        let mut rels = String::new();
        let mut sheets = String::new();
        for (index, sheet) in self.sheets.iter().enumerate() {
            let n = index + 1;
            let state = if self.hidden {
                r#" state="hidden""#
            } else {
                ""
            };
            sheets += &format!(r#"<sheet name="Data {n}"{state} r:id="s{n}"/>"#);
            rels += &format!(
                r#"<Relationship Id="s{n}" Type="{R}/worksheet" Target="worksheets/sheet{n}.xml"/>"#
            );
            part(
                &format!("xl/worksheets/sheet{n}.xml"),
                format!(r#"<worksheet xmlns="{S}">{sheet}</worksheet>"#),
            );
        }
        for (kind, root, ns, body) in [
            ("sharedStrings", "sst", S, self.strings),
            ("styles", "styleSheet", S, self.styles),
            ("theme", "theme", A, self.theme),
        ] {
            if !body.is_empty() {
                rels += &format!(
                    r#"<Relationship Id="{kind}" Type="{R}/{kind}" Target="{kind}.xml"/>"#
                );
                part(
                    &format!("xl/{kind}.xml"),
                    format!(r#"<{root} xmlns="{ns}">{body}</{root}>"#),
                );
            }
        }
        part(
            "xl/workbook.xml",
            format!(
                r#"<workbook xmlns="{S}" xmlns:r="{R}"><sheets>{sheets}</sheets><definedNames>{}</definedNames></workbook>"#,
                self.names
            ),
        );
        part(
            "xl/_rels/workbook.xml.rels",
            format!(r#"<Relationships xmlns="{RELS}">{rels}</Relationships>"#),
        );
        zip.finish().unwrap()
    }

    fn read(&self) -> (Pandoc, Arc<SceneDoc>) {
        let mut context = native();
        context.set_capture_scene(true);
        let doc = read(&self.bytes(), &mut context);
        (
            doc,
            context.take_scene().expect("the reader fills the scene"),
        )
    }
}

fn native() -> Context {
    Context::pure().with_compat(CompatMode::Native)
}

fn read(bytes: &[u8], context: &mut Context) -> Pandoc {
    let Some(Reader::Binary(reader)) = weavon_office::reader("xlsx") else {
        panic!("the XLSX reader is a binary reader");
    };
    reader
        .read(bytes, &ReaderOptions::default(), context)
        .unwrap()
}

fn scene_of(sheet: &str) -> Arc<SceneDoc> {
    let sheets = [sheet];
    let book = Book {
        sheets: &sheets,
        ..Book::default()
    };
    book.read().1
}

fn sheet(scene: &SceneDoc, index: usize) -> &SheetSection {
    scene.sheet(scene.section_id(index).unwrap()).unwrap()
}

fn row(n: u32) -> RowIx {
    RowIx::new(n - 1).unwrap()
}

fn col(letter: char) -> ColIx {
    ColIx::new(letter as u32 - 'A' as u32).unwrap()
}

fn at(letter: char, n: u32) -> CellPos {
    CellPos::new(row(n), col(letter))
}

fn cell(scene: &SceneDoc, letter: char, n: u32) -> &SheetCell {
    sheet(scene, 0).grid.cell(at(letter, n)).unwrap()
}

fn style<'s>(scene: &'s SceneDoc, cell: &SheetCell) -> &'s SheetStyle {
    scene.sheet_style(cell.style.unwrap())
}

/// The style after the conditional formats.
fn final_style<'s>(scene: &'s SceneDoc, cell: &SheetCell) -> &'s SheetStyle {
    let changed = cell.conditional.as_ref().and_then(|format| format.style);
    scene.sheet_style(changed.or(cell.style).unwrap())
}

fn plain(cell: &SheetCell) -> &str {
    match &cell.text {
        CellText::Plain { text } => text.as_str(),
        text => panic!("not plain text: {text:?}"),
    }
}

fn rgb(n: u32) -> ColorRef {
    let [_, r, g, b] = n.to_be_bytes();
    ColorRef::Rgb {
        color: Color::rgb(r, g, b),
    }
}

fn solid(n: u32) -> Option<Fill> {
    Some(Fill::solid(rgb(n)))
}

/// The text of a story. A field shows its instruction.
fn story(scene: &SceneDoc, id: Option<StoryId>) -> String {
    let mut out = String::new();
    for item in scene.story(id.expect("a story")).items() {
        let weavon_scene::Content::Para { para } = item else {
            panic!("a header has paragraphs only");
        };
        for run in &scene.para(*para).runs {
            match &run.kind {
                RunKind::Text { text } => out.push_str(text),
                RunKind::FieldBegin { instruction, .. } => {
                    out.push('{');
                    out.push_str(instruction);
                }
                RunKind::FieldEnd => out.push('}'),
                RunKind::Break { .. } => out.push('|'),
                kind => panic!("not in a header: {kind:?}"),
            }
        }
    }
    out
}

#[test]
fn the_page_setup_holds_the_paper_the_margins_and_the_fit() {
    let scene = scene_of(
        r#"<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>
<sheetViews><sheetView rightToLeft="1" workbookViewId="0"/></sheetViews><sheetData/>
<printOptions horizontalCentered="1" gridLines="1" headings="1"/>
<pageMargins left="0.5" right="0.25" top="1" bottom="0.75" header="0.3" footer="0.2"/>
<pageSetup paperSize="9" scale="50" fitToWidth="2" fitToHeight="0" orientation="landscape"
 pageOrder="overThenDown" blackAndWhite="1" useFirstPageNumber="1" firstPageNumber="7"/>"#,
    );
    let section = sheet(&scene, 0);
    let page = &section.page;
    let size = page.setup.size();
    assert_eq!(size.width.get(), Length::emu(297 * 36_000).unwrap());
    assert_eq!(size.height.get(), Length::emu(210 * 36_000).unwrap());
    assert_eq!(page.setup.orientation(), Orientation::Landscape);
    let margins = page.setup.margins();
    assert_eq!(margins.left, Length::points(36));
    assert_eq!(margins.right, Length::points(18));
    assert_eq!(margins.top, SignedLength::points(72));
    assert_eq!(margins.bottom, SignedLength::points(54));
    assert_eq!(margins.header, Length::hundredth_points(2160));
    assert_eq!(margins.footer, Length::hundredth_points(1440));
    let SheetScaling::Fit { width, height } = page.scaling else {
        panic!("the sheet fits its pages");
    };
    assert_eq!((width.map(u16::from), height), (Some(2), None));
    assert!(page.center_h && !page.center_v && page.gridlines && page.headings);
    assert!(page.black_and_white && section.right_to_left);
    assert_eq!(page.first_page, Some(7));
}

#[test]
fn the_scale_applies_when_the_sheet_does_not_fit_its_pages() {
    let scene = scene_of(r#"<sheetData/><pageSetup paperSize="5" scale="85" fitToWidth="1"/>"#);
    let page = &sheet(&scene, 0).page;
    let SheetScaling::Scale { scale } = page.scaling else {
        panic!("the sheet has a scale");
    };
    assert_eq!(scale.get(), 85_000);
    let size = page.setup.size();
    assert_eq!(size.width.get(), Length::points(612));
    assert_eq!(size.height.get(), Length::points(1008));
}

#[test]
fn print_areas_and_titles_belong_to_their_sheet() {
    let book = Book {
        names: r#"<definedName name="_xlnm.Print_Area" localSheetId="1">'It''s, a!'!$A$1:$C$9,Data!$E$2</definedName>
<definedName name="_xlnm.Print_Titles" localSheetId="1">'Data 2'!$A:$B,'Data 2'!$1:$3</definedName>
<definedName name="_xlnm.Print_Titles" localSheetId="0">'Data 1'!$2:$2</definedName>
<definedName name="_xlnm.Print_Area" localSheetId="0">OFFSET('Data 1'!$A$1,0,0,2,2)</definedName>
<definedName name="Other" localSheetId="0">'Data 1'!$A$1</definedName>"#,
        sheets: &["<sheetData/>", "<sheetData/>"],
        ..Book::default()
    };
    let (_, scene) = book.read();
    let (first, second) = (sheet(&scene, 0), sheet(&scene, 1));
    assert_eq!(first.name.as_str(), "Data 1");
    assert_eq!(first.print_areas, []);
    assert_eq!(first.title_rows, Some(Span::new(row(2), row(2))));
    assert_eq!(first.title_cols, None);
    assert_eq!(
        second.print_areas,
        [
            CellRange::new(at('A', 1), at('C', 9)),
            CellRange::new(at('E', 2), at('E', 2)),
        ]
    );
    assert_eq!(second.title_rows, Some(Span::new(row(1), row(3))));
    assert_eq!(second.title_cols, Some(Span::new(col('A'), col('B'))));
}

#[test]
fn only_manual_breaks_start_a_page() {
    let scene = scene_of(
        r#"<sheetData/><rowBreaks><brk id="20" man="1"/><brk id="5" max="16383" man="1"/><brk id="9"/></rowBreaks>
<colBreaks><brk id="3" man="1"/></colBreaks>"#,
    );
    let section = sheet(&scene, 0);
    assert_eq!(section.row_breaks.get(), [row(6), row(21)]);
    assert_eq!(section.col_breaks.get(), [col('D')]);
}

#[test]
fn headers_have_three_parts_with_fields_and_formats() {
    let scene = scene_of(
        r#"<sheetData/><headerFooter differentFirst="1" scaleWithDoc="0">
<oddHeader>&amp;LLeft &amp;&amp; &amp;A&amp;C&amp;"Arial,Bold"&amp;14Title&amp;RPage &amp;P of &amp;N</oddHeader>
<oddFooter>&amp;KFF0000Red&#10;next</oddFooter><firstHeader>&amp;CCover</firstHeader></headerFooter>"#,
    );
    let page = &sheet(&scene, 0).page;
    assert!(page.fixed_headers);
    let header = &page.headers;
    assert_eq!(story(&scene, header.left.default), "Left & Data 1");
    assert_eq!(story(&scene, header.center.default), "Title");
    assert_eq!(
        story(&scene, header.right.default),
        "Page {PAGE} of {NUMPAGES}"
    );
    assert_eq!(story(&scene, header.center.first), "Cover");
    assert_eq!(story(&scene, header.left.first), "");
    assert_eq!(header.center.even, None);
    assert_eq!(page.footers.left.default, None);
    assert_eq!(story(&scene, page.footers.center.default), "Red|next");
    let run = |id: Option<StoryId>, n: usize| {
        let weavon_scene::Content::Para { para } = &scene.story(id.unwrap()).items()[0] else {
            panic!("a paragraph");
        };
        scene.para(*para).runs[n].clone()
    };
    let title = scene.run_format(run(header.center.default, 0).format);
    assert!(title.bold);
    assert_eq!(title.size.get(), Length::points(14));
    let font = title.fonts.ascii.unwrap();
    assert_eq!(scene.font(font).name.as_str(), "Arial");
    let red = scene.run_format(run(page.footers.center.default, 0).format);
    assert_eq!(red.color, rgb(0xFF0000));
    assert!(matches!(
        run(header.right.default, 1).kind,
        RunKind::FieldBegin {
            kind: FieldKind::Page,
            ..
        }
    ));
}

#[test]
fn columns_and_rows_have_their_sizes() {
    let scene = scene_of(
        r#"<sheetFormatPr defaultColWidth="10.5" defaultRowHeight="15"/>
<cols><col min="1" max="1" width="20.7109375" customWidth="1"/><col min="3" max="4" width="9" hidden="1"/><col min="6" max="99999" width="2"/></cols>
<sheetData><row r="1" ht="30" customHeight="1"/><row r="2" ht="18.75"/><row r="4" hidden="1"/><row r="5" hidden="1"/><row r="7"/></sheetData>"#,
    );
    let section = sheet(&scene, 0);
    let chars = |width: ColumnWidth| match width {
        ColumnWidth::Chars { width } => width.get(),
        width => panic!("not in characters: {width:?}"),
    };
    assert_eq!(chars(section.default_width), 2688);
    let columns = section.columns.get();
    assert_eq!(chars(columns[0].size), 5302);
    assert_eq!(columns[1].span, Span::new(col('C'), col('D')));
    assert!(columns[1].hidden && !columns[0].hidden);
    assert_eq!(columns[2].span.last().get(), 16_383);
    let least = |points| RowHeight::AtLeast {
        length: Length::hundredth_points(points),
    };
    assert_eq!(section.default_height, least(1500));
    let rows = section.rows.get();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0].size,
        RowHeight::Exact {
            length: Length::points(30)
        }
    );
    assert_eq!(rows[1].size, least(1875));
    assert!(rows[2].hidden);
    assert_eq!(rows[2].span, Span::new(row(4), row(5)));
}

#[test]
fn a_size_above_the_limit_of_excel_gets_the_limit() {
    let scene = scene_of(
        r#"<sheetFormatPr defaultColWidth="9000000" defaultRowHeight="40000000"/>
<cols><col min="1" max="1" width="256"/></cols>
<sheetData><row r="1" ht="500" customHeight="1"/></sheetData>"#,
    );
    let section = sheet(&scene, 0);
    let widest = ColumnWidth::Chars {
        width: DigitWidths::new(255 * 256),
    };
    assert_eq!(section.default_width, widest);
    assert_eq!(section.columns.get()[0].size, widest);
    let length = Length::hundredth_points(40_950);
    assert_eq!(section.default_height, RowHeight::AtLeast { length });
    assert_eq!(section.rows.get()[0].size, RowHeight::Exact { length });
}

const STYLES: &str = r#"<numFmts count="1"><numFmt numFmtId="164" formatCode="yyyy\-mm\-dd"/></numFmts>
<fonts><font><sz val="11"/><name val="Calibri"/></font>
<font><b/><i val="0"/><strike/><u val="double"/><sz val="9.5"/><color theme="4" tint="-0.25"/><name val="Arial"/></font></fonts>
<fills><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill>
<fill><patternFill patternType="solid"><fgColor rgb="FFFFCC00"/><bgColor indexed="64"/></patternFill></fill>
<fill><gradientFill degree="90"><stop position="0"><color rgb="FF000000"/></stop><stop position="1"><color theme="0"/></stop></gradientFill></fill></fills>
<borders><border/><border diagonalDown="1"><left style="thin"><color indexed="10"/></left><right/><top style="medium"/><bottom style="double"><color auto="1"/></bottom><diagonal style="hair"/></border></borders>
<cellXfs><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
<xf numFmtId="4" fontId="1" fillId="2" borderId="1"><alignment horizontal="center" vertical="top" wrapText="1" indent="2" textRotation="135"/></xf>
<xf numFmtId="164" fontId="0" fillId="3" borderId="0"><alignment textRotation="255" shrinkToFit="1"/></xf>
<xf numFmtId="9" fontId="0" fillId="1" borderId="0"/><xf numFmtId="6" fontId="0" fillId="0" borderId="0"/><xf numFmtId="49"/></cellXfs>
<dxfs><dxf><font><b/><color rgb="FF9C0006"/></font><fill><patternFill><bgColor rgb="FFFFC7CE"/></patternFill></fill></dxf>
<dxf><fill><patternFill patternType="solid"><bgColor rgb="FF00FF00"/></patternFill></fill><numFmt numFmtId="2" formatCode="0.00"/></dxf></dxfs>"#;

const THEME: &str = r#"<a:themeElements xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:clrScheme name="x">
<a:dk1><a:sysClr val="windowText" lastClr="010101"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FEFEFE"/></a:lt1>
<a:dk2><a:srgbClr val="111111"/></a:dk2><a:lt2><a:srgbClr val="EEEEEE"/></a:lt2><a:accent1><a:srgbClr val="4080C0"/></a:accent1></a:clrScheme></a:themeElements>"#;

#[test]
fn cells_have_the_fonts_fills_borders_and_alignment_of_their_style() {
    let book = Book {
        styles: STYLES,
        theme: THEME,
        sheets: &[
            r#"<cols><col min="1" max="1" width="9" style="1"/></cols><sheetData>
<row r="1" s="2" customFormat="1"><c r="A1" s="1"><v>1234.5</v></c><c r="B1" s="2"><v>45327</v></c><c r="C1" s="3"><v>0.256</v></c><c r="D1" s="4"><v>-1234</v></c><c r="E1" s="99"><v>1</v></c></row></sheetData>"#,
        ],
        ..Book::default()
    };
    let (_, scene) = book.read();
    let a = cell(&scene, 'A', 1);
    assert_eq!(plain(a), "1,234.50");
    assert_eq!(a.value, CellValue::Number { value: 1234.5 });
    let a = style(&scene, a);
    let font = scene.run_format(a.font);
    assert!(font.bold && !font.italic);
    assert_eq!(font.strike, Strike::Single);
    assert_eq!(font.size.get(), Length::hundredth_points(950));
    assert_eq!(font.color, rgb(0x306090));
    assert_eq!(a.fill, solid(0xFFCC00));
    assert_eq!((a.h, a.v), (CellHAlign::Center, CellVAlign::Top));
    assert!(a.wrap && !a.shrink);
    assert_eq!(a.indent, 2);
    let CellRotation::Turned { angle } = a.rotation else {
        panic!("a turned text");
    };
    assert_eq!(angle.get(), -45);
    let line = |border: Option<Border>| border.map(|b| (b.style, b.width, b.color));
    let borders = a.borders;
    let width = Length::eighth_points;
    assert_eq!(
        line(borders.start),
        Some((BorderStyle::Single, width(6), rgb(0xFF0000)))
    );
    assert_eq!(line(borders.end), None);
    assert_eq!(
        line(borders.top),
        Some((BorderStyle::Single, width(12), ColorRef::Auto))
    );
    assert_eq!(
        line(borders.bottom),
        Some((BorderStyle::Double, width(18), ColorRef::Auto))
    );
    assert!(borders.diagonal_down.is_some() && borders.diagonal_up.is_none());

    let b = cell(&scene, 'B', 1);
    assert_eq!(plain(b), "2024-02-05");
    let b_style = style(&scene, b);
    assert_eq!(b_style.number_format.as_deref(), Some("yyyy\\-mm\\-dd"));
    assert_eq!(b_style.rotation, CellRotation::Stacked);
    assert!(b_style.shrink);
    let Some(Fill::Gradient { gradient }) = &b_style.fill else {
        panic!("a gradient");
    };
    assert_eq!(gradient.stops.get()[1].paint.color, rgb(0xFEFEFE));

    let c = cell(&scene, 'C', 1);
    assert_eq!(plain(c), "26%");
    assert!(matches!(style(&scene, c).fill, Some(Fill::Pattern { .. })));
    let d = cell(&scene, 'D', 1);
    assert_eq!(plain(d), "($1,234)");
    let red = scene.run_format(final_style(&scene, d).font);
    assert_eq!(red.color, rgb(0xFF0000));
    let section = sheet(&scene, 0);
    assert_eq!(section.columns.get()[0].style, cell(&scene, 'A', 1).style);
    assert_eq!(section.rows.get()[0].style, b.style);
    let default = scene.run_format(style(&scene, cell(&scene, 'E', 1)).font);
    assert_eq!(default.size.get(), Length::points(11));
    assert_eq!(scene.run_format(scene.defaults().run), default);
}

#[test]
fn cells_have_their_value_type_and_their_rich_text() {
    let book = Book {
        styles: STYLES,
        strings: r#"<si><t>Plain</t></si><si><r><t>a</t></r><r><rPr><b/><vertAlign val="superscript"/><sz val="8"/></rPr><t>b</t></r></si>"#,
        sheets: &[
            r#"<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s" s="1"><v>1</v></c><c r="C1" t="b"><v>1</v></c>
<c r="D1" t="e"><v>#N/A</v></c><c r="E1" t="inlineStr"><is><t>Inline</t></is></c><c r="F1" s="1"/><c r="G1" t="str"><v>Text</v></c><c r="H1" t="s"><v>9</v></c><c r="I1" t="inlineStr"><is><r><t>Two </t></r><r><t>parts</t></r></is></c></row></sheetData>"#,
        ],
        ..Book::default()
    };
    let (_, scene) = book.read();
    let get = |letter| {
        let cell = cell(&scene, letter, 1);
        (plain(cell), cell.value)
    };
    assert_eq!(get('A'), ("Plain", CellValue::Text));
    assert_eq!(get('C'), ("TRUE", CellValue::Bool { value: true }));
    assert_eq!(get('D'), ("#N/A", CellValue::Error));
    assert_eq!(get('E'), ("Inline", CellValue::Text));
    assert_eq!(get('F'), ("", CellValue::Blank));
    assert_eq!(get('G'), ("Text", CellValue::Text));
    assert_eq!(get('H'), ("", CellValue::Text));
    assert_eq!(get('I'), ("Two parts", CellValue::Text));
    let rich = cell(&scene, 'B', 1);
    let CellText::Rich { runs } = &rich.text else {
        panic!("a text with two formats");
    };
    let [first, second] = runs.get() else {
        panic!("two parts");
    };
    assert_eq!((first.text.as_str(), second.text.as_str()), ("a", "b"));
    assert_eq!(first.format, style(&scene, rich).font);
    let second = scene.run_format(second.format);
    assert!(second.bold);
    assert_eq!(second.baseline, Baseline::Super);
    assert_eq!(second.size.get(), Length::points(8));
}

fn with_rules(rules: &str) -> Arc<SceneDoc> {
    let sheet = format!(
        r#"<sheetData><row r="1"><c r="A1"><v>10</v></c><c r="B1"><v>20</v></c><c r="C1"><v>30</v></c><c r="D1" t="str"><v>Overdue</v></c><c r="E1"/></row></sheetData>{rules}"#
    );
    let sheets = [sheet.as_str()];
    let book = Book {
        styles: STYLES,
        sheets: &sheets,
        ..Book::default()
    };
    book.read().1
}

/// The letters of the cells that one rule with the first format changes.
fn hits(rule: &str) -> String {
    let scene = with_rules(&format!(
        r#"<conditionalFormatting sqref="A1:E1"><cfRule dxfId="0" priority="1" {rule}</cfRule></conditionalFormatting>"#
    ));
    ('A'..='E')
        .filter(|letter| final_style(&scene, cell(&scene, *letter, 1)).fill == solid(0xFFC7CE))
        .collect()
}

#[test]
fn a_rule_with_fixed_values_changes_the_cells_that_match() {
    for (rule, letters) in [
        (
            r#"type="cellIs" operator="greaterThan"><formula>10</formula>"#,
            "BCD",
        ),
        (
            r#"type="cellIs" operator="between"><formula>25</formula><formula>$A$1</formula>"#,
            "AB",
        ),
        (
            r#"type="cellIs" operator="equal"><formula>"overdue"</formula>"#,
            "D",
        ),
        (
            r#"type="cellIs" operator="equal"><formula>A1</formula>"#,
            "",
        ),
        (r#"type="containsText" text="DUE">"#, "D"),
        (r#"type="beginsWith" text="2">"#, "B"),
        (r#"type="containsBlanks">"#, "E"),
        (r#"type="top10" rank="2">"#, "BC"),
        (r#"type="top10" rank="1" bottom="1">"#, "A"),
        (r#"type="aboveAverage" aboveAverage="0">"#, "A"),
        (r#"type="uniqueValues">"#, "ABCD"),
        (r#"type="duplicateValues">"#, ""),
        (r#"type="expression"><formula>TRUE</formula>"#, ""),
    ] {
        assert_eq!(hits(rule), letters, "{rule}");
    }
}

#[test]
fn the_first_rule_gives_each_property() {
    let scene = with_rules(
        r#"<conditionalFormatting sqref="A1:C1"><cfRule type="cellIs" dxfId="1" priority="2" operator="greaterThan"><formula>0</formula></cfRule>
<cfRule type="cellIs" dxfId="0" priority="1" operator="greaterThan"><formula>15</formula></cfRule></conditionalFormatting>
<conditionalFormatting sqref="C1"><cfRule type="cellIs" stopIfTrue="1" priority="0" operator="equal"><formula>30</formula></cfRule></conditionalFormatting>"#,
    );
    let fill = |letter| final_style(&scene, cell(&scene, letter, 1)).fill.clone();
    assert_eq!(fill('A'), solid(0x00FF00));
    assert_eq!(fill('B'), solid(0xFFC7CE));
    assert_eq!(fill('C'), None);
    assert_eq!(plain(cell(&scene, 'B', 1)), "20.00");
    assert_eq!(plain(cell(&scene, 'C', 1)), "30");
    let font = scene.run_format(final_style(&scene, cell(&scene, 'B', 1)).font);
    assert!(font.bold);
    assert_eq!(font.color, rgb(0x9C0006));
}

#[test]
fn scales_bars_and_icons_follow_the_values() {
    let scene = with_rules(
        r#"<conditionalFormatting sqref="A1:E1"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="max"/><color rgb="FF000000"/><color rgb="FFFFFFFF"/></colorScale></cfRule>
<cfRule type="dataBar" priority="2"><dataBar showValue="0"><cfvo type="min"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar></cfRule>
<cfRule type="iconSet" priority="3"><iconSet iconSet="3Arrows"><cfvo type="percent" val="0"/><cfvo type="percent" val="33"/><cfvo type="percent" val="67"/></iconSet></cfRule></conditionalFormatting>"#,
    );
    let mut got = Vec::new();
    for letter in ['A', 'B', 'C'] {
        let cell = cell(&scene, letter, 1);
        let format = cell.conditional.as_ref().unwrap();
        let (bar, icon) = (format.bar.unwrap(), format.icon.clone().unwrap());
        assert!(format.hide_text);
        assert_eq!(icon.set.as_str(), "3Arrows");
        got.push((final_style(&scene, cell).fill.clone(), bar.end, icon.index));
    }
    let end = |n| Fraction::new(n).unwrap();
    assert_eq!(
        got,
        [
            (solid(0x000000), end(10_000), 0),
            (solid(0x808080), end(50_000), 1),
            (solid(0xFFFFFF), end(90_000), 2),
        ]
    );
    assert_eq!(cell(&scene, 'D', 1).conditional, None);
}

#[test]
fn a_fill_of_a_stronger_rule_covers_a_colour_scale() {
    let fills = |scale: u32, format: u32| {
        let scene = with_rules(&format!(
            r#"<conditionalFormatting sqref="A1:C1"><cfRule type="colorScale" priority="{scale}"><colorScale><cfvo type="min"/><cfvo type="max"/><color rgb="FF000000"/><color rgb="FFFFFFFF"/></colorScale></cfRule>
<cfRule type="cellIs" dxfId="0" priority="{format}" operator="equal"><formula>30</formula></cfRule></conditionalFormatting>"#
        ));
        let cell = cell(&scene, 'C', 1);
        final_style(&scene, cell).fill.clone()
    };
    assert_eq!(fills(2, 1), solid(0xFFC7CE));
    assert_eq!(fills(1, 2), solid(0xFFFFFF));
}

const MERGED: &str = r#"<sheetData><row r="3"><c r="B3" t="str"><v>Wide</v></c><c r="C3"/><c r="D3" t="str"><v>Side</v></c></row>
<row r="5"><c r="B5" t="str"><v>Low</v></c><c r="D5"><v>2</v></c></row></sheetData><mergeCells><mergeCell ref="B3:C4"/><mergeCell ref="B3:C3"/><mergeCell ref="H1:H1"/></mergeCells>"#;

#[test]
fn the_table_of_a_sheet_links_to_its_section_and_its_cells() {
    let book = Book {
        hidden: true,
        sheets: &["<sheetData/>", MERGED],
        ..Book::default()
    };
    let (doc, scene) = book.read();
    assert_eq!(scene.sections().len(), 2);
    let section = sheet(&scene, 1);
    assert!(section.hidden);
    assert_eq!(
        section.grid.merges(),
        [CellRange::new(at('B', 3), at('C', 4))]
    );

    let linked = weavon_align::link(&scene, &doc, 1 << 20);
    assert!(linked.warnings().is_empty(), "{:?}", linked.warnings());
    let table = |linked: &weavon_align::Linked<'_, '_>| {
        let at = linked
            .nodes()
            .iter()
            .position(|node| matches!(node.node, NodeRef::Block(Block::Table(_))))
            .unwrap();
        linked.placed(TreeIx::new(at as u32)).unwrap().format
    };
    let source = table(&linked).source().unwrap();
    let Some(Attach::Sheet { section: id }) = scene.node(source).attach else {
        panic!("the table is attached to a sheet");
    };
    assert_eq!(scene.sheet(id).unwrap().name.as_str(), "Data 2");
    let shown = |row, col| {
        let index = scene.cell_source(source, PandocCell::new(row, col))?;
        Some(plain(&section.grid.cells()[index as usize]))
    };
    assert_eq!(shown(0, 0), Some("Wide"));
    assert_eq!(shown(0, 1), Some("Side"));
    assert_eq!(shown(1, 0), None);
    assert_eq!(shown(2, 0), Some("Low"));
    assert_eq!(shown(2, 1), None);
    assert_eq!(shown(2, 2), Some("2"));

    let mut filtered = doc.clone();
    filtered
        .blocks
        .insert(0, Block::Para(vec![Inline::Str("New".into())]));
    let linked = weavon_align::link(&scene, &filtered, 1 << 20);
    assert_eq!(table(&linked).source(), Some(source));
}

#[test]
fn the_document_is_the_same_with_and_without_the_scene() {
    let bytes = Book {
        styles: STYLES,
        strings: "<si><t>x y</t></si>",
        sheets: &[MERGED, r#"<sheetData><row r="1"><c r="A1" s="2"><v>45327</v></c><c r="B1" t="s"><v>0</v></c></row></sheetData>"#],
        ..Book::default()
    }
    .bytes();
    let mut plain = native();
    let mut capture = native();
    capture.set_capture_scene(true);
    assert_eq!(read(&bytes, &mut plain), read(&bytes, &mut capture));
    assert!(plain.scene().is_none() && capture.scene().is_some());

    let mut pandoc = Context::pure().with_compat(CompatMode::Pandoc);
    let mut asked = Context::pure().with_compat(CompatMode::Pandoc);
    asked.set_capture_scene(true);
    assert_eq!(read(&bytes, &mut pandoc), read(&bytes, &mut asked));
    assert!(asked.scene().is_none());
}

#[test]
fn a_scene_over_its_limit_leaves_the_document() {
    let header = "x&amp;B".repeat(10_000);
    let sheet = format!(
        r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><headerFooter><oddHeader>{header}</oddHeader></headerFooter>"#
    );
    let bytes = Book {
        sheets: &[&sheet],
        ..Book::default()
    }
    .bytes();
    let expected = read(&bytes, &mut native());
    for (limit, has_scene) in [(1 << 19, false), (1 << 24, true)] {
        let mut context = native();
        let mut limits = context.conversion_limits();
        limits.max_xml_memory = limit;
        context.set_conversion_limits(limits);
        context.set_capture_scene(true);
        assert_eq!(read(&bytes, &mut context), expected);
        assert_eq!(context.scene().is_some(), has_scene, "{limit}");
    }
}
