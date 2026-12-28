use weavon_pages::page_diff::{
    BoxDiff, BoxEdit, BoxKind, PageDiff, PageDiffError, PageDiffOptions, page_diff,
};
use weavon_pages::{
    Annotation, AnnotationKind, Color, Fill, GlyphRun, Page, PageBoxes, PageImage, PageItem,
    PathOp, Rect, Stroke, Transform2D, VectorPath,
};

use crate::common::{Rng, line, page_number, point, realistic_page, rect};

fn empty(number: usize) -> Page {
    Page::new(
        page_number(number),
        PageBoxes::new(rect(0.0, 0.0, 612.0, 792.0)),
    )
}

fn text(content: &str, x: f32, y: f32) -> PageItem {
    PageItem::GlyphRun(line("Serif", 10.0, content, point(x, y)))
}

fn page(items: Vec<PageItem>) -> Page {
    let mut page = empty(1);
    page.items = items;
    page
}

fn lines(number: usize, texts: &[&str]) -> Page {
    let mut page = empty(number);
    let rows = texts.iter().enumerate();
    page.items = rows
        .map(|(row, content)| text(content, 72.0, 100.0 + 14.0 * row as f32))
        .collect();
    page
}

fn frame(bbox: Rect) -> VectorPath {
    let corners = [
        (bbox.x0(), bbox.y0()),
        (bbox.x1(), bbox.y0()),
        (bbox.x1(), bbox.y1()),
        (bbox.x0(), bbox.y1()),
    ];
    let mut ops: Vec<PathOp> = corners
        .iter()
        .map(|&(x, y)| PathOp::LineTo { to: point(x, y) })
        .collect();
    ops[0] = PathOp::MoveTo {
        to: point(bbox.x0(), bbox.y0()),
    };
    ops.push(PathOp::Close);
    let mut path = VectorPath::new(ops, bbox);
    path.stroke = Some(Stroke::new(Color::BLACK, 1.0));
    path
}

fn image(key: &str, bbox: Rect) -> PageItem {
    PageItem::Image(PageImage::new(key, 80, 60, bbox, Transform2D::IDENTITY))
}

fn diff(old: &[Page], new: &[Page]) -> PageDiff {
    page_diff(old, new, &PageDiffOptions::default()).unwrap()
}

fn boxes(old: Page, new: Page) -> Vec<BoxDiff> {
    let mut diff = diff(&[old], &[new]);
    assert_eq!(diff.pages.len(), 1);
    diff.pages.remove(0).boxes
}

/// A difference as text, with `-` for a box that is gone and `+` for a new
/// box.
fn show(diff: &BoxDiff) -> String {
    let text = |side: &Option<weavon_pages::page_diff::BoxSide>| {
        let side = side.as_ref()?;
        Some(
            side.text
                .clone()
                .unwrap_or_else(|| format!("{:?}", diff.kind)),
        )
    };
    match (text(&diff.old), text(&diff.new)) {
        (Some(old), None) => format!("-{old}"),
        (None, Some(new)) => format!("+{new}"),
        (Some(old), Some(new)) if old == new => old,
        (old, new) => format!("{}>{}", old.unwrap(), new.unwrap()),
    }
}

fn shown(diffs: &[BoxDiff]) -> Vec<String> {
    diffs.iter().map(show).collect()
}

#[test]
fn equal_pages_have_no_difference() {
    let pages: Vec<Page> = (0..12).map(realistic_page).collect();
    let diff = diff(&pages, &pages);
    assert_eq!(diff.pages.len(), 12);
    assert!(diff.is_unchanged());
    for pair in &diff.pages {
        let (old, new) = (pair.old.as_ref().unwrap(), pair.new.as_ref().unwrap());
        assert_eq!(old.fingerprint, new.fingerprint);
    }
}

