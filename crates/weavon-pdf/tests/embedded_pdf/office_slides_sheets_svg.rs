use super::*;
use weavon_scene::SceneContext as _;

#[path = "office_deck.rs"]
mod office_deck;

use weavon_scene::tree::{PandocCell, TreePath};
use weavon_scene::{
    Attach, Band, Bands, Border, BorderStyle, Breaks, CellPos, CellRange, CellValue, ColIx,
    ColorRef, ColumnWidth, DocSettings, Family, Fill, GridIndex as _, Length, Orientation,
    PageOrder, PageSetup, Paragraph, RowHeight, RowIx, Run, RunKind, SceneBuilder, Section,
    SectionKind, SheetCell, SheetGrid, SheetScaling, SheetSection, SheetStyle, Span,
};

fn svg_pdf(svg: &str) -> (Vec<u8>, Context) {
    let mut context = media_context(&[("art.svg", svg.as_bytes())]);
    let document = doc(&[], vec![Block::Para(vec![image("art.svg", "Art", &[])])]);
    let pdf = render_with(&document, &mut context);
    (pdf, context)
}

#[test]
fn svg_gradients_and_masks_are_native_shadings_and_soft_masks() {
    let (pdf, context) = svg_pdf(
        r##"<svg width="120" height="60"><defs>
<linearGradient id="l"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>
<radialGradient id="r"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#080"/></radialGradient>
<mask id="m"><rect width="120" height="60" fill="url(#w)"/></mask>
<linearGradient id="w"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs>
<rect width="50" height="50" fill="url(#l)"/>
<circle cx="80" cy="30" r="25" fill="none" stroke-width="4" stroke="url(#r)"/>
<rect x="50" width="60" height="50" fill="#048" mask="url(#m)"/></svg>"##,
    );
    let body = text(&pdf);
    assert!(body.contains("/ShadingType 2"), "a linear gradient");
    assert!(body.contains("/ShadingType 3"), "a radial gradient");
    assert!(body.contains("/SMask << /Type /Mask /S /Luminosity /G"));
    assert_eq!(codes(&context), [""; 0]);
}

#[test]
fn svg_shadows_and_data_images_become_image_objects_with_real_text() {
    let photo = png_rows(
        2,
        2,
        &[vec![255, 0, 0, 0, 255, 0], vec![0, 0, 255, 9, 9, 9]],
        0,
    );
    let svg = format!(
        r##"<svg width="120" height="60"><filter id="s"><feDropShadow dx="3" dy="3" stdDeviation="2"/></filter>
<filter id="b"><feGaussianBlur stdDeviation="1"/></filter>
<g filter="url(#s)"><rect width="50" height="30" fill="#c30"/><text x="5" y="20">Shadowed</text></g>
<text x="5" y="50" filter="url(#b)">Blurred</text>
<image x="70" y="5" width="40" height="40" href="data:image/png;base64,{}"/></svg>"##,
        weavon_archive::media::base64_encode(&photo)
    );
    let (pdf, context) = svg_pdf(&svg);
    let body = text(&pdf);
    assert!(body.contains("(Shadowed) Tj"), "the source keeps its text");
    assert!(!body.contains("(Blurred) Tj"), "a blur is an image");
    let images = body.matches("/Subtype /Image").count();
    assert_eq!(
        images, 5,
        "two filter results with alpha, and the PNG image"
    );
    assert_eq!(body.matches("/SMask ").count(), 2);
    assert_eq!(codes(&context), [""; 0]);
}

fn sheet_pdf(sheet: SheetSection) -> (Vec<u8>, Context) {
    let (doc, mut context) = workbook(sheet, vec![]);
    let pdf = render_with(&doc, &mut context);
    (pdf, context)
}

fn workbook(sheet: SheetSection, blocks: Vec<Block>) -> (Pandoc, Context) {
    let mut scene = SceneBuilder::new(Family::Xlsx, DocSettings::default(), 1 << 26);
    let kind = SectionKind::Sheet { sheet };
    let section = scene.end_section(Section::new(kind)).unwrap();
    for (block, index) in blocks.iter().zip(0..) {
        if matches!(block, Block::Table(_)) {
            let table = TreePath::top(index);
            let attach = Attach::Sheet { section };
            scene.attach(table.clone(), attach).unwrap();
            let cells = scene_cells(block).into_iter().zip(0..);
            for (cell, source) in cells {
                scene.attach_cell(table.clone(), cell, source).unwrap();
            }
        }
    }
    let doc = doc(&[], blocks);
    let built = scene.finish(&doc);
    assert!(built.faults.is_empty() && built.warnings.is_empty());
    let mut context = context_with_files(&[]);
    context.set_scene(Some(std::sync::Arc::new(built.scene)));
    (doc, context)
}

