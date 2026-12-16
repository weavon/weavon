use weavon_ast::Block;
use weavon_pages::{GlyphRun, Page, PageItem, Rect, WritingDirection};

use crate::common::{SERIF, page, para, understand};

fn run(page: &mut Page, direction: WritingDirection, x0: f32, x1: f32, baseline: f32, text: &str) {
    let bbox = Rect::new(x0, baseline - 8.0, x1, baseline + 2.0).unwrap();
    let mut run = GlyphRun::new(SERIF, 10.0, text, bbox);
    run.direction = direction;
    page.items.push(PageItem::GlyphRun(run));
}

#[test]
fn right_to_left_runs_read_from_the_right_edge() {
    let rtl = WritingDirection::HorizontalRtl;
    let ltr = WritingDirection::HorizontalLtr;
    let mut page = page(1);
    run(&mut page, rtl, 120.0, 150.0, 100.0, "שלום");
    run(&mut page, rtl, 84.0, 114.0, 100.0, "עולם");
    run(&mut page, rtl, 120.0, 150.0, 160.0, "שלום");
    run(&mut page, ltr, 97.0, 112.0, 160.0, "DEF");
    run(&mut page, ltr, 76.0, 91.0, 160.0, "ABC");
    run(&mut page, rtl, 40.0, 70.0, 160.0, "עולם");
    run(&mut page, ltr, 72.0, 97.0, 220.0, "Hello");
    run(&mut page, rtl, 103.0, 123.0, 220.0, "עולם");
    run(&mut page, rtl, 129.0, 149.0, 220.0, "שלום");
    run(&mut page, ltr, 155.0, 180.0, 220.0, "world");

    let understood = understand(&page, None);

    let blocks: Vec<&Block> = understood.blocks.iter().map(|block| &block.block).collect();
    assert_eq!(
        blocks,
        [
            &para("שלום עולם"),
            &para("שלום ABC DEF עולם"),
            &para("Hello שלום עולם world"),
        ]
    );
}
