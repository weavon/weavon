use std::num::NonZeroU32;

use weavon_archive::zip::{ArchiveLimits, ArchiveOverlay};
use weavon_core::Limits;
use weavon_core::locator::{Cell, ColNo, PageNo, RowNo};

use super::{
    check_formulas, child, embedded_workbook, entry_text, names, read_chart, sales_spec,
    sheet_cells, two_sheet_workbook, two_slide_deck, xml,
};
use crate::SheetValue;
use crate::charts::{ChartFrame, embed_pptx_chart, embed_xlsx_chart};
use crate::edit::EditOptions;

fn at(col: u16, row: u32) -> Cell {
    Cell {
        col: ColNo::new(col).unwrap(),
        row: RowNo::new(row).unwrap(),
    }
}

fn page(number: u32) -> PageNo {
    PageNo::new(number).unwrap()
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|text| (*text).to_owned()).collect()
}

/// The `a:off` and `a:ext` values of each chart frame of a slide.
fn frames(slide: &str) -> Vec<(String, [u64; 4])> {
    let root = xml(slide);
    let tree = child(&root, &["cSld", "spTree"]).unwrap();
    tree.children_local("graphicFrame")
        .map(|frame| {
            let id = child(frame, &["nvGraphicFramePr", "cNvPr"])
                .and_then(|pr| pr.attr_unqualified("id"))
                .unwrap()
                .to_owned();
            let number = |path: &[&str], name: &str| -> u64 {
                child(frame, path)
                    .and_then(|el| el.attr_unqualified(name))
                    .unwrap()
                    .parse()
                    .unwrap()
            };
            let box_ = [
                number(&["xfrm", "off"], "x"),
                number(&["xfrm", "off"], "y"),
                number(&["xfrm", "ext"], "cx"),
                number(&["xfrm", "ext"], "cy"),
            ];
            (id, box_)
        })
        .collect()
}

#[test]
fn a_chart_joins_a_slide_of_an_existing_deck() {
    let deck = two_slide_deck();
    let before = names(&deck);
    let outcome = embed_pptx_chart(
        &deck,
        page(2),
        None,
        &sales_spec(),
        &EditOptions::new("deck.pptx"),
    )
    .unwrap();
    assert_eq!(
        outcome.touched_parts(),
        strings(&[
            "[Content_Types].xml",
            "ppt/slides/_rels/slide2.xml.rels",
            "ppt/slides/slide2.xml",
            "ppt/embeddings/Microsoft_Excel_Worksheet1.xlsx",
            "ppt/charts/chart1.xml",
            "ppt/charts/_rels/chart1.xml.rels",
        ])
    );
    assert_eq!(outcome.untouched_entries(), before.len() - 3);
    let bytes = outcome.bytes();
    let presentation = xml(&entry_text(bytes, "ppt/presentation.xml"));
    let size = child(&presentation, &["sldSz"]).unwrap();
    let side = |name| -> u64 { size.attr_unqualified(name).unwrap().parse().unwrap() };
    let (cx, cy) = (side("cx"), side("cy"));
    let shapes = frames(&entry_text(bytes, "ppt/slides/slide2.xml"));
    assert_eq!(shapes.len(), 1);
    assert_eq!(shapes[0].1, [cx / 12, cy / 6, cx / 12 * 10, cy / 3 * 2]);
    assert!(frames(&entry_text(bytes, "ppt/slides/slide1.xml")).is_empty());
    let chart = read_chart(&entry_text(bytes, "ppt/charts/chart1.xml"));
    assert_eq!(chart.title.as_deref(), Some("Sales"));
    check_formulas(
        &chart,
        &embedded_workbook(bytes, "ppt/charts/chart1.xml"),
        "Sheet1",
    );
}

#[test]
fn a_slide_size_past_the_range_of_u64_math_gives_a_clamped_frame() {
    let deck = two_slide_deck();
    let text = entry_text(&deck, "ppt/presentation.xml").replace(
        r#"<p:sldSz cx="9144000""#,
        r#"<p:sldSz cx="18446744073709551615""#,
    );
    assert!(text.contains("18446744073709551615"));
    let mut overlay = ArchiveOverlay::open(&deck, ArchiveLimits::default()).unwrap();
    overlay
        .replace("ppt/presentation.xml", text.into_bytes())
        .unwrap();
    let deck = overlay.write().unwrap().bytes;
    let options = EditOptions::new("deck.pptx");
    let outcome = embed_pptx_chart(&deck, page(1), None, &sales_spec(), &options).unwrap();
    let shapes = frames(&entry_text(outcome.bytes(), "ppt/slides/slide1.xml"));
    let max = u64::from(u32::MAX);
    let cy = 6_858_000;
    assert_eq!(shapes.len(), 1);
    assert_eq!(shapes[0].1, [max, cy / 6, max, cy / 3 * 2]);
}