fn scene_cells(table: &Block) -> Vec<PandocCell> {
    let Block::Table(table) = table else {
        return Vec::new();
    };
    let rows = weavon_scene::tree::table_shape(table).into_iter().zip(0..);
    rows.flat_map(|(cells, row)| (0..cells).map(move |col| PandocCell::new(row, col)))
        .collect()
}

fn at(name: &str) -> CellPos {
    let (col, row) = name.split_at(1);
    let col = u32::from(col.as_bytes()[0] - b'A');
    let row: u32 = row.parse().unwrap();
    CellPos::new(RowIx::new(row - 1).unwrap(), ColIx::new(col).unwrap())
}

fn grid(rows: u32, cols: u8) -> SheetSection {
    let names = (1..=rows)
        .flat_map(|row| (0..cols).map(move |col| format!("{}{row}", char::from(b'A' + col))));
    sheet_of(names)
}

fn sheet_of(names: impl Iterator<Item = String>) -> SheetSection {
    let cells = names.map(|name| {
        let text = format!("{name}.").into();
        SheetCell::new(at(&name), CellValue::Text, text)
    });
    let mut sheet = SheetSection::default();
    sheet.grid = SheetGrid::from_source(cells.collect(), vec![]);
    sheet
}

fn cells_of_pages(pdf: &[u8]) -> Vec<Vec<String>> {
    let shown = |content: String| {
        let strings = content.split('(').skip(1);
        strings
            .filter_map(|part| Some(part.split_once(") Tj")?.0.to_owned()))
            .collect()
    };
    let pages: Vec<Vec<String>> = content_streams(pdf).into_iter().map(shown).collect();
    assert_eq!(pages.len(), page_count(pdf));
    pages
}

fn sheet_pages(sheet: SheetSection) -> Vec<Vec<String>> {
    let (pdf, context) = sheet_pdf(sheet);
    assert_eq!(codes(&context), [""; 0]);
    cells_of_pages(&pdf)
}

fn corners(pages: &[Vec<String>]) -> Vec<[&str; 2]> {
    pages
        .iter()
        .map(|page| {
            [
                page.first().unwrap().as_str(),
                page.last().unwrap().as_str(),
            ]
        })
        .collect()
}

#[test]
fn xlsx_to_pdf_prints_only_the_print_area() {
    let mut sheet = grid(5, 5);
    sheet.print_areas = vec![CellRange::new(at("B2"), at("C3"))];
    assert_eq!(sheet_pages(sheet), [["B2.", "C2.", "B3.", "C3."]]);
}

#[test]
fn xlsx_to_pdf_makes_a_wide_sheet_one_page_wide() {
    // The body of 7.1 inches holds 10 columns of 64 pixels.
    assert_eq!(
        corners(&sheet_pages(grid(3, 20))),
        [["A1.", "J3."], ["K1.", "T3."]]
    );
    let mut fit = grid(3, 20);
    fit.page.scaling = SheetScaling::Fit {
        width: std::num::NonZeroU16::new(1),
        height: None,
    };
    assert_eq!(corners(&sheet_pages(fit)), [["A1.", "T3."]]);
}

#[test]
fn xlsx_to_pdf_repeats_the_title_rows_and_the_title_columns() {
    let mut sheet = grid(60, 12);
    sheet.title_rows = Some(Span::new(at("A1").row, at("A1").row));
    sheet.title_cols = Some(Span::new(at("A1").col, at("A1").col));
    let pages = sheet_pages(sheet);
    assert_eq!(pages.len(), 4);
    for page in &pages {
        assert_eq!(page[0], "A1.", "the title cell is on each page");
    }
    let second = &pages[1];
    assert!(second.contains(&"B1.".to_owned()), "the title row");
    assert!(second.contains(&"A60.".to_owned()), "the title column");
    assert!(!second.contains(&"A2.".to_owned()));
}

#[test]
fn xlsx_to_pdf_starts_a_page_at_each_manual_break() {
    let sheet = |order| {
        let mut sheet = grid(4, 2);
        sheet.row_breaks = Breaks::from_source(vec![at("A3").row]);
        sheet.col_breaks = Breaks::from_source(vec![at("B1").col]);
        sheet.page.order = order;
        sheet
    };
    let [first, below] = [["A1.", "A2."], ["A3.", "A4."]];
    let [right, last] = [["B1.", "B2."], ["B3.", "B4."]];
    assert_eq!(
        sheet_pages(sheet(PageOrder::DownThenOver)),
        [first, below, right, last]
    );
    assert_eq!(
        sheet_pages(sheet(PageOrder::OverThenDown)),
        [first, right, below, last]
    );
}

#[test]
fn xlsx_to_pdf_skips_a_page_without_a_value() {
    let far = ["A1", "Z1", "A200"].map(str::to_owned);
    assert_eq!(
        sheet_pages(sheet_of(far.into_iter())),
        [["A1."], ["A200."], ["Z1."]]
    );
    assert_eq!(sheet_pages(SheetSection::default()), [[""; 0]]);
}

