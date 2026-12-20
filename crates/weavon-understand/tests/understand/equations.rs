use weavon_ast::{Block, Inline};
use weavon_pages::{OverlayKind, Page, Rect};
use weavon_understand::{BlockKind, UnderstandOptions, understand_page};

use crate::common::{
    SERIF, context, image, lines, page, rule, summary_of, text, texts, understand,
};

const MATH: &str = "ABCDEF+CMMI10";
const SYMBOLS: &str = "ABCDEF+CMSY10";
const ITALIC: &str = "Times-Italic";

fn kinds_of(page: &Page) -> Vec<(BlockKind, String)> {
    let understood = understand(page, None);
    let kinds = understood.blocks.iter().map(|block| block.source.kind);
    kinds.zip(texts(&understood)).collect()
}

fn row(page: &mut Page, baseline: f32, runs: &[(&str, f32, f32, &str)]) -> Rect {
    let mut x = 200.0;
    runs.iter()
        .map(|&(font, size, rise, words)| {
            let bbox = text(page, font, size, x, baseline - rise, words);
            x = bbox.x1();
            bbox
        })
        .reduce(|a, b| a.union(b).unwrap())
        .unwrap()
}

#[test]
fn a_formula_on_its_own_line_is_an_equation() {
    let mut page = page(1);
    lines(&mut page, 72.0, 200.0, &["The energy of a body at rest is"]);
    let formula = row(
        &mut page,
        230.0,
        &[
            (MATH, 10.0, 0.0, "E"),
            (SERIF, 10.0, 0.0, " = "),
            (MATH, 10.0, 0.0, "mc"),
            (SERIF, 7.0, 4.0, "2"),
        ],
    );
    lines(&mut page, 72.0, 260.0, &["where c is the speed of light."]);

    let understood = understand(&page, None);

    assert_eq!(
        texts(&understood),
        [
            "The energy of a body at rest is",
            "E = mc2",
            "where c is the speed of light."
        ]
    );
    let equation = &understood.blocks[1];
    assert_eq!(equation.source.kind, BlockKind::Equation);
    assert_eq!(equation.source.bbox, formula);
    let Block::Para(inlines) = &equation.block else {
        panic!("{equation:?}");
    };
    assert_eq!(
        inlines.last(),
        Some(&Inline::Superscript(vec![Inline::Str("2".into())]))
    );
    for other in [0, 2] {
        assert_eq!(understood.blocks[other].source.kind, BlockKind::Paragraph);
    }
}

#[test]
fn a_formula_needs_no_math_font() {
    for formula in ["∑ x = 1", "a ≤ b", "sin x ≈ x", "∀ x ∈ A"] {
        let mut page = page(1);
        text(&mut page, SERIF, 10.0, 200.0, 230.0, formula);
        assert_eq!(
            kinds_of(&page),
            [(BlockKind::Equation, formula.to_owned())],
            "{formula}"
        );
    }
    let mut page = page(1);
    row(
        &mut page,
        230.0,
        &[(ITALIC, 10.0, 0.0, "mc"), (SERIF, 10.0, 0.0, " ≥ 4")],
    );
    assert_eq!(
        kinds_of(&page),
        [(BlockKind::Equation, "mc ≥ 4".to_owned())]
    );
}

#[test]
fn text_with_a_formula_inside_stays_text() {
    let rows: [&[(&str, f32, f32, &str)]; 5] = [
        &[(SERIF, 10.0, 0.0, "Let "), (MATH, 10.0, 0.0, "x = y")],
        &[(MATH, 10.0, 0.0, "x = y"), (SERIF, 10.0, 0.0, " holds")],
        &[(ITALIC, 10.0, 0.0, "where "), (MATH, 10.0, 0.0, "x = y")],
        &[(SERIF, 10.0, 0.0, "PATH = 4")],
        &[(SERIF, 10.0, 0.0, "x = 4")],
    ];
    for runs in rows {
        let mut page = page(1);
        row(&mut page, 230.0, runs);
        let kinds = kinds_of(&page);
        assert_eq!(kinds.len(), 1, "{kinds:?}");
        assert_eq!(kinds[0].0, BlockKind::Paragraph, "{kinds:?}");
    }
}

