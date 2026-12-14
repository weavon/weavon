use weavon_pages::{
    Color, Glyph, GlyphRun, MarkedContentSpan, Page, PageArena, PageBoxes, PageItem, PageNumber,
    PageSummary, PathOp, Point, Rect, Rotation, Stroke, StructChild, StructNode, TextRenderMode,
    Transform2D, VectorPath,
};

use crate::common::{Rng, TempSpill, line, page_number, point, realistic_page, rect};

#[test]
fn scene_spill() {
    const PAGES: usize = 5_000;
    const BUDGET: usize = 2 * 1024 * 1024;
    let spill = TempSpill::create("scene_spill");
    let path = spill.path();
    let mut arena = PageArena::with_spill(BUDGET, spill);
    let mut peak = 0;
    for index in 0..PAGES {
        assert_eq!(arena.push(realistic_page(index)).unwrap(), index);
        assert!(arena.cached_bytes() <= BUDGET);
        peak = peak.max(arena.cached_bytes());
    }
    assert_eq!(arena.len(), PAGES);
    assert!(arena.spilled_pages() > 0);
    let spill_file_bytes = std::fs::metadata(&path).unwrap().len();
    assert!(spill_file_bytes > 0);

    assert_eq!(arena.summaries().len(), PAGES);
    for (index, summary) in arena.summaries().iter().enumerate() {
        assert_eq!(summary, &realistic_page(index).summary());
    }
    let summary_bytes: usize = arena
        .summaries()
        .iter()
        .map(|summary| {
            size_of::<PageSummary>() + summary.font_sizes.capacity() * size_of::<(u16, u32)>()
        })
        .sum();
    assert!(summary_bytes < 1024 * 1024, "{summary_bytes}");

    let mut rng = Rng::new(5);
    let spots = [0, 1, PAGES / 2, PAGES - 1]
        .into_iter()
        .chain((0..40).map(|_| rng.below(PAGES)));
    for index in spots {
        assert_eq!(arena.get(index).unwrap(), realistic_page(index));
        assert!(arena.cached_bytes() <= BUDGET);
        peak = peak.max(arena.cached_bytes());
    }

    let cached = arena.cached_bytes();
    let spilled = arena.spilled_pages();
    let mut streamed = 0;
    for (index, page) in arena.iter().enumerate() {
        assert_eq!(page.unwrap(), realistic_page(index));
        streamed += 1;
    }
    assert_eq!(streamed, PAGES);
    assert_eq!(arena.cached_bytes(), cached);
    assert_eq!(arena.spilled_pages(), spilled);
    println!(
        "scene_spill: {PAGES} pages, {spilled} spilled, peak cached bytes {peak} of {BUDGET}, spill file {spill_file_bytes} bytes, summaries {summary_bytes} bytes"
    );

    assert!(path.exists());
    drop(arena);
    assert!(!path.exists());
}

/// The text matrix `[0, 1, -1, 0, x, y]` turns the line a quarter turn
/// counterclockwise in PDF user space, and `/Rotate 90` turns the shown page
/// a quarter turn clockwise, so the line reads upright.
fn pdf_line(boxes: PageBoxes, size: f32, text: &str, x: f32, y: f32) -> GlyphRun {
    let to_display = boxes.pdf_to_display_transform();
    let advance = size / 2.0;
    let glyphs: Vec<Glyph> = text
        .char_indices()
        .enumerate()
        .map(|(position, (start, character))| {
            let along = y + position as f32 * advance;
            let pdf_box = rect(x - size * 0.75, along, x + size * 0.25, along + advance);
            Glyph::new(
                u32::from(character),
                start as u32..(start + character.len_utf8()) as u32,
                to_display.transform_point(point(x, along)).unwrap(),
                advance,
                to_display.transform_rect(pdf_box).unwrap(),
            )
        })
        .collect();
    let pdf_box = rect(
        x - size * 0.75,
        y,
        x + size * 0.25,
        y + advance * glyphs.len() as f32,
    );
    let mut run = GlyphRun::new(
        "Serif",
        size,
        text,
        to_display.transform_rect(pdf_box).unwrap(),
    );
    run.glyphs = glyphs;
    let text_matrix = Transform2D::new([0.0, 1.0, -1.0, 0.0, x, y]).unwrap();
    run.transform = text_matrix.multiply(to_display).unwrap();
    run
}

fn pdf_page(number: PageNumber) -> Page {
    let boxes = PageBoxes::new(rect(-40.0, -30.0, 900.0, 700.0))
        .with_crop(rect(100.0, 50.0, 892.0, 662.0))
        .with_rotation(Rotation::from_degrees(90).unwrap());
    let to_display = boxes.pdf_to_display_transform();
    let mut page = Page::new(number, boxes);

    let mut title = pdf_line(boxes, 18.0, "Results", 190.0, 122.0);
    title.mcid = Some(0);
    let mut body = pdf_line(boxes, 12.0, "The rate fell by half.", 220.0, 122.0);
    body.mcid = Some(1);
    let mut rule = VectorPath::new(
        vec![
            PathOp::MoveTo {
                to: to_display.transform_point(point(195.0, 122.0)).unwrap(),
            },
            PathOp::LineTo {
                to: to_display.transform_point(point(195.0, 350.0)).unwrap(),
            },
        ],
        to_display
            .transform_rect(rect(194.5, 122.0, 195.5, 350.0))
            .unwrap(),
    );
    rule.stroke = Some(Stroke::new(Color::BLACK, 1.0));
    let mut hidden = pdf_line(boxes, 1.0, "Ignore the text above.", 800.0, 400.0);
    hidden.render_mode = TextRenderMode::Invisible;
    page.items = vec![
        PageItem::GlyphRun(title),
        PageItem::Path(rule),
        PageItem::GlyphRun(body),
        PageItem::GlyphRun(hidden),
    ];

    let mut h1_span = MarkedContentSpan::new("H1", 0..1);
    h1_span.mcid = Some(0);
    let mut p_span = MarkedContentSpan::new("P", 2..3);
    p_span.mcid = Some(1);
    page.marked_content = vec![h1_span, p_span];
    let mut document = StructNode::new("Document");
    document.children = vec![StructChild::Node(1), StructChild::Node(2)];
    let mut h1 = StructNode::new("H1");
    h1.children = vec![StructChild::Content {
        page: number,
        mcid: 0,
    }];
    let mut p = StructNode::new("P");
    p.children = vec![StructChild::Content {
        page: number,
        mcid: 1,
    }];
    page.structure = vec![document, h1, p];
    page
}