#[test]
fn a_box_can_move_change_its_size_its_text_and_its_style() {
    let body = |x: f32, y: f32| text("Total due in May", x, y);
    let old = || page(vec![body(72.0, 100.0), text("Page footer", 72.0, 700.0)]);
    let with = |item: PageItem| page(vec![item, text("Page footer", 72.0, 700.0)]);

    let moved = boxes(old(), with(body(75.0, 120.0)));
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].edits, [BoxEdit::Moved { dx: 3.0, dy: 20.0 }]);

    let edited = boxes(old(), with(text("Total due in June", 72.0, 100.0)));
    assert_eq!(shown(&edited), ["Total due in May>Total due in June"]);
    assert_eq!(edited[0].edits, [BoxEdit::Content]);
    let bbox = edited[0].new.as_ref().unwrap().bbox;
    assert_eq!(bbox, rect(72.0, 92.5, 157.0, 102.5));

    let moved_and_edited = boxes(old(), with(text("Total due in June", 72.0, 400.0)));
    assert_eq!(
        shown(&moved_and_edited),
        ["Total due in May>Total due in June"]
    );
    let moved = BoxEdit::Moved { dx: 0.0, dy: 300.0 };
    assert_eq!(moved_and_edited[0].edits, [moved, BoxEdit::Content]);

    let mut run = line("Serif", 10.0, "Total due in May", point(72.0, 100.0));
    run.color = Color::Gray { level: 90 };
    let restyled = boxes(old(), with(PageItem::GlyphRun(run)));
    assert_eq!(restyled[0].edits, [BoxEdit::Style]);

    let larger = line("Serif", 12.0, "Total due in May", point(72.0, 101.5));
    let larger = boxes(old(), with(PageItem::GlyphRun(larger)));
    let resized = BoxEdit::Resized { dw: 16.0, dh: 2.0 };
    assert_eq!(larger[0].edits, [resized, BoxEdit::Style]);
}

#[test]
fn a_box_that_one_page_has_is_added_or_removed() {
    let old = lines(1, &["alpha one", "beta two", "gamma three"]);
    let new = page(vec![
        text("alpha one", 72.0, 100.0),
        text("gamma three", 72.0, 128.0),
        text("delta four", 72.0, 142.0),
    ]);
    let found = boxes(old, new);
    assert_eq!(shown(&found), ["-beta two", "+delta four"]);
    assert_eq!(found[0].old.as_ref().unwrap().items, [1]);
    assert_eq!(found[1].new.as_ref().unwrap().items, [2]);
    assert!(found.iter().all(|diff| diff.edits.is_empty()));
}

#[test]
fn a_new_line_moves_the_lines_below_it() {
    let old = lines(1, &["alpha", "beta", "gamma", "delta"]);
    let new = lines(1, &["alpha", "inserted", "beta", "gamma", "delta"]);
    let found = boxes(old, new);
    assert_eq!(shown(&found), ["+inserted", "beta", "gamma", "delta"]);
    for diff in &found[1..] {
        assert_eq!(diff.edits, [BoxEdit::Moved { dx: 0.0, dy: 14.0 }]);
    }
}

#[test]
fn a_change_inside_the_tolerance_has_no_record() {
    let old = || page(vec![text("Total", 72.0, 100.0)]);
    let new = |offset: f32| page(vec![text("Total", 72.0 + offset, 100.0)]);
    let moved = |offset: f32, tolerance: f32| {
        let options = PageDiffOptions::with_tolerance(tolerance);
        let diff = page_diff(&[old()], &[new(offset)], &options).unwrap();
        !diff.is_unchanged()
    };
    assert!(!moved(0.25, 0.5));
    assert!(!moved(0.5, 0.5));
    assert!(moved(0.75, 0.5));
    assert!(!moved(0.75, 1.0));
    assert!(moved(0.25, 0.0));
    assert!(!moved(0.0, 0.0));
    for bad in [f32::NAN, f32::INFINITY, -4.0] {
        assert!(moved(0.25, bad), "{bad}");
        assert!(!moved(0.0, bad), "{bad}");
    }
}

