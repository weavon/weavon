//! Placement of floating figures and tables in native mode.

use super::footnotes::{Page, lines, native_with, note, page_of, read_pages};
use super::*;

/// The page margin, the line height and the text width of the default page.
const MARGIN: f64 = 72.0;
const LINE: f64 = 16.0;
const WIDTH: f64 = 468.0;
/// The most free height that a full page of text leaves at its foot.
const SLACK: f64 = 3.0 * LINE;

/// A figure with an image of `height` points and the caption `name`.
fn figure(name: &str, height: u32, placement: &str) -> Block {
    captioned(vec![Inline::Str(name.into())], name, height, placement)
}

fn captioned(caption: Vec<Inline>, id: &str, height: u32, placement: &str) -> Block {
    let svg = format!(
        "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='200pt' \
         height='{height}pt'%3E%3Crect width='200pt' height='{height}pt'/%3E%3C/svg%3E"
    );
    let attributes = if placement.is_empty() {
        vec![]
    } else {
        vec![("latex-placement".into(), placement.into())]
    };
    Block::figure(
        Attr::new(id, vec![], attributes),
        Caption {
            short: None,
            long: vec![Block::Plain(caption)],
        },
        vec![Block::Plain(vec![Inline::image(
            Attr::default(),
            words("alt"),
            Target::new(svg, ""),
        )])],
    )
}

fn text_lines(prefix: &str, count: usize) -> Block {
    Block::Para(lines(&format!("{prefix} "), count))
}