fn last_cell_of_the_grid() -> SheetSection {
    let last = CellPos::new(RowIx::new(1_048_575).unwrap(), ColIx::new(16_383).unwrap());
    let mut sheet = SheetSection::default();
    let cell = SheetCell::new(last, CellValue::Text, "Last.".to_owned().into());
    sheet.grid = SheetGrid::from_source(vec![cell], vec![]);
    sheet
}

#[test]
fn xlsx_to_pdf_prints_the_last_cell_of_each_sheet_of_a_workbook_before_the_deadline() {
    let mut scene = SceneBuilder::new(Family::Xlsx, DocSettings::default(), 1 << 26);
    for _ in 0..100 {
        let sheet = last_cell_of_the_grid();
        let section = Section::new(SectionKind::Sheet { sheet });
        scene.end_section(section).unwrap();
    }
    let doc = doc(&[], vec![]);
    let mut context = context_with_files(&[]);
    context.set_scene(Some(std::sync::Arc::new(scene.finish(&doc).scene)));
    context.set_deadline(Some(Instant::now() + std::time::Duration::from_secs(5)));
    let pdf = render_with(&doc, &mut context);
    assert_eq!(cells_of_pages(&pdf), vec![["Last."]; 100]);
}

#[test]
fn xlsx_to_pdf_refuses_rows_that_need_too_many_pages() {
    let mut sheet = last_cell_of_the_grid();
    sheet.default_height = RowHeight::Exact {
        length: Length::hundredth_points(4_000_000_000),
    };
    let (doc, mut context) = workbook(sheet, vec![]);
    let options = EmbeddedPdfOptions::default();
    let error = write_embedded_pdf(&doc, &options, &mut context).unwrap_err();
    let error = error.to_string();
    assert!(error.contains("needs more than"), "{error}");
}

fn hidden<I: weavon_scene::GridIndex, S: Default>(spans: &[(u32, u32)]) -> Bands<I, S> {
    let band = |&(first, last): &(u32, u32)| {
        let span = Span::new(I::new(first).unwrap(), I::new(last).unwrap());
        let mut band = Band::new(span, S::default());
        band.hidden = true;
        band
    };
    Bands::from_source(spans.iter().map(band).collect())
}

fn with_merges(names: &[&str], merges: &[(&str, &str)]) -> SheetSection {
    let mut sheet = sheet_of(names.iter().copied().map(str::to_owned));
    let merges = merges.iter().map(|(a, b)| CellRange::new(at(a), at(b)));
    sheet.grid = SheetGrid::from_source(sheet.grid.cells().to_vec(), merges.collect());
    sheet
}

fn irregular_rows(sheet: SheetSection) -> Option<String> {
    let (pdf, _) = sheet_pdf(sheet);
    let report = weavon_pdf::check_pdf_compliance(&pdf, weavon_pdf::ComplianceStandard::PdfUa1);
    let mut checks = report.checks.into_iter();
    let check = checks.find(|check| check.id == "pdfua.table_regularity");
    check
        .filter(|check| !check.passed)
        .map(|check| check.message)
}

#[test]
fn xlsx_to_pdf_gives_each_row_of_a_table_the_same_columns() {
    let far = sheet_of(["A1", "Z1", "A60"].map(str::to_owned).into_iter());
    assert_eq!(irregular_rows(far), None, "pages that are not a rectangle");

    let mut sheet = with_merges(&["A1", "A2", "B2", "C2"], &[("A1", "C1")]);
    sheet.columns = hidden(&[(1, 1)]);
    assert_eq!(irregular_rows(sheet), None, "a hidden column in a merge");

    let area = CellRange::new(at("A1"), at("B2"));
    let mut sheet = with_merges(&["A1", "A2", "B2"], &[("A1", "D1")]);
    sheet.print_areas = vec![area];
    assert_eq!(irregular_rows(sheet), None, "a merge wider than the area");

    let mut sheet = with_merges(&["A1", "B1", "B2"], &[("A1", "A4")]);
    sheet.print_areas = vec![area];
    assert_eq!(irregular_rows(sheet), None, "a merge higher than the area");

    let sheet = with_merges(&["A1", "A3", "B3"], &[("A1", "B2")]);
    assert_eq!(irregular_rows(sheet), None, "a merge covers a full row");

    let cell = |row, col| {
        let pos = CellPos::new(RowIx::new(row).unwrap(), ColIx::new(col).unwrap());
        SheetCell::new(pos, CellValue::Text, "x".to_owned().into())
    };
    let mut sheet = SheetSection::default();
    let cells = vec![cell(0, 0), cell(200, 30), cell(399, 59)];
    sheet.grid = SheetGrid::from_source(cells, vec![]);
    let one = std::num::NonZeroU16::new(1);
    (sheet.page.scaling, sheet.page.gridlines) = (
        SheetScaling::Fit {
            width: one,
            height: one,
        },
        true,
    );
    assert_eq!(irregular_rows(sheet), None, "many cells on one page");
}