#[test]
fn the_way_a_file_splits_its_text_does_not_count() {
    let whole = page(vec![text("Pay the full price now", 72.0, 100.0)]);
    let split = page(vec![
        text("price now", 137.0, 100.0),
        text("Pay", 72.0, 100.0),
        text("the full ", 92.0, 100.0),
    ]);
    assert_eq!(boxes(whole, split), []);

    let columns = |right: &str| {
        page(vec![
            text("left column", 72.0, 100.0),
            text(right, 320.0, 100.0),
        ])
    };
    let found = boxes(columns("right column"), columns("right side"));
    assert_eq!(shown(&found), ["right column>right side"]);

    let mut subset = line("ABCDEF+Serif", 10.0, "Total", point(72.0, 100.0));
    let mut other = subset.clone();
    subset.mcid = Some(4);
    other.font = "GHIJKL+Serif".into();
    let found = boxes(
        page(vec![PageItem::GlyphRun(subset)]),
        page(vec![PageItem::GlyphRun(other)]),
    );
    assert_eq!(found, []);
}

#[test]
fn a_bold_word_changes_the_style_of_its_line() {
    let bold = |word: &str| {
        let font = if word == "full" {
            "Serif-Bold"
        } else {
            "Serif"
        };
        font.to_owned()
    };
    let make = |font: &dyn Fn(&str) -> String| {
        let mut x = 72.0;
        let mut items = Vec::new();
        for word in ["pay", "the", "full", "price"] {
            items.push(PageItem::GlyphRun(line(
                &font(word),
                10.0,
                word,
                point(x, 100.0),
            )));
            x += 5.0 * word.len() as f32 + 5.0;
        }
        page(items)
    };
    let found = boxes(make(&|_| "Serif".to_owned()), make(&bold));
    assert_eq!(shown(&found), ["pay the full price"]);
    assert_eq!(found[0].edits, [BoxEdit::Style]);
}

#[test]
fn paths_images_and_annotations_are_boxes() {
    let base = || {
        let mut page = page(vec![
            PageItem::Path(frame(rect(72.0, 200.0, 272.0, 260.0))),
            image("Im1", rect(300.0, 200.0, 380.0, 260.0)),
        ]);
        let mut link = Annotation::new(AnnotationKind::Link, rect(72.0, 300.0, 140.0, 312.0));
        link.uri = Some("https://example.org/a".into());
        page.annotations.push(link);
        page
    };
    assert_eq!(boxes(base(), base()), []);

    let mut wider = base();
    wider.items[0] = PageItem::Path(frame(rect(72.0, 200.0, 292.0, 260.0)));
    let found = boxes(base(), wider);
    assert_eq!(found[0].kind, BoxKind::Path);
    assert_eq!(found[0].edits, [BoxEdit::Resized { dw: 20.0, dh: 0.0 }]);

    let mut filled = base();
    let mut path = frame(rect(72.0, 200.0, 272.0, 260.0));
    path.fill = Some(Fill::new(Color::Gray { level: 200 }));
    filled.items[0] = PageItem::Path(path);
    assert_eq!(boxes(base(), filled)[0].edits, [BoxEdit::Style]);

    let mut other = base();
    other.items[1] = image("Im2", rect(300.0, 200.0, 380.0, 260.0));
    let found = boxes(base(), other);
    assert_eq!((found[0].kind, found.len()), (BoxKind::Image, 1));
    assert_eq!(found[0].edits, [BoxEdit::Content]);

    let mut target = base();
    target.annotations[0].uri = Some("https://example.org/b".into());
    let found = boxes(base(), target);
    assert_eq!(
        shown(&found),
        ["https://example.org/a>https://example.org/b"]
    );

    let mut gone = base();
    gone.annotations.clear();
    gone.items.pop();
    assert_eq!(
        shown(&boxes(base(), gone)),
        ["-Image", "-https://example.org/a"]
    );
}