fn layout(blocks: Vec<Block>, css: &str) -> (Vec<Page>, Vec<u8>) {
    let options = EmbeddedPdfOptions {
        css: (!css.is_empty()).then(|| css.to_owned()),
        ..EmbeddedPdfOptions::default()
    };
    let (pdf, context) = native_with(&doc(&[], blocks), &options);
    check_structure(&pdf);
    check_parent_tree_matches_streams(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    (read_pages(&pdf, MARGIN), pdf)
}

fn y_of(page: &Page, text: &str) -> f64 {
    page.find(text)
        .unwrap_or_else(|| panic!("{text:?} is not on the page: {page:?}"))
        .y
}

/// The lowest text of the body.
fn lowest(page: &Page) -> f64 {
    page.texts
        .iter()
        .map(|glyphs| glyphs.y)
        .filter(|y| *y > MARGIN)
        .fold(f64::INFINITY, f64::min)
}

/// Checks that no text of `page` is on the image above the caption `name`,
/// which has a column of `width` points.
fn assert_clear_image(page: &Page, name: &str, height: u32, width: f64) {
    let caption = page.find(name).expect("the caption is on the page");
    let image = caption.y + LINE..caption.y + f64::from(height);
    let column = caption.x - 1.0..caption.x + width;
    let mut texts = page.texts.iter();
    let hit = texts.find(|glyphs| image.contains(&glyphs.y) && column.contains(&glyphs.x));
    assert!(hit.is_none(), "{hit:?} is on the image of {name}");
}

#[test]
fn float_placement_fills_the_page_before_a_tall_float() {
    let blocks = |placement: &str| {
        vec![
            text_lines("before", 20),
            figure("Tall", 380, placement),
            text_lines("after", 40),
        ]
    };
    let (pages, pdf) = layout(blocks("htbp"), "");
    assert_eq!(page_of(&pages, "Tall"), Some(1));
    assert_eq!(page_of(&pages, "after 1"), Some(0), "the text goes on");
    assert!(lowest(&pages[0]) < MARGIN + SLACK, "a gap before the float");
    let next = pages[1]
        .texts
        .iter()
        .find(|glyphs| glyphs.text.starts_with("after"))
        .expect("text under the float");
    assert!(next.y < y_of(&pages[1], "Tall"), "the float is at the top");
    assert_clear_image(&pages[1], "Tall", 380, WIDTH);

    let order = extracted_text(&pdf);
    let at = |text: &str| {
        order
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {order}"))
    };
    assert!(at("before 20") < at("Tall") && at("Tall") < at("after 1"));

    let (kept, _) = layout(blocks("H"), "");
    assert_eq!(page_of(&kept, "after 1"), Some(1), "H keeps the place");
    let (plain, _) = layout(blocks(""), "");
    assert_eq!(page_of(&plain, "after 1"), Some(1), "no placement");
}

#[test]
fn float_placement_keeps_a_float_that_fits_in_the_text() {
    let (pages, _) = layout(
        vec![
            text_lines("before", 3),
            figure("Small", 100, "htbp"),
            text_lines("after", 3),
        ],
        "",
    );
    assert_eq!(pages.len(), 1);
    let [before, caption, after] = ["before 3", "Small", "after 1"].map(|t| y_of(&pages[0], t));
    assert!(before > caption + 100.0 && caption > after);
}

#[test]
fn float_placement_puts_a_float_under_the_text_and_the_notes() {
    let mut call = words("call");
    call.push(note("notetext"));
    let (pages, _) = layout(
        vec![
            text_lines("before", 4),
            figure("Foot", 120, "b"),
            Block::Para(call),
            text_lines("after", 60),
        ],
        "",
    );
    let page = &pages[0];
    let caption = y_of(page, "Foot");
    assert!((MARGIN..MARGIN + SLACK).contains(&caption), "{caption}");
    let under = y_of(page, "notetext");
    assert!(under > caption + 120.0, "the note is above the image");
    let body = page
        .texts
        .iter()
        .filter(|glyphs| glyphs.text.starts_with("after"))
        .map(|glyphs| glyphs.y)
        .fold(f64::INFINITY, f64::min);
    assert!(body > under && body < under + SLACK, "{body} {under}");
    assert_clear_image(page, "Foot", 120, WIDTH);
    assert_eq!(page_of(&pages, "after 60"), Some(1));
}

#[test]
fn float_placement_gives_page_floats_a_page_without_text() {
    let (pages, _) = layout(
        vec![
            text_lines("before", 30),
            figure("One", 250, "p"),
            figure("Two", 250, "p"),
            text_lines("after", 40),
        ],
        "",
    );
    let floats: Vec<&str> = pages[1]
        .texts
        .iter()
        .filter(|glyphs| glyphs.y > MARGIN)
        .map(|glyphs| glyphs.text.as_str())
        .collect();
    assert_eq!(floats, ["One", "Two"]);
    assert!(lowest(&pages[0]) < MARGIN + SLACK);
    assert_eq!(page_of(&pages, "after 40"), Some(2));
}

#[test]
fn float_placement_shrinks_an_image_that_leaves_no_room_for_its_caption() {
    let (pages, _) = layout(
        vec![text_lines("before", 30), figure("Huge", 2000, "htbp")],
        "",
    );
    assert_eq!(pages.len(), 2);
    assert!(y_of(&pages[1], "Huge") > MARGIN);
}

#[test]
fn float_placement_keeps_the_order_and_ends_before_a_chapter() {
    let (pages, _) = layout(
        vec![
            text_lines("before", 30),
            figure("First", 300, "t"),
            figure("Second", 300, "htbp"),
            figure("Third", 60, "htbp"),
            text_lines("after", 2),
            header(1, "next", "Chapter"),
            text_lines("last", 2),
        ],
        "h1 { break-before: page }",
    );
    let place = |text: &str| {
        let page = page_of(&pages, text).unwrap_or_else(|| panic!("{text} is missing"));
        (page, -y_of(&pages[page], text))
    };
    let places = ["after 2", "First", "Second", "Third", "Chapter", "last 2"].map(place);
    assert!(places.is_sorted_by(|a, b| a < b), "{places:?}");
    let chapter = &pages[places[4].0];
    assert!(chapter.texts[0].text.contains("Chapter"), "{chapter:?}");
}

#[test]
fn float_placement_puts_the_note_of_a_caption_on_the_page_of_the_float() {
    let caption = vec![Inline::Str("Noted".into()), note("captionnote")];
    let (pages, _) = layout(
        vec![
            text_lines("before", 30),
            captioned(caption, "noted", 300, "htbp"),
            text_lines("after", 60),
        ],
        "",
    );
    assert_eq!(page_of(&pages, "Noted"), Some(1));
    let notes = pages[1].notes();
    assert!(notes.iter().any(|glyphs| glyphs.text == "captionnote"));
    assert!(lowest(&pages[1]) >= MARGIN);
}

#[test]
fn float_placement_moves_the_open_box_under_the_float() {
    let (pages, pdf) = layout(
        vec![
            text_lines("before", 30),
            figure("Above", 200, "t"),
            Block::div(
                Attr::new("", vec!["card".into()], vec![]),
                vec![text_lines("boxed", 40)],
            ),
        ],
        ".card { background: #ff0000; padding: 6pt }",
    );
    let caption = y_of(&pages[1], "Above");
    let stream = &content_streams(&pdf)[1];
    let tops: Vec<f64> = stream
        .split("1 0 0 rg ")
        .skip(1)
        .filter_map(|rest| {
            let mut numbers = rest.split_whitespace().map_while(|n| n.parse::<f64>().ok());
            Some(numbers.nth(1)? + numbers.nth(1)?)
        })
        .collect();
    assert!(
        !tops.is_empty() && tops.iter().all(|top| *top < caption),
        "{tops:?} {caption}"
    );
}

#[test]
fn float_placement_follows_the_css_float_of_a_table() {
    let blocks = || vec![text_lines("before", 10), table(), text_lines("after", 60)];
    let (pages, _) = layout(blocks(), "table { float: top }");
    assert_eq!(page_of(&pages, "after 1"), Some(0));
    assert_eq!(page_of(&pages, "cellone"), Some(1));
    let (plain, _) = layout(blocks(), "");
    assert_eq!(page_of(&plain, "cellone"), Some(0));
}

/// The table of the sample document with `cellone` in its first body cell.
fn table() -> Block {
    let block = rich_document()
        .blocks
        .into_iter()
        .find(|block| matches!(block, Block::Table(_)));
    let Some(Block::Table(mut table)) = block else {
        panic!("the sample has a table");
    };
    table.bodies[0].body[0].cells[0].content = vec![para("cellone")];
    Block::Table(table)
}

#[test]
fn float_placement_stays_off_in_compatibility_mode() {
    let blocks = vec![
        text_lines("before", 20),
        figure("Tall", 380, "htbp"),
        text_lines("after", 4),
    ];
    let pages = read_pages(&render(&doc(&[], blocks)), MARGIN);
    let places = ["Tall", "after 1"].map(|text| page_of(&pages, text));
    assert_eq!(places, [Some(1), Some(1)]);
}

/// A book with links between the chapters, floats and notes.
fn book(chapters: usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    for chapter in 1..=chapters {
        blocks.push(header(
            1,
            &format!("c{chapter}"),
            &format!("Chapter{chapter}"),
        ));
        let target = chapter * 7 % chapters + 1;
        let mut reference = words("See");
        reference.push(Inline::Space);
        reference.push(link(&format!("#f{target}"), &format!("figure{target}")));
        reference.push(note("aside"));
        blocks.push(Block::Para(reference));
        blocks.push(text_lines("start", 25));
        blocks.push(captioned(
            words(&format!("cap{chapter}")),
            &format!("f{chapter}"),
            200 + (chapter as u32 * 37) % 250,
            ["htbp", "t", "b", "p", "!b"][chapter % 5],
        ));
        blocks.push(text_lines("middle", 50));
    }
    blocks
}

#[test]
fn float_placement_and_page_references_agree_in_a_long_book() {
    let css = "a[href^=\"#\"]::after { content: \" p.\" target-counter(attr(href), page) }";
    let (pages, pdf) = layout(book(25), css);
    assert!(pages.len() >= 50, "{} pages", pages.len());
    let shown = text(&pdf);
    for chapter in 1..=25 {
        let page = page_of(&pages, &format!("cap{chapter}")).expect("each figure prints") + 1;
        assert!(
            shown.contains(&format!("figure{chapter} p.{page}")),
            "figure {chapter} is on page {page}"
        );
    }
}

/// A reference to `viii` takes a line that moves its target to page `ix`,
/// and a reference to `ix` gives the line back. No page number agrees.
#[test]
fn float_placement_reports_page_references_that_cannot_agree() {
    let css = "@page :first { counter-reset: page 8 } a::after { content: \" \" \
               target-counter(attr(href), page, lower-roman) }";
    let codes_of = |letters: usize| {
        let mut reference = lines("fill", 35);
        reference.push(Inline::LineBreak);
        reference.push(Inline::Str("i".repeat(letters).into()));
        reference.push(Inline::Space);
        reference.push(link("#target", "x"));
        let blocks = vec![Block::Para(reference), header(1, "target", "Target")];
        let options = EmbeddedPdfOptions {
            css: Some(css.to_owned()),
            ..EmbeddedPdfOptions::default()
        };
        codes(&native_with(&doc(&[], blocks), &options).1)
    };
    assert_eq!(codes_of(182), ["W_PDF_TARGET_COUNTER_UNCONVERGED"]);
    assert!(codes_of(160).is_empty());
}

/// Documents that mix floats of many heights with text, notes, boxes, side
/// by side columns and headings. Each part prints once, and no image is on
/// text or on a note.
#[test]
fn float_placement_covers_no_text_in_mixed_documents() {
    let mut state = 7u32;
    let mut pick = |count: u32| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) % count
    };
    for round in 0..40 {
        let columns = round % 4 == 3;
        let mut blocks = Vec::new();
        let mut floats = Vec::new();
        let mut parts = Vec::new();
        for index in 0..14 {
            let name = format!("part{index}");
            match pick(8) {
                0..=3 => {
                    let id = format!("float{index}");
                    let height = 30 + pick(420);
                    let spots = ["htbp", "t", "b", "p", "!b", "h", "tb", "!t"][pick(8) as usize];
                    let mut caption = vec![Inline::Str(id.as_str().into())];
                    if pick(3) == 0 {
                        caption.push(note(&format!("notice{index}")));
                    }
                    blocks.push(captioned(caption, &id, height, spots));
                    floats.push((id, height));
                    continue;
                }
                4 => {
                    let mut text = lines(&format!("{name} "), 9);
                    text.push(note(&format!("notice{index}")));
                    blocks.push(Block::Para(text));
                }
                5 => blocks.push(Block::div(
                    Attr::new("", vec!["card".into()], vec![]),
                    vec![text_lines(&name, 9)],
                )),
                6 => blocks.push(Block::div(
                    Attr::new("", vec!["columns".into()], vec![]),
                    ["", "side"]
                        .map(|side| {
                            Block::div(
                                Attr::new("", vec!["column".into()], vec![]),
                                vec![text_lines(&format!("{side}{name}"), 30)],
                            )
                        })
                        .to_vec(),
                )),
                _ => {
                    blocks.push(header(2, "", &format!("Head{index}")));
                    blocks.push(text_lines(&name, 25));
                }
            }
            parts.push(name);
        }
        let css = format!(
            "body {{ columns: {} }} .card {{ background: #eee; padding: 5pt; break-inside: {} }}",
            if columns { 2 } else { 1 },
            if round % 2 == 0 { "avoid" } else { "auto" },
        );
        let (pages, _) = layout(blocks, &css);
        let count = |text: &str| {
            let texts = pages.iter().flat_map(|page| &page.texts);
            texts.filter(|glyphs| glyphs.text == text).count()
        };
        let mut last = 0;
        for (id, height) in &floats {
            assert_eq!(count(id), 1, "round {round}: {id}");
            let page = page_of(&pages, id).unwrap_or_default();
            assert!(page >= last, "round {round}: {id} passes a float");
            last = page;
            let width = if columns { WIDTH / 2.0 - LINE } else { WIDTH };
            assert_clear_image(&pages[page], id, *height, width);
        }
        for part in &parts {
            assert_eq!(count(&format!("{part} 9")), 1, "round {round}: {part}");
        }
        for (index, page) in pages.iter().enumerate() {
            let low = page.texts.iter().find(|g| g.y > 40.0 && g.y < MARGIN - 0.5);
            assert!(low.is_none(), "round {round}, page {index}: {low:?}");
        }
    }
}
