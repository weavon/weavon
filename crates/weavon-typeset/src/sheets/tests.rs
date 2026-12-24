//! The headers and the footers of a sheet.

use std::cell::Cell;

use weavon_ast::Pandoc;
use weavon_core::Context;
use weavon_scene::{
    CellPos, CellRange, CellValue, DocSettings, Family, FieldKind, Paragraph, Run, RunKind,
    SceneBuilder, Section, SectionKind, SheetCell, SheetGrid, SheetSection, StoryId,
};

use crate::display::{Canvas, DrawOp, TEST_CANVAS};
use crate::font::Fonts;
use crate::graphics::NoGraphics;
use crate::slides::render_scene_sections;

const PAGE: &str = "&P";

fn header(scene: &mut SceneBuilder, text: &str) -> Option<StoryId> {
    let story = scene.header().unwrap();
    fill(scene, story, text)
}

fn footer(scene: &mut SceneBuilder, text: &str) -> Option<StoryId> {
    let story = scene.footer().unwrap();
    fill(scene, story, text)
}

/// Puts `text` in a story, or the number of the page for [`PAGE`].
fn fill(scene: &mut SceneBuilder, story: StoryId, text: &str) -> Option<StoryId> {
    let defaults = scene.current_defaults();
    let mut para = Paragraph::new(defaults.para, defaults.run);
    let kinds = if text == PAGE {
        let (instruction, kind) = ("PAGE".into(), FieldKind::Page);
        vec![RunKind::FieldBegin { instruction, kind }, RunKind::FieldEnd]
    } else {
        vec![RunKind::Text { text: text.into() }]
    };
    para.runs = kinds
        .into_iter()
        .map(|kind| Run::new(kind, defaults.run))
        .collect();
    scene.para(story, para).unwrap();
    Some(story)
}

thread_local! {
    static TEXTS: Cell<usize> = const { Cell::new(0) };
}

/// Counts the texts that the layout writes.
const COUNTING: Canvas = Canvas {
    write: |out, op, mode| {
        if matches!(op, DrawOp::Text(_)) {
            TEXTS.set(TEXTS.get() + 1);
        }
        (TEST_CANVAS.write)(out, op, mode);
    },
    ..TEST_CANVAS
};

/// Lays out a sheet with no text in its cells. Returns the content of each
/// page and the number of texts that the layout wrote.
fn pages(
    pages: usize,
    set_headers: impl FnOnce(&mut SceneBuilder, &mut SheetSection),
) -> (Vec<String>, usize) {
    let mut scene = SceneBuilder::new(Family::Xlsx, DocSettings::default(), 1 << 26);
    let mut sheet = SheetSection::default();
    let first = CellPos::default();
    let cell = SheetCell::new(first, CellValue::Text, "".into());
    sheet.grid = SheetGrid::from_source(vec![cell], vec![]);
    sheet.print_areas = vec![CellRange::new(first, first); pages];
    set_headers(&mut scene, &mut sheet);
    let section = Section::new(SectionKind::Sheet { sheet });
    scene.end_section(section).unwrap();
    let doc = Pandoc::default();
    TEXTS.set(0);
    let rendered = render_scene_sections(
        &scene.finish(&doc).scene,
        &doc,
        Fonts::core().unwrap(),
        COUNTING,
        &mut NoGraphics,
        pages,
        &mut Context::pure(),
    )
    .unwrap();
    let pages = rendered.pages.iter();
    let pages = pages.map(|page| page.drawn().text.clone()).collect();
    (pages, TEXTS.get())
}

#[test]
fn each_page_has_the_header_and_the_footer_of_its_number() {
    let (shown, _) = pages(5, |scene, sheet| {
        let center = &mut sheet.page.headers.center;
        center.default = header(scene, "Odd");
        center.first = header(scene, "First");
        center.even = header(scene, "Even");
        sheet.page.headers.right.default = header(scene, "Report");
        sheet.page.footers.left.default = footer(scene, PAGE);
    });
    let expected = ["First", "Even", "Odd", "Even", "Odd"].into_iter().zip(1..);
    for (page, (center, number)) in shown.iter().zip(expected) {
        let (alone, _) = pages(1, |scene, sheet| {
            sheet.page.headers.center.default = header(scene, center);
            sheet.page.headers.right.default = header(scene, "Report");
            sheet.page.footers.left.default = footer(scene, &number.to_string());
        });
        assert_eq!(*page, alone[0], "page {number}");
    }
}

#[test]
fn a_header_with_the_same_text_on_each_page_is_written_one_time() {
    let (shown, texts) = pages(200, |scene, sheet| {
        sheet.page.headers.center.default = header(scene, "Report");
    });
    assert_eq!(shown.len(), 200);
    assert!(shown.iter().all(|page| page.contains("Text(")));
    assert_eq!(texts, 1);
}

#[test]
fn a_page_has_no_header_text_below_its_end_and_no_footer_text_above_its_start() {
    let long = "word ".repeat(6000);
    let (header, _) = pages(1, |scene, sheet| {
        sheet.page.headers.center.default = header(scene, &long);
    });
    let (footer, _) = pages(1, |scene, sheet| {
        sheet.page.footers.center.default = footer(scene, &long);
    });
    for page in [header, footer] {
        let lines = page[0].matches("Text(").count();
        assert!((40..100).contains(&lines), "{lines} lines");
    }
}