#[test]
fn the_limits_of_a_sum_belong_to_its_equation() {
    let mut page = page(1);
    let above = text(&mut page, MATH, 7.0, 203.0, 221.0, "n");
    let middle = row(
        &mut page,
        231.0,
        &[(SYMBOLS, 10.0, 0.0, "∑"), (MATH, 10.0, 0.0, " a = b")],
    );
    let below = text(&mut page, MATH, 7.0, 200.0, 240.0, "i=1");

    let understood = understand(&page, None);

    assert_eq!(understood.blocks.len(), 1, "{:?}", texts(&understood));
    let source = &understood.blocks[0].source;
    assert_eq!(source.kind, BlockKind::Equation);
    assert_eq!(
        source.bbox,
        above.union(middle).unwrap().union(below).unwrap()
    );
}

#[test]
fn equations_with_space_between_them_stay_apart() {
    let mut page = page(1);
    text(&mut page, MATH, 10.0, 200.0, 230.0, "a = b");
    text(&mut page, MATH, 10.0, 200.0, 260.0, "c = d");
    assert_eq!(
        kinds_of(&page),
        ["a = b", "c = d"].map(|formula| (BlockKind::Equation, formula.to_owned()))
    );
}

#[test]
fn a_formula_below_a_list_belongs_to_the_list_only_when_the_list_goes_on() {
    let sheet = |next: &str| {
        let mut page = page(1);
        lines(&mut page, 72.0, 200.0, &["• Pens", "• Ink"]);
        text(&mut page, MATH, 10.0, 200.0, 236.0, "a = b");
        lines(&mut page, 72.0, 260.0, &[next]);
        kinds_of(&page)
    };
    let kinds = |found: Vec<(BlockKind, String)>| -> Vec<BlockKind> {
        found.into_iter().map(|(kind, _)| kind).collect()
    };
    assert_eq!(kinds(sheet("• Paper")), [BlockKind::BulletList]);
    assert_eq!(
        kinds(sheet("The text goes on.")),
        [
            BlockKind::BulletList,
            BlockKind::Equation,
            BlockKind::Paragraph
        ]
    );
}

#[test]
fn an_overlay_box_shows_each_block_with_its_kind_and_its_locator() {
    let sheet = |number: u32| {
        let mut page = page(number);
        text(&mut page, SERIF, 9.0, 72.0, 40.0, "Quarterly Report");
        text(&mut page, SERIF, 16.0, 72.0, 130.0, "Revenue");
        lines(&mut page, 72.0, 150.0, &["Revenue rose in each region."]);
        text(&mut page, MATH, 10.0, 200.0, 180.0, "a = b");
        lines(&mut page, 72.0, 210.0, &["• Pens", "• Ink"]);
        for (y, cells) in [(290.0, ["Item", "Count"]), (306.0, ["Pens", "12"])] {
            text(&mut page, SERIF, 10.0, 76.0, y, cells[0]);
            text(&mut page, SERIF, 10.0, 206.0, y, cells[1]);
        }
        for y in [278.0, 294.0, 310.0] {
            rule(&mut page, 72.0, y, 332.0, y);
        }
        for x in [72.0, 202.0, 332.0] {
            rule(&mut page, x, 278.0, x, 310.0);
        }
        image(
            &mut page,
            "img-1",
            Rect::new(150.0, 400.0, 450.0, 560.0).unwrap(),
        );
        text(&mut page, SERIF, 9.0, 300.0, 760.0, &number.to_string());
        page
    };
    let summary = summary_of((5..=8).map(sheet));
    let mut options = UnderstandOptions::default();
    options.keep_headers_footers = true;
    let understood = understand_page(&sheet(7), Some(&summary), &options, &context()).unwrap();

    let boxes = understood.overlay_boxes("q#3.pdf").unwrap();

    let found: Vec<(OverlayKind, Option<u32>, String)> = boxes
        .iter()
        .map(|shown| (shown.kind, shown.reading_order, shown.locator.to_string()))
        .collect();
    let expected: Vec<(OverlayKind, Option<u32>, String)> = (1..)
        .zip([
            OverlayKind::Header,
            OverlayKind::Heading,
            OverlayKind::Paragraph,
            OverlayKind::Formula,
            OverlayKind::ListItem,
            OverlayKind::Table,
            OverlayKind::Figure,
            OverlayKind::Footer,
        ])
        .map(|(order, kind)| (kind, Some(order), format!("q%233.pdf#p7/b{order}")))
        .collect();
    assert_eq!(found, expected);
    for (shown, block) in boxes.iter().zip(&understood.blocks) {
        assert_eq!(shown.bbox, block.source.bbox);
    }
    assert!(understood.overlay_boxes("").is_err());
}