#[test]
fn an_invisible_item_does_not_count() {
    let mut hidden = GlyphRun::new("Serif", 10.0, "secret", rect(10.0, 10.0, 60.0, 20.0));
    hidden.opacity = 0.0;
    let old = lines(1, &["alpha"]);
    let mut new = old.clone();
    new.items.push(PageItem::GlyphRun(hidden));
    assert_eq!(boxes(old, new), []);
}

const TEXTS: [[&str; 3]; 6] = [
    ["cover sheet", "supply contract", "between two parties"],
    ["definitions apply", "goods means parts", "price means euro"],
    ["payment terms", "thirty days net", "interest on delay"],
    ["warranty period", "twelve months", "repair or replace"],
    [
        "limits of liability",
        "yearly charges cap",
        "no indirect loss",
    ],
    ["signature page", "name and title", "place and date"],
];

fn pages(order: &[usize]) -> Vec<Page> {
    let pages = order.iter().enumerate();
    pages.map(|(at, &n)| lines(at + 1, &TEXTS[n])).collect()
}

fn pairs(old: &[Page], new: &[Page]) -> Vec<(Option<u32>, Option<u32>)> {
    let number = |side: &Option<weavon_pages::page_diff::PageSide>| {
        side.as_ref().map(|side| side.number.get())
    };
    let diff = diff(old, new);
    let pairs = diff.pages.iter();
    pairs
        .map(|pair| (number(&pair.old), number(&pair.new)))
        .collect()
}

#[test]
fn pages_pair_by_their_text() {
    let all = pages(&[0, 1, 2, 3, 4, 5]);
    let both = |old, new| (Some(old), Some(new));
    assert_eq!(
        pairs(&all, &pages(&[0, 1, 3, 4, 5])),
        [
            both(1, 1),
            both(2, 2),
            (Some(3), None),
            both(4, 3),
            both(5, 4),
            both(6, 5)
        ]
    );
    assert_eq!(
        pairs(&pages(&[0, 1, 4]), &pages(&[0, 1, 2, 3, 4])),
        [
            both(1, 1),
            both(2, 2),
            (None, Some(3)),
            (None, Some(4)),
            both(3, 5)
        ]
    );
    // A page with a new text at the same place is one changed page.
    assert_eq!(
        pairs(&pages(&[0, 1, 2]), &pages(&[0, 5, 2])),
        [both(1, 1), both(2, 2), both(3, 3)]
    );
    assert_eq!(pairs(&[], &pages(&[0])), [(None, Some(1))]);
    assert_eq!(pairs(&pages(&[0]), &[]), [(Some(1), None)]);
    assert_eq!(pairs(&[], &[]), []);

    let mut edited = pages(&[0, 1, 3, 4, 5]);
    edited[2] = lines(
        3,
        &["warranty period", "sixteen months", "repair or replace"],
    );
    let diff = diff(&all, &edited);
    let changed: Vec<Vec<String>> = diff.pages.iter().map(|pair| shown(&pair.boxes)).collect();
    assert_eq!(changed[3], ["twelve months>sixteen months"]);
    assert_eq!(changed.iter().flatten().count(), 1);
    assert!(!diff.is_unchanged());
}

#[test]
fn a_page_with_a_new_size_is_changed() {
    let old = lines(1, &["alpha"]);
    let mut new = old.clone();
    new.boxes = PageBoxes::new(rect(0.0, 0.0, 595.0, 842.0));
    let diff = diff(&[old], &[new]);
    assert_eq!(diff.pages[0].boxes, []);
    assert!(!diff.is_unchanged());
    assert_eq!(diff.pages[0].new.as_ref().unwrap().size, (595.0, 842.0));
}