#[test]
fn xlsx_to_pdf_tags_only_the_part_of_a_page_that_has_cells() {
    let tags = |sheet| {
        let (pdf, _) = sheet_pdf(sheet);
        let body = text(&pdf);
        ["TR", "TH", "TD"].map(|tag| body.matches(&format!("/S /{tag}")).count())
    };
    assert_eq!(tags(last_cell_of_the_grid()), [1, 0, 1]);
    let sheet = || sheet_of(["B2", "D3"].map(str::to_owned).into_iter());
    assert_eq!(tags(sheet()), [2, 0, 6]);
    let mut area = sheet();
    area.print_areas = vec![CellRange::new(at("A1"), at("E4"))];
    assert_eq!(tags(area), [2, 0, 10], "each column of the print area");

    let cells = ["A1", "C1", "Z1", "B200"].map(str::to_owned);
    let mut titles = sheet_of(cells.into_iter());
    titles.title_rows = Some(Span::new(at("A1").row, at("A1").row));
    let [rows, headers, _] = tags(titles);
    assert_eq!(rows, 3, "the title row of two tables, and the last row");
    assert_eq!(headers, (10 + 6) + 10, "each column of the printed pages");
}

#[test]
fn xlsx_to_pdf_gives_generated_sheets_regular_tables() {
    let mut state = 1_u32;
    let mut pick = |values: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) % values
    };
    for case in 0..150 {
        let mut place = |far: bool| {
            let (rows, cols) = if far { (130, 26) } else { (8, 6) };
            CellPos::new(
                RowIx::new(pick(rows)).unwrap(),
                ColIx::new(pick(cols)).unwrap(),
            )
        };
        let merges = (0..4).map(|n| CellRange::new(place(false), place(n == 0)));
        let merges: Vec<CellRange> = merges.collect();
        let cells = (0..12).map(|n| {
            let text = format!("{n}.").into();
            SheetCell::new(place(n % 4 == 0), CellValue::Text, text)
        });
        let mut sheet = SheetSection::default();
        let valid = SheetGrid::from_source(cells.collect(), merges);
        sheet.grid = SheetGrid::from_source(valid.cells().to_vec(), valid.merges().to_vec());
        let (first, last) = (pick(8), pick(8));
        sheet.rows = hidden(&[(first, first + pick(3))]);
        sheet.columns = hidden(&[(last, last + pick(2))]);
        if pick(3) == 0 {
            sheet.print_areas = vec![CellRange::new(
                CellPos::new(RowIx::new(pick(6)).unwrap(), ColIx::new(pick(4)).unwrap()),
                CellPos::new(RowIx::new(pick(90)).unwrap(), ColIx::new(pick(20)).unwrap()),
            )];
        }
        if pick(3) == 0 {
            let first = pick(4);
            let span = (RowIx::new(first).unwrap(), RowIx::new(first + 1).unwrap());
            sheet.title_rows = Some(Span::new(span.0, span.1));
        }
        if pick(3) == 0 {
            let first = pick(3);
            let span = (ColIx::new(first).unwrap(), ColIx::new(first + 1).unwrap());
            sheet.title_cols = Some(Span::new(span.0, span.1));
        }
        if pick(2) == 0 {
            sheet.page.order = PageOrder::OverThenDown;
        }
        let shown = format!("{sheet:?}");
        assert_eq!(irregular_rows(sheet), None, "case {case}: {shown}");
    }
}

#[test]
fn xlsx_to_pdf_keeps_the_text_of_a_merge_with_a_hidden_first_cell() {
    let mut sheet = with_merges(&["A1", "B2", "A4", "D4"], &[("B2", "D3")]);
    sheet.columns = hidden(&[(1, 1)]);
    sheet.rows = hidden(&[(1, 1)]);
    assert_eq!(sheet_pages(sheet), [["A1.", "B2.", "A4.", "D4."]]);
}

#[test]
fn xlsx_to_pdf_does_not_print_the_text_of_a_hidden_column() {
    let pos = |row, col| CellPos::new(RowIx::new(row).unwrap(), ColIx::new(col).unwrap());
    let long = "Hidden text that is wider than its column.";
    let cell = |pos, text: &str| SheetCell::new(pos, CellValue::Text, text.to_owned().into());
    let cells = vec![
        cell(pos(0, 0), "First."),
        cell(pos(1, 9), long),
        cell(pos(2, 11), "Last."),
    ];
    let mut sheet = SheetSection::default();
    sheet.grid = SheetGrid::from_source(cells, vec![]);
    sheet.columns = hidden(&[(9, 9)]);
    sheet.col_breaks = Breaks::from_source(vec![ColIx::new(10).unwrap()]);
    assert_eq!(sheet_pages(sheet), [["First."], ["Last."]]);
}

