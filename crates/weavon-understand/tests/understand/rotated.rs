use weavon_pages::{Page, PageItem, PathOp, Rect, Rotation, Transform2D};
use weavon_understand::{BlockKind, NdjsonWriter, PageUnderstanding};

use crate::common::{
    SERIF, SERIF_BOLD, image, lines, page as blank, rule, summary_of, text, texts, understand,
};

const TURNS: [Rotation; 3] = [Rotation::Deg90, Rotation::Deg180, Rotation::Deg270];

fn clockwise(rotation: Rotation) -> Transform2D {
    let (width, height) = (612.0, 792.0);
    Transform2D::new(match rotation {
        Rotation::Deg0 => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        Rotation::Deg90 => [0.0, 1.0, -1.0, 0.0, height, 0.0],
        Rotation::Deg180 => [-1.0, 0.0, 0.0, -1.0, width, height],
        Rotation::Deg270 => [0.0, -1.0, 1.0, 0.0, 0.0, width],
    })
    .unwrap()
}

fn turned(page: &Page, rotation: Rotation) -> Page {
    let turn = clockwise(rotation);
    let mut page = page.clone();
    page.boxes = page.boxes.with_rotation(rotation);
    for item in &mut page.items {
        match item {
            PageItem::GlyphRun(run) => {
                run.bbox = turn.transform_rect(run.bbox).unwrap();
                run.transform = run.transform.multiply(turn).unwrap();
            }
            PageItem::Path(path) => {
                path.bbox = turn.transform_rect(path.bbox).unwrap();
                for op in &mut path.ops {
                    if let PathOp::MoveTo { to } | PathOp::LineTo { to } = op {
                        *to = turn.transform_point(*to).unwrap();
                    }
                }
            }
            PageItem::Image(image) => {
                image.bbox = turn.transform_rect(image.bbox).unwrap();
            }
            other => panic!("no turn for {other:?}"),
        }
    }
    page
}

fn grid(page: &mut Page, top: f32) {
    for row in 0..=3 {
        let y = top + 20.0 * row as f32;
        rule(page, 72.0, y, 400.0, y);
    }
    for x in [72.0, 200.0, 300.0, 400.0] {
        rule(page, x, top, x, top + 60.0);
    }
    for row in 0..3 {
        for (column, x) in [76.0, 204.0, 304.0].into_iter().enumerate() {
            let y = top + 14.0 + 20.0 * row as f32;
            text(page, SERIF, 10.0, x, y, &format!("r{row}c{column}"));
        }
    }
}

fn report(number: u32) -> Page {
    let mut page = blank(number);
    text(&mut page, SERIF, 9.0, 72.0, 40.0, "Annual report");
    text(&mut page, SERIF_BOLD, 20.0, 72.0, 130.0, "Results");
    lines(
        &mut page,
        72.0,
        170.0,
        &[
            "The first line of the paragraph goes on",
            "to the second line.",
        ],
    );
    grid(&mut page, 220.0);
    let picture = Rect::new(72.0, 320.0, 272.0, 420.0).unwrap();
    image(&mut page, "Im1", picture);
    text(&mut page, SERIF, 9.0, 72.0, 436.0, "Figure 1: The plan.");
    text(&mut page, SERIF, 9.0, 300.0, 760.0, &number.to_string());
    page
}

fn assert_near(found: Rect, expected: Rect) {
    let edges = |rect: Rect| [rect.x0(), rect.y0(), rect.x1(), rect.y1()];
    for (found_edge, edge) in edges(found).into_iter().zip(edges(expected)) {
        assert!((found_edge - edge).abs() < 0.01, "{found:?} {expected:?}");
    }
}

fn kinds(understood: &PageUnderstanding) -> Vec<BlockKind> {
    understood
        .blocks
        .iter()
        .map(|block| block.source.kind)
        .collect()
}

#[test]
fn text_that_a_page_turn_lays_on_its_side_keeps_its_blocks_and_gets_shown_boxes() {
    let flat = understand(&report(1), None);
    assert_eq!(
        kinds(&flat),
        [
            BlockKind::Paragraph,
            BlockKind::Heading { level: 1 },
            BlockKind::Paragraph,
            BlockKind::Table,
            BlockKind::Figure,
        ]
    );
    for rotation in TURNS {
        let page = turned(&report(1), rotation);

        let understood = understand(&page, None);

        assert_eq!(understood.display_size, page.boxes.display_size());
        assert_eq!(kinds(&understood), kinds(&flat), "{rotation:?}");
        let turn = clockwise(rotation);
        for (block, level) in understood.blocks.iter().zip(&flat.blocks) {
            assert_eq!(block.block, level.block, "{rotation:?}");
            assert_near(
                block.source.bbox,
                turn.transform_rect(level.source.bbox).unwrap(),
            );
            let columns = |table: &Option<weavon_understand::TableReport>| {
                table
                    .as_ref()
                    .map_or(Vec::new(), |table| table.columns.clone())
            };
            let expected = columns(&level.table);
            assert_eq!(columns(&block.table).len(), expected.len());
            for (column, expected) in columns(&block.table).into_iter().zip(expected) {
                assert_near(column, turn.transform_rect(expected).unwrap());
            }
        }
    }
}

#[test]
fn text_that_is_level_on_the_shown_page_is_read_as_shown() {
    for rotation in TURNS {
        let mut page = blank(1);
        page.boxes = page.boxes.with_rotation(rotation);
        let body = lines(&mut page, 72.0, 130.0, &["The body text is level."]);
        let mut aside = blank(1);
        text(&mut aside, SERIF, 10.0, 72.0, 600.0, "sideways stamp");
        page.items.extend(turned(&aside, rotation).items);

        let understood = understand(&page, None);

        assert_eq!(texts(&understood), ["The body text is level."]);
        assert_eq!(understood.blocks[0].source.bbox, body);
    }
}

#[test]
fn sideways_text_stays_out_of_the_blocks_of_a_page_with_no_turn() {
    for rotation in TURNS {
        let mut page = blank(1);
        lines(&mut page, 72.0, 130.0, &["Body."]);
        let mut stamp = blank(1);
        let words = "a long sideways stamp in the margin of the page";
        text(&mut stamp, SERIF, 10.0, 72.0, 600.0, words);
        page.items.extend(turned(&stamp, rotation).items);

        assert_eq!(texts(&understand(&page, None)), ["Body."], "{rotation:?}");
    }
}

#[test]
fn the_running_text_of_turned_pages_is_found() {
    for rotation in TURNS {
        let pages = || (1..=4).map(|number| turned(&report(number), rotation));
        let summary = summary_of(pages());
        for page in pages() {
            let understood = understand(&page, Some(&summary));

            assert_eq!(
                kinds(&understood),
                [
                    BlockKind::Heading { level: 1 },
                    BlockKind::Paragraph,
                    BlockKind::Table,
                    BlockKind::Figure,
                ],
                "{rotation:?}"
            );
        }
    }
}

#[test]
fn a_table_continues_over_turned_pages() {
    for rotation in TURNS {
        let mut writer = NdjsonWriter::new(Vec::new(), "doc.pdf").unwrap();
        for (number, top) in [(1, 600.0), (2, 100.0)] {
            let mut page = blank(number);
            grid(&mut page, top);
            let understood = understand(&turned(&page, rotation), None);
            writer.write_page(&understood, None).unwrap();
        }

        let records = String::from_utf8(writer.into_inner()).unwrap();

        assert!(
            records.contains(r#""continues":"doc.pdf#p1/b1""#),
            "{rotation:?} {records}"
        );
    }
}