#[test]
fn a_second_chart_on_a_slide_gets_new_ids_and_part_numbers() {
    let options = EditOptions::new("deck.pptx");
    let first = embed_pptx_chart(&two_slide_deck(), page(1), None, &sales_spec(), &options)
        .unwrap()
        .into_bytes();
    let frame = ChartFrame::new(
        100,
        200,
        NonZeroU32::new(3_000_000).unwrap(),
        NonZeroU32::new(2_000_000).unwrap(),
    );
    let mut spec = sales_spec();
    spec.title = Some("Second".to_owned());
    let outcome = embed_pptx_chart(&first, page(1), Some(frame), &spec, &options).unwrap();
    assert_eq!(
        outcome.touched_parts(),
        strings(&[
            "[Content_Types].xml",
            "ppt/slides/_rels/slide1.xml.rels",
            "ppt/slides/slide1.xml",
            "ppt/embeddings/Microsoft_Excel_Worksheet2.xlsx",
            "ppt/charts/chart2.xml",
            "ppt/charts/_rels/chart2.xml.rels",
        ])
    );
    let bytes = outcome.bytes();
    let shapes = frames(&entry_text(bytes, "ppt/slides/slide1.xml"));
    assert_eq!(shapes.len(), 2);
    assert_ne!(shapes[0].0, shapes[1].0);
    assert_eq!(shapes[1].1, [100, 200, 3_000_000, 2_000_000]);
    let rels = xml(&entry_text(bytes, "ppt/slides/_rels/slide1.xml.rels"));
    let charts: Vec<(&str, &str)> = rels
        .children_local("Relationship")
        .filter(|rel| {
            rel.attr_unqualified("Type")
                .is_some_and(|t| t.ends_with("/chart"))
        })
        .map(|rel| {
            (
                rel.attr_unqualified("Id").unwrap(),
                rel.attr_unqualified("Target").unwrap(),
            )
        })
        .collect();
    assert_eq!(charts.len(), 2);
    assert_ne!(charts[0].0, charts[1].0);
    assert_eq!(
        [charts[0].1, charts[1].1],
        ["../charts/chart1.xml", "../charts/chart2.xml"]
    );
    let second = read_chart(&entry_text(bytes, "ppt/charts/chart2.xml"));
    assert_eq!(second.title.as_deref(), Some("Second"));
    check_formulas(
        &second,
        &embedded_workbook(bytes, "ppt/charts/chart2.xml"),
        "Sheet1",
    );
}

#[test]
fn a_chart_joins_a_sheet_of_an_existing_workbook() {
    let book = two_sheet_workbook(false);
    let outcome = embed_xlsx_chart(
        &book,
        "Data",
        at(3, 3),
        &sales_spec(),
        &EditOptions::new("book.xlsx"),
    )
    .unwrap();
    assert_eq!(
        outcome.touched_parts(),
        strings(&[
            "[Content_Types].xml",
            "xl/worksheets/sheet2.xml",
            "xl/charts/chart1.xml",
            "xl/drawings/drawing1.xml",
            "xl/drawings/_rels/drawing1.xml.rels",
            "xl/worksheets/_rels/sheet2.xml.rels",
        ])
    );
    assert_eq!(outcome.untouched_entries(), names(&book).len() - 2);
    let bytes = outcome.bytes();
    let chart = read_chart(&entry_text(bytes, "xl/charts/chart1.xml"));
    check_formulas(&chart, bytes, "Data");
    assert_eq!(chart.series[0].name_ref, "Data!$D$3");
    assert_eq!(
        chart.series[0].category_ref.as_deref(),
        Some("Data!$C$4:$C$6")
    );
    let cells = sheet_cells(bytes, "Data");
    assert_eq!(cells[0][0], SheetValue::String("Title".to_owned()));
    assert_eq!(cells[2][2], SheetValue::Empty);
    let summary = sheet_cells(bytes, "Summary");
    assert_eq!(summary[1][0], SheetValue::String("Note".to_owned()));
    let drawing = xml(&entry_text(bytes, "xl/drawings/drawing1.xml"));
    let anchor = child(&drawing, &["twoCellAnchor", "from"]).unwrap();
    let number = |name| child(anchor, &[name]).unwrap().text().to_string();
    assert_eq!(
        (number("col"), number("row")),
        ("6".to_owned(), "2".to_owned())
    );
    let sheet = entry_text(bytes, "xl/worksheets/sheet2.xml");
    let drawing_at = sheet.find("<drawing ").unwrap();
    assert!(sheet.find("<pageMargins").unwrap() < drawing_at);
    assert!(drawing_at < sheet.find("<extLst").unwrap());
}

#[test]
fn a_second_chart_on_a_sheet_joins_its_drawing() {
    let options = EditOptions::new("book.xlsx");
    let first = embed_xlsx_chart(
        &two_sheet_workbook(false),
        "Data",
        at(3, 3),
        &sales_spec(),
        &options,
    )
    .unwrap()
    .into_bytes();
    let outcome = embed_xlsx_chart(&first, "data", at(3, 20), &sales_spec(), &options).unwrap();
    assert_eq!(
        outcome.touched_parts(),
        strings(&[
            "[Content_Types].xml",
            "xl/worksheets/sheet2.xml",
            "xl/drawings/drawing1.xml",
            "xl/drawings/_rels/drawing1.xml.rels",
            "xl/charts/chart2.xml",
        ])
    );
    let bytes = outcome.bytes();
    let drawing = xml(&entry_text(bytes, "xl/drawings/drawing1.xml"));
    let ids: Vec<&str> = drawing
        .children_local("twoCellAnchor")
        .map(|anchor| {
            child(anchor, &["graphicFrame", "nvGraphicFramePr", "cNvPr"])
                .and_then(|pr| pr.attr_unqualified("id"))
                .unwrap()
        })
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    let chart = read_chart(&entry_text(bytes, "xl/charts/chart2.xml"));
    assert_eq!(chart.series[0].name_ref, "Data!$D$20");
    check_formulas(&chart, bytes, "Data");
    check_formulas(
        &read_chart(&entry_text(bytes, "xl/charts/chart1.xml")),
        bytes,
        "Data",
    );
}

#[test]
fn a_series_color_becomes_a_fill() {
    let mut spec = sales_spec();
    spec.series[0].color_rgb = Some([0x25, 0x63, 0xEB]);
    let bytes = crate::charts::build_xlsx_with_chart(&spec, "Colors", &Limits::default()).unwrap();
    let chart = entry_text(&bytes, "xl/charts/chart1.xml");
    assert_eq!(chart.matches(r#"<a:srgbClr val="2563EB"/>"#).count(), 1);
}