#[test]
fn xlsx_to_pdf_keeps_the_text_of_a_merge_on_its_page() {
    let texts = [("A1", "First.".repeat(20)), ("D2", "Last.".to_owned())];
    let cells = texts.map(|(name, text)| SheetCell::new(at(name), CellValue::Text, text.into()));
    let mut sheet = SheetSection::default();
    let merge = CellRange::new(at("A1"), at("B1"));
    sheet.grid = SheetGrid::from_source(cells.to_vec(), vec![merge]);
    sheet.col_breaks = Breaks::from_source(vec![at("D1").col]);
    assert_eq!(sheet_pages(sheet)[1..], [["Last."]]);
}

#[test]
fn xlsx_to_pdf_gives_the_same_file_each_time() {
    let sheet = || {
        let merges = [("A1", "B2"), ("C1", "D2"), ("A4", "B5"), ("C4", "D5")];
        let mut sheet = with_merges(&["A1", "C1", "A4", "C4", "A7"], &merges);
        sheet.page.gridlines = true;
        sheet
    };
    let content = || content_streams(&sheet_pdf(sheet()).0);
    let first = content();
    assert!((0..8).all(|_| content() == first));
}

#[test]
fn xlsx_to_pdf_refuses_a_page_with_too_many_cells() {
    let mut sheet = last_cell_of_the_grid();
    sheet.default_height = RowHeight::Exact {
        length: Length::hundredth_points(1),
    };
    let scale = weavon_scene::Scale::new(10_000).unwrap();
    sheet.page.scaling = SheetScaling::Scale { scale };
    let (doc, mut context) = workbook(sheet, vec![]);
    let options = EmbeddedPdfOptions::default();
    let error = write_embedded_pdf(&doc, &options, &mut context).unwrap_err();
    assert!(error.to_string().contains("too many cells"), "{error}");
}

fn limited_pdf(
    seconds: u64,
    sheets: usize,
    sheet: impl Fn(&mut SceneBuilder) -> SheetSection,
) -> Result<Vec<u8>, String> {
    let mut scene = SceneBuilder::new(Family::Xlsx, DocSettings::default(), 1 << 26);
    for _ in 0..sheets {
        let sheet = sheet(&mut scene);
        let section = Section::new(SectionKind::Sheet { sheet });
        scene.end_section(section).unwrap();
    }
    let doc = doc(&[], vec![]);
    let mut context = context_with_files(&[]);
    context.set_scene(Some(std::sync::Arc::new(scene.finish(&doc).scene)));
    context.set_deadline(Some(
        Instant::now() + std::time::Duration::from_secs(seconds),
    ));
    let options = EmbeddedPdfOptions::default();
    write_embedded_pdf(&doc, &options, &mut context).map_err(|error| error.to_string())
}

fn place(row: u32, col: u32) -> CellPos {
    CellPos::new(RowIx::new(row).unwrap(), ColIx::new(col).unwrap())
}

fn on_one_page(cells: impl Iterator<Item = (u32, u32)>) -> SheetSection {
    let text = || "x".to_owned().into();
    let cells = cells.map(|(row, col)| SheetCell::new(place(row, col), CellValue::Text, text()));
    let mut sheet = SheetSection::default();
    sheet.grid = SheetGrid::from_source(cells.collect(), vec![]);
    let one = std::num::NonZeroU16::new(1);
    sheet.page.scaling = SheetScaling::Fit {
        width: one,
        height: one,
    };
    sheet
}

fn with_tiny_cells(mut sheet: SheetSection) -> SheetSection {
    sheet.default_height = RowHeight::Exact {
        length: Length::hundredth_points(50),
    };
    sheet.default_width = ColumnWidth::Abs {
        length: Length::hundredth_points(50),
    };
    sheet
}

#[test]
fn xlsx_to_pdf_keeps_the_tags_of_many_pages_below_the_limit_of_the_check() {
    let corners = [(0, 0), (198, 95)];
    let area = CellRange::new(place(0, 0), place(199, 99));
    let areas = |count| {
        let mut sheet = on_one_page(corners.into_iter());
        sheet.print_areas = vec![area; count];
        sheet
    };
    let documents = [
        (
            "two cells in each sheet",
            limited_pdf(60, 6, |_| on_one_page(corners.into_iter())),
        ),
        ("equal print areas", limited_pdf(60, 1, |_| areas(500))),
        (
            "one cell in each row and column",
            limited_pdf(60, 6, |_| on_one_page((0..140).map(|n| (n, n)))),
        ),
        (
            "one cell in the middle of each row",
            limited_pdf(60, 1, |_| {
                let corner = [(0, 0), (0, 2)].into_iter();
                let mut sheet = on_one_page(corner.chain((1..15_000).map(|row| (row, 1))));
                sheet.default_height = RowHeight::Exact {
                    length: Length::points(1),
                };
                sheet
            }),
        ),
    ];
    for (name, pdf) in documents {
        let pdf = pdf.unwrap_or_else(|error| panic!("{name}: {error}"));
        let ua = weavon_pdf::ComplianceStandard::PdfUa1;
        let report = weavon_pdf::check_pdf_compliance(&pdf, ua);
        let checks = report.checks.into_iter();
        let failed = checks.filter(|check| !check.passed && check.message.contains("table"));
        let failed: Vec<String> = failed.map(|check| check.message).collect();
        assert_eq!(failed, [""; 0], "{name}");
    }
}