#[test]
fn the_fingerprint_tells_content_layout_and_ink_apart() {
    let print = |page: Page| {
        let diff = diff(&[page], &[]);
        diff.pages[0].old.as_ref().unwrap().fingerprint
    };
    let old = print(lines(1, &["alpha", "beta", "gamma"]));
    assert_eq!(old, print(lines(9, &["alpha", "beta", "gamma"])));
    assert_eq!(
        old.hashes(),
        (15_980_523_738_933_616_761, 2_484_502_504_821_355_003)
    );

    let moved = print(page(vec![
        text("alpha", 72.0, 100.0),
        text("beta", 72.0, 114.0),
        text("gamma", 72.0, 500.0),
    ]));
    assert!(old.same_content(&moved) && !old.same_layout(&moved));

    let block = |x: f32| {
        let mut path = frame(rect(x, 100.0, x + 200.0, 300.0));
        path.fill = Some(Fill::new(Color::BLACK));
        print(page(vec![PageItem::Path(path)]))
    };
    assert_eq!(block(50.0).distance(&block(50.0)), 0);
    let (near, far) = (
        block(50.0).distance(&block(54.0)),
        block(50.0).distance(&block(350.0)),
    );
    assert!(near <= 5 && far >= 30, "{near} {far}");
}

#[test]
fn the_caps_stop_a_comparison() {
    let list = pages(&[0, 1, 2]);
    let mut options = PageDiffOptions::default();
    options.max_pages = 2;
    let error = |what, limit| Err(PageDiffError::TooLarge { what, limit });
    assert_eq!(page_diff(&list, &[], &options), error("pages", 2));
    let mut options = PageDiffOptions::default();
    options.max_items = 8;
    assert_eq!(page_diff(&[], &list, &options), error("items", 8));
    options.max_items = 9;
    assert!(page_diff(&[], &list, &options).is_ok());

    let mut options = PageDiffOptions::default();
    options.max_comparisons = 0;
    let old = [lines(1, &["alpha one", "beta two"])];
    let new = [lines(1, &["alpha one", "beta three"])];
    let diff = page_diff(&old, &new, &options).unwrap();
    assert!(!diff.complete);
    let found = shown(&diff.pages[0].boxes);
    assert_eq!(found, ["-beta two", "+beta three"]);
    assert!(page_diff(&old, &old, &options).unwrap().complete);
}

/// Moves, edits, adds and removes boxes at random, and expects one record
/// for each change.
#[test]
fn the_records_name_each_random_change() {
    for seed in 0..400 {
        let rng = &mut Rng::new(seed);
        let count = 4 + rng.below(20);
        let mut old = empty(1);
        let mut new = empty(1);
        let mut expected: Vec<String> = Vec::new();
        for row in 0..count {
            let name = format!("line{row} item{row} text{row}");
            let (x, y) = (60.0 + rng.unit() * 40.0, 40.0 + row as f32 * 30.0);
            let item = |content: &str, dx: f32, dy: f32| text(content, x + dx, y + dy);
            match rng.below(6) {
                0 => {
                    old.items.push(item(&name, 0.0, 0.0));
                    expected.push(format!("-{name}"));
                }
                1 => {
                    new.items.push(item(&name, 0.0, 0.0));
                    expected.push(format!("+{name}"));
                }
                2 => {
                    old.items.push(item(&name, 0.0, 0.0));
                    new.items.push(item(&name, 5.0, 4.0));
                    expected.push(name);
                }
                3 => {
                    let edited = format!("line{row} item{row} word{row}");
                    old.items.push(item(&name, 0.0, 0.0));
                    new.items.push(item(&edited, 0.0, 0.0));
                    expected.push(format!("{name}>{edited}"));
                }
                _ => {
                    old.items.push(item(&name, 0.0, 0.0));
                    new.items.push(item(&name, 0.2, -0.2));
                }
            }
        }
        for at in (1..new.items.len()).rev() {
            new.items.swap(at, rng.below(at + 1));
        }
        let diffs = boxes(old.clone(), new.clone());
        assert_eq!(diffs, boxes(old, new), "seed {seed}");
        let mut found = shown(&diffs);
        found.sort();
        expected.sort();
        assert_eq!(found, expected, "seed {seed}");
    }
}