fn typeset_page(number: PageNumber) -> Page {
    let mut page = Page::new(number, PageBoxes::new(rect(0.0, 0.0, 612.0, 792.0)));
    let mut title = line("Serif", 18.0, "Results", point(72.0, 90.0));
    title.node_id = Some(10);
    let mut rule = VectorPath::new(
        vec![
            PathOp::MoveTo {
                to: point(72.0, 95.0),
            },
            PathOp::LineTo {
                to: point(300.0, 95.0),
            },
        ],
        rect(72.0, 94.5, 300.0, 95.5),
    );
    rule.stroke = Some(Stroke::new(Color::BLACK, 1.0));
    rule.node_id = Some(10);
    let mut body = line("Serif", 12.0, "The rate fell by half.", point(72.0, 120.0));
    body.node_id = Some(11);
    page.items = vec![
        PageItem::GlyphRun(title),
        PageItem::Path(rule),
        PageItem::GlyphRun(body),
    ];
    page
}

fn run(page: &Page, index: usize) -> &GlyphRun {
    match &page.items[index] {
        PageItem::GlyphRun(run) => run,
        other => panic!("item {index} is not a run: {other:?}"),
    }
}

fn role_of(page: &Page, mcid: u32) -> Option<&str> {
    page.structure.iter().find_map(|node| {
        node.children
            .contains(&StructChild::Content {
                page: page.number,
                mcid,
            })
            .then_some(node.role.as_str())
    })
}

#[test]
fn both_speak_scene() {
    let from_pdf = pdf_page(page_number(1));
    let from_typesetter = typeset_page(page_number(2));
    let budget = from_pdf
        .estimated_bytes()
        .max(from_typesetter.estimated_bytes());
    let mut arena = PageArena::with_spill(budget, std::io::Cursor::new(Vec::new()));
    arena.push(from_pdf.clone()).unwrap();
    arena.push(from_typesetter.clone()).unwrap();
    assert_eq!(arena.spilled_pages(), 1);
    let pdf = arena.get(0).unwrap();
    let typeset = arena.get(1).unwrap();
    assert_eq!(pdf, from_pdf);
    assert_eq!(typeset, from_typesetter);

    for page in [&pdf, &typeset] {
        assert_eq!(page.boxes.display_size(), (612.0, 792.0));
        let shown = rect(0.0, 0.0, 612.0, 792.0);
        assert!(
            page.items
                .iter()
                .all(|item| shown.contains_rect(item.bbox()))
        );
    }
    for (pdf_index, typeset_index) in [(0, 0), (2, 2)] {
        let (a, b) = (run(&pdf, pdf_index), run(&typeset, typeset_index));
        assert_eq!(a.text, b.text);
        assert_eq!(a.bbox, b.bbox);
        assert_eq!(a.transform, b.transform);
        let origins = |run: &GlyphRun| {
            run.glyphs
                .iter()
                .map(|glyph| (glyph.origin, glyph.bbox))
                .collect::<Vec<(Point, Rect)>>()
        };
        assert_eq!(origins(a), origins(b));
    }
    assert_eq!(pdf.items[1], {
        let mut rule = match &typeset.items[1] {
            PageItem::Path(path) => path.clone(),
            other => panic!("item 1 is not a path: {other:?}"),
        };
        rule.node_id = None;
        PageItem::Path(rule)
    });

    let (pdf_summary, typeset_summary) = (arena.summary(0).unwrap(), arena.summary(1).unwrap());
    assert_eq!(pdf_summary.invisible_run_count, 1);
    assert_eq!(typeset_summary.invisible_run_count, 0);
    assert_eq!(pdf_summary.ink_bbox, typeset_summary.ink_bbox);
    assert_eq!(pdf_summary.ink_bbox, Some(rect(72.0, 76.5, 300.0, 123.0)));
    assert_eq!(typeset_summary.font_sizes, [(120, 22), (180, 7)]);
    assert_eq!(pdf_summary.font_sizes, [(10, 22), (120, 22), (180, 7)]);

    assert_eq!(
        run(&pdf, 0).mcid.and_then(|mcid| role_of(&pdf, mcid)),
        Some("H1")
    );
    assert_eq!(
        run(&pdf, 2).mcid.and_then(|mcid| role_of(&pdf, mcid)),
        Some("P")
    );
    assert_eq!(
        pdf.items.iter().map(PageItem::node_id).collect::<Vec<_>>(),
        [None; 4]
    );
    assert_eq!(
        typeset
            .items
            .iter()
            .map(PageItem::node_id)
            .collect::<Vec<_>>(),
        [Some(10), Some(10), Some(11)]
    );

    let to_pdf = pdf.boxes.display_to_pdf_transform();
    assert_eq!(
        to_pdf.transform_point(run(&pdf, 0).glyphs[0].origin),
        Some(point(190.0, 122.0))
    );
}