#[test]
fn xlsx_to_pdf_prints_equal_print_areas_before_the_deadline() {
    let pdf = limited_pdf(5, 1, |_| {
        let mut sheet = with_tiny_cells(on_one_page([(0, 0)].into_iter()));
        sheet.print_areas = vec![CellRange::new(place(0, 0), place(998, 1023)); 500];
        sheet
    });
    assert_eq!(pdf.map(|pdf| page_count(&pdf)), Ok(500));
}

#[test]
fn xlsx_to_pdf_refuses_a_page_with_too_many_headings() {
    let pdf = limited_pdf(5, 1, |_| {
        let mut sheet = with_tiny_cells(on_one_page([(0, 0)].into_iter()));
        sheet.default_height = RowHeight::Exact {
            length: Length::hundredth_points(1),
        };
        sheet.page.headings = true;
        sheet.print_areas = vec![CellRange::new(place(0, 0), place(499_999, 0))];
        sheet
    });
    let error = pdf.unwrap_err();
    assert!(error.contains("too many cells on its pages"), "{error}");
}

fn striped_columns(scene: &mut SceneBuilder, columns: u32) -> Bands<ColIx, ColumnWidth> {
    let font = scene.current_defaults().run;
    let styles = [[255, 0, 0], [0, 255, 0]].map(|[r, g, b]| {
        let mut style = SheetStyle::new(font);
        let color = weavon_scene::Color::rgb(r, g, b);
        style.fill = Some(Fill::solid(ColorRef::Rgb { color }));
        scene.sheet_style(style).unwrap()
    });
    let bands = (0..columns).map(|col| {
        let col_ix = ColIx::new(col).unwrap();
        let mut band = Band::new(Span::new(col_ix, col_ix), ColumnWidth::Default);
        band.style = Some(styles[col as usize % 2]);
        band
    });
    Bands::from_source(bands.collect())
}

#[test]
fn xlsx_to_pdf_joins_the_fills_of_each_column_before_the_deadline() {
    let pdf = limited_pdf(5, 1, |scene| {
        let mut sheet = with_tiny_cells(on_one_page([(0, 0)].into_iter()));
        sheet.columns = striped_columns(scene, 1_000);
        sheet.print_areas = vec![CellRange::new(place(0, 0), place(999, 999)); 4];
        sheet
    });
    let pages = content_streams(&pdf.unwrap());
    let fills: Vec<usize> = pages
        .iter()
        .map(|page| page.matches(" re").count())
        .collect();
    assert_eq!(fills, [1_000; 4]);
}

fn checked(scene: &mut SceneBuilder, rows: u32, columns: u32, areas: usize) -> SheetSection {
    let mut sheet = with_tiny_cells(on_one_page([(0, 0)].into_iter()));
    sheet.columns = striped_columns(scene, columns);
    let color = weavon_scene::Color::rgb(0, 0, 255);
    let mut style = SheetStyle::new(scene.current_defaults().run);
    style.fill = Some(Fill::solid(ColorRef::Rgb { color }));
    let style = scene.sheet_style(style).unwrap();
    let bands = (0..rows).step_by(2).map(|row| {
        let row = RowIx::new(row).unwrap();
        let mut band = Band::new(Span::new(row, row), RowHeight::default());
        band.style = Some(style);
        band
    });
    sheet.rows = Bands::from_source(bands.collect());
    sheet.print_areas = vec![CellRange::new(place(0, 0), place(rows - 1, columns - 1)); areas];
    sheet
}

#[test]
fn xlsx_to_pdf_limits_the_fills_of_all_pages_together() {
    let pdf = limited_pdf(60, 1, |scene| checked(scene, 10, 20, 3));
    let pages = content_streams(&pdf.unwrap());
    let fills = pages.iter().map(|page| page.matches(" re").count());
    assert_eq!(fills.collect::<Vec<_>>(), [5 + 5 * 20; 3]);

    for (sheets, rows, columns, areas) in
        [(1, 100, 1_000, 10), (10, 100, 1_000, 1), (1, 40, 60, 1_000)]
    {
        let pdf = limited_pdf(60, sheets, |scene| checked(scene, rows, columns, areas));
        assert_too_many_cells(pdf);
    }
}

fn assert_too_many_cells(pdf: Result<Vec<u8>, String>) {
    let error = pdf.map(|pdf| page_count(&pdf)).unwrap_err();
    assert!(error.contains("too many cells on its pages"), "{error}");
}

#[test]
fn xlsx_to_pdf_limits_the_dots_of_all_borders_together() {
    let dotted = |pages: usize| {
        limited_pdf(60, 1, |scene| {
            let mut sheet = on_one_page([(0, 0)].into_iter());
            let mut style = SheetStyle::new(scene.current_defaults().run);
            let mut border = Border::default();
            border.style = BorderStyle::Dotted;
            border.width = Length::hundredth_points(20);
            style.borders.start = Some(border);
            let style = scene.sheet_style(style).unwrap();
            let all = Span::new(ColIx::default(), ColIx::new(99).unwrap());
            let mut band = Band::new(
                all,
                ColumnWidth::Abs {
                    length: Length::points(4),
                },
            );
            band.style = Some(style);
            sheet.columns = Bands::from_source(vec![band]);
            sheet.print_areas = vec![CellRange::new(place(0, 0), place(39, 99)); pages];
            sheet
        })
    };
    assert_eq!(dotted(2).map(|pdf| page_count(&pdf)), Ok(2));
    assert_too_many_cells(dotted(20));
}

#[test]
fn xlsx_to_pdf_limits_the_header_text_of_all_pages_together() {
    let header = |pages: usize, numbered: bool| {
        limited_pdf(60, 1, |scene| {
            let mut sheet = on_one_page([(0, 0)].into_iter());
            let format = scene.current_defaults();
            let mut para = Paragraph::new(format.para, format.run);
            let text = || RunKind::Text { text: "x".into() };
            para.runs = (0..2_000).map(|_| Run::new(text(), format.run)).collect();
            if numbered {
                let instruction = "PAGE".into();
                let kind = weavon_scene::FieldKind::Page;
                let begin = RunKind::FieldBegin { instruction, kind };
                para.runs
                    .extend([begin, RunKind::FieldEnd].map(|kind| Run::new(kind, format.run)));
            }
            let story = scene.header().unwrap();
            scene.para(story, para).unwrap();
            sheet.page.headers.center.default = Some(story);
            sheet.print_areas = vec![CellRange::new(place(0, 0), place(0, 0)); pages];
            sheet
        })
    };
    let pages = |count, numbered| header(count, numbered).map(|pdf| page_count(&pdf));
    assert_eq!(pages(2, true), Ok(2));
    assert_eq!(pages(100, false), Ok(100));
    assert_too_many_cells(header(100, true));
}

fn bordered(scene: &mut SceneBuilder, width: u16) -> weavon_scene::SheetStyleId {
    let mut border = Border::default();
    border.width = Length::points(width);
    let mut style = SheetStyle::new(scene.current_defaults().run);
    let borders = &mut style.borders;
    for side in [
        &mut borders.top,
        &mut borders.bottom,
        &mut borders.start,
        &mut borders.end,
    ] {
        *side = Some(border);
    }
    scene.sheet_style(style).unwrap()
}

fn lines(page: &str, width: u16) -> usize {
    page.matches(&format!(" RG {width} w ")).count()
}

#[test]
fn xlsx_to_pdf_draws_the_heavier_border_of_two_cells_and_joins_equal_borders() {
    let pdf = limited_pdf(5, 1, |scene| {
        let mut sheet = sheet_of(["A1"].map(str::to_owned).into_iter());
        let mut cells = sheet.grid.cells().to_vec();
        let mut cell = SheetCell::new(place(1, 1), CellValue::Blank, String::new().into());
        cell.style = Some(bordered(scene, 3));
        cells.push(cell);
        sheet.grid = SheetGrid::from_source(cells, vec![]);
        let all = Span::new(ColIx::new(0).unwrap(), ColIx::new(2).unwrap());
        let mut band = Band::new(all, ColumnWidth::Default);
        band.style = Some(bordered(scene, 1));
        sheet.columns = Bands::from_source(vec![band]);
        sheet.print_areas = vec![CellRange::new(place(0, 0), place(2, 2))];
        sheet
    });
    let page = content_streams(&pdf.unwrap()).remove(0);
    let (whole_lines, lines_with_the_thick_cell) = (2, 2);
    let thin = 2 * (whole_lines + 2 * lines_with_the_thick_cell);
    assert_eq!([lines(&page, 1), lines(&page, 3)], [thin, 4], "{page}");
}

#[test]
fn xlsx_to_pdf_draws_the_borders_of_the_merges_around_the_print_area() {
    let pdf = limited_pdf(5, 1, |scene| {
        let mut sheet = sheet_of(["B2"].map(str::to_owned).into_iter());
        let mut cells = sheet.grid.cells().to_vec();
        let merges = [
            ((0, 0), (0, 1)),
            ((0, 2), (1, 3)),
            ((1, 0), (3, 0)),
            ((2, 1), (3, 2)),
        ];
        let merges = merges.map(|((row, col), (last_row, last_col))| {
            CellRange::new(place(row, col), place(last_row, last_col))
        });
        for merge in merges {
            let pos = merge.first();
            let mut cell = SheetCell::new(pos, CellValue::Blank, String::new().into());
            cell.style = Some(bordered(scene, 3));
            cells.push(cell);
        }
        sheet.grid = SheetGrid::from_source(cells, merges.to_vec());
        sheet.print_areas = vec![CellRange::new(place(1, 1), place(1, 1))];
        sheet
    });
    let page = content_streams(&pdf.unwrap()).remove(0);
    assert_eq!(lines(&page, 3), 4, "{page}");
}

#[test]
fn xlsx_to_pdf_skips_the_hidden_rows_of_a_page_before_the_deadline() {
    let mut sheet = last_cell_of_the_grid();
    let mut cells = sheet.grid.cells().to_vec();
    cells.push(SheetCell::new(
        at("A1"),
        CellValue::Text,
        "First.".to_owned().into(),
    ));
    sheet.grid = SheetGrid::from_source(cells, vec![CellRange::new(at("B1"), at("B2"))]);
    sheet.rows = hidden(&[(1, 1_048_574)]);
    sheet.columns = hidden(&[(1, 16_382)]);
    sheet.print_areas = vec![CellRange::new(CellPos::default(), sheet.grid.cells()[1].pos); 4];
    let (doc, mut context) = workbook(sheet, vec![]);
    context.set_deadline(Some(Instant::now() + std::time::Duration::from_secs(5)));
    let pdf = render_with(&doc, &mut context);
    assert_eq!(cells_of_pages(&pdf), vec![["First.", "Last."]; 4]);
}

#[test]
fn xlsx_to_pdf_draws_gridlines_only_when_the_sheet_prints_them() {
    let lines = |gridlines: bool| {
        let mut sheet = grid(3, 2);
        sheet.page.gridlines = gridlines;
        content_streams(&sheet_pdf(sheet).0)[0]
            .matches(" l ")
            .count()
    };
    assert_eq!(lines(false), 0);
    assert!(lines(true) >= 7);
}

#[test]
fn xlsx_to_pdf_keeps_the_link_of_a_cell() {
    let plain = |text: &str| vec![Block::Plain(words(text))];
    let linked = vec![Block::Plain(vec![link("https://weavon.org/", "B2.")])];
    let rows = vec![vec![plain("A1."), plain("B1.")], vec![plain("A2."), linked]];
    let (doc, mut context) = workbook(grid(2, 2), vec![table_of(vec![], rows)]);
    let body = text(&render_with(&doc, &mut context));
    assert_eq!(body.matches("/URI (https://weavon.org/)").count(), 1);
    assert_eq!(body.matches("/S /Link ").count(), 1);
}

#[test]
fn xlsx_to_pdf_uses_the_document_flow_after_a_change_or_with_page_options() {
    let source = || {
        let mut sheet = grid(2, 2);
        let setup = PageSetup::default();
        let size = setup.size();
        let size = weavon_scene::PageSize::new(size.height, size.width);
        sheet.page.setup = PageSetup::new(size, *setup.margins(), Orientation::Landscape);
        workbook(sheet, vec![para("A1.")])
    };
    let landscape = |pdf: &[u8]| text(pdf).contains("/MediaBox [0 0 792 612]");

    let (doc, mut context) = source();
    assert!(landscape(&render_with(&doc, &mut context)));

    let (mut changed, mut context) = source();
    changed.blocks.push(para("Added by a filter"));
    let pdf = render_with(&changed, &mut context);
    assert!(!landscape(&pdf));
    assert!(extracted_text(&pdf).contains("Added by a filter"));

    let (mut sized, mut context) = source();
    sized.meta.insert("papersize", meta_text("a5"));
    assert!(!landscape(&render_with(&sized, &mut context)));
}

#[test]
fn a_slide_deck_becomes_one_tagged_page_for_each_shown_slide() {
    let (doc, scene) = office_deck::deck();
    let mut context = media_context(&[("photo.jpg", RGB_JPEG)]).with_compat(CompatMode::Native);
    context.set_scene(Some(scene));
    let pdf = render_with(&doc, &mut context);
    assert_eq!(codes(&context), [""; 0]);
    let body = text(&pdf);
    assert_eq!(body.matches("/MediaBox [0 0 960 540]").count(), 3);
    assert!(!body.contains("(Hidden) Tj"));
    assert!(body.contains("/ShadingType 2") && body.contains("/ShadingType 3"));
    assert!(body.contains("/URI (https://weavon.org)"));
    for (tag, count) in [("H1", 3), ("Table", 1), ("TH", 3), ("TD", 9)] {
        let found = body.matches(&format!("/S /{tag}")).count();
        assert_eq!(found, count, "{tag}");
    }
    let pages = content_streams(&pdf);
    for (page, number) in pages.iter().zip(1..) {
        assert!(page.contains(&format!("(Slide {number}) Tj")));
    }
}
