use std::collections::BTreeSet;

use weavon_pages::{
    Color, Fill, FillRule, GlyphRun, OverlayBox, OverlayKind, OverlayOptions, Page, PageBoxes,
    PageImage, PageItem, PageNumber, PathOp, RenderError, Rotation, Stroke, TextRenderMode,
    Transform2D, ValidationError, VectorPath, render_overlay_svg, render_page_svg,
};

use crate::common::{line, point, realistic_page, rect};
use crate::xml::{self, Element};

const KINDS: [OverlayKind; 14] = [
    OverlayKind::Heading,
    OverlayKind::Paragraph,
    OverlayKind::Table,
    OverlayKind::TableCell,
    OverlayKind::Formula,
    OverlayKind::Figure,
    OverlayKind::Caption,
    OverlayKind::Header,
    OverlayKind::Footer,
    OverlayKind::FormField,
    OverlayKind::Footnote,
    OverlayKind::ListItem,
    OverlayKind::Code,
    OverlayKind::Suspicious,
];

const HOSTILE: &str = "<script>alert(\"x\")</script>&amp;'\u{1}]]>\u{FFFF}\t\n";

fn letter_page() -> Page {
    Page::new(
        PageNumber::FIRST,
        PageBoxes::new(rect(0.0, 0.0, 612.0, 792.0)),
    )
}

fn named<'a>(elements: &'a [Element], name: &str) -> Vec<&'a Element> {
    elements
        .iter()
        .filter(|element| element.name == name)
        .collect()
}

fn boxes(elements: &[Element]) -> Vec<&Element> {
    elements
        .iter()
        .filter(|element| element.attr("data-locator").is_some())
        .collect()
}

#[test]
fn a_page_preview_draws_each_item_in_display_space() {
    for index in 0..12 {
        let page = realistic_page(index);
        let svg = render_page_svg(&page, &OverlayOptions::default()).unwrap();
        let elements = xml::parse(&svg);
        let (width, height) = page.boxes.display_size();
        let root = &elements[0];
        assert_eq!(root.name, "svg");
        assert_eq!(
            root.attr("viewBox"),
            Some(format!("0 0 {width} {height}").as_str())
        );
        assert_eq!(
            root.attr("data-page"),
            Some((index + 1).to_string().as_str())
        );

        let count = |wanted: fn(&PageItem) -> bool| page.items.iter().filter(|i| wanted(i)).count();
        assert_eq!(
            named(&elements, "path").len(),
            count(|item| matches!(item, PageItem::Path(_)))
        );
        let runs: Vec<&GlyphRun> = page
            .items
            .iter()
            .filter_map(|item| match item {
                PageItem::GlyphRun(run) => Some(run),
                _ => None,
            })
            .collect();
        let texts = named(&elements, "text");
        assert_eq!(texts.len(), runs.len());
        for (run, text) in runs.iter().zip(texts) {
            assert_eq!(text.text, run.text);
            assert_eq!(text.num("x"), f64::from(run.glyphs[0].origin.x()));
            assert_eq!(text.num("y"), f64::from(run.glyphs[0].origin.y()));
            assert_eq!(text.num("font-size"), f64::from(run.font_size));
            let fill = if run.is_invisible() { "none" } else { "#" };
            assert!(text.attr("fill").unwrap().starts_with(fill));
        }
        let frames: Vec<_> = elements
            .iter()
            .filter(|element| element.attr("data-image").is_some())
            .collect();
        assert_eq!(
            frames.len(),
            count(|item| matches!(item, PageItem::Image(_)))
        );
        for frame in frames {
            assert_eq!(frame.attr("data-width"), Some("800"));
            assert_eq!(frame.attr("data-height"), Some("600"));
        }
    }
}

#[test]
fn paths_keep_their_segments_fill_rule_and_dashes() {
    let mut page = letter_page();
    let mut path = VectorPath::new(
        vec![
            PathOp::MoveTo {
                to: point(1.0, 2.0),
            },
            PathOp::LineTo {
                to: point(3.5, -0.0),
            },
            PathOp::CubicTo {
                c1: point(5.0, 6.0),
                c2: point(7.125, 8.0),
                to: point(9.0, 10.0),
            },
            PathOp::Close,
        ],
        rect(1.0, 0.0, 9.0, 10.0),
    );
    let mut fill = Fill::new(Color::Cmyk {
        c: 255,
        m: 0,
        y: 0,
        k: 0,
    });
    fill.rule = FillRule::EvenOdd;
    fill.opacity = 0.5;
    path.fill = Some(fill);
    let mut stroke = Stroke::new(Color::Gray { level: 128 }, 0.0);
    stroke.dash = vec![3.0, 1.5];
    stroke.dash_phase = 0.25;
    path.stroke = Some(stroke);
    page.items.push(PageItem::Path(path));

    let mut options = OverlayOptions::default();
    options.scale = 2.0;
    let elements = xml::parse(&render_page_svg(&page, &options).unwrap());
    let path = named(&elements, "path")[0];
    assert_eq!(path.attr("d"), Some("M1 2L3.5 0C5 6 7.125 8 9 10Z"));
    assert_eq!(path.attr("fill"), Some("#00ffff"));
    assert_eq!(path.attr("fill-opacity"), Some("0.5"));
    assert_eq!(path.attr("fill-rule"), Some("evenodd"));
    assert_eq!(path.attr("stroke"), Some("#808080"));
    assert_eq!(path.attr("stroke-width"), Some("0.5"), "one output pixel");
    assert_eq!(path.attr("stroke-dasharray"), Some("3 1.5"));
    assert_eq!(path.attr("stroke-dashoffset"), Some("0.25"));
}

#[test]
fn a_negative_dash_length_draws_a_solid_line() {
    for (dash, drawn) in [
        (vec![-3.0, 2.0], None),
        (vec![3.0, -0.5], None),
        (vec![0.0, 2.0], Some("0 2")),
    ] {
        let mut page = letter_page();
        let mut path = VectorPath::new(
            vec![
                PathOp::MoveTo {
                    to: point(10.0, 10.0),
                },
                PathOp::LineTo {
                    to: point(90.0, 10.0),
                },
            ],
            rect(10.0, 10.0, 90.0, 10.0),
        );
        let mut stroke = Stroke::new(Color::Gray { level: 0 }, 1.0);
        stroke.dash = dash;
        stroke.dash_phase = 1.0;
        path.stroke = Some(stroke);
        page.items.push(PageItem::Path(path));
        let elements = xml::parse(&render_page_svg(&page, &OverlayOptions::default()).unwrap());
        let path = named(&elements, "path")[0];
        assert_eq!(path.attr("stroke"), Some("#000000"));
        assert_eq!(path.attr("stroke-dasharray"), drawn);
        assert_eq!(
            path.attr("stroke-dashoffset"),
            drawn.map(|_| "1"),
            "{drawn:?}"
        );
    }
}

#[test]
fn a_turned_or_hidden_run_keeps_its_place() {
    let mut page = letter_page();
    let mut turned = line("Serif", 10.0, "up", point(100.0, 200.0));
    turned.transform = Transform2D::new([0.0, -1.0, -1.0, 0.0, 100.0, 200.0]).unwrap();
    let mut hidden = line("Serif", 8.0, "hidden", point(50.0, 60.0));
    hidden.render_mode = TextRenderMode::Invisible;
    page.items.push(PageItem::GlyphRun(turned));
    page.items.push(PageItem::GlyphRun(hidden));
    let elements = xml::parse(&render_page_svg(&page, &OverlayOptions::default()).unwrap());
    let texts = named(&elements, "text");
    assert_eq!(
        texts[0].attr("transform"),
        Some("matrix(0 -1 1 0 -100 300)")
    );
    assert_eq!(texts[0].attr("textLength"), Some("10"));
    assert_eq!(texts[1].attr("fill"), Some("none"));
    assert_eq!(texts[1].attr("transform"), None);
}

#[test]
fn hostile_text_is_escaped_and_the_locator_round_trips() {
    let mut page = letter_page();
    let mut run = GlyphRun::new(HOSTILE, 12.0, HOSTILE, rect(10.0, 10.0, 200.0, 24.0));
    run.color = Color::Rgba {
        r: 1,
        g: 2,
        b: 3,
        a: 128,
    };
    page.items.push(PageItem::GlyphRun(run));
    let image = PageImage::new(
        HOSTILE,
        1,
        1,
        rect(0.0, 0.0, 1.0, 1.0),
        Transform2D::IDENTITY,
    );
    page.items.push(PageItem::Image(image));
    let locator = "p1\"/><script>alert(1)</script>&\t\n\r'";
    let mut overlay = OverlayBox::new(locator, OverlayKind::Suspicious, rect(5.0, 5.0, 50.0, 50.0));
    overlay.label = Some(HOSTILE.to_string());
    overlay.reading_order = Some(1);

    let svg = render_overlay_svg(&page, &[overlay], &OverlayOptions::default()).unwrap();
    assert!(!svg.contains("<script"), "{svg}");
    assert!(!svg.contains("\u{1}") && !svg.contains("\u{FFFF}"));
    let elements = xml::parse(&svg);
    let shown = HOSTILE.replace(['\u{1}', '\u{FFFF}'], "\u{FFFD}");
    let texts = named(&elements, "text");
    assert_eq!(texts[0].text, shown);
    assert_eq!(texts[0].attr("font-family"), Some(shown.as_str()));
    assert_eq!(texts[0].attr("fill-opacity"), Some("0.502"));
    assert_eq!(texts.len(), 3, "the run, the badge and the label");
    assert_eq!(texts[2].text, shown);
    assert!(
        elements
            .iter()
            .any(|e| e.attr("data-image") == Some(shown.as_str()))
    );
    assert_eq!(boxes(&elements)[0].attr("data-locator"), Some(locator));
}

#[test]
fn a_locator_that_xml_cannot_hold_is_an_error() {
    let page = letter_page();
    let good = OverlayBox::new("ok", OverlayKind::Heading, rect(0.0, 0.0, 1.0, 1.0));
    for bad in ["a\u{0}", "\u{1B}[31m", "x\u{FFFE}"] {
        let wrong = OverlayBox::new(bad, OverlayKind::Heading, rect(0.0, 0.0, 1.0, 1.0));
        assert_eq!(
            render_overlay_svg(&page, &[good.clone(), wrong], &OverlayOptions::default()),
            Err(RenderError::InvalidBox { index: 1 })
        );
    }
}

#[test]
fn an_invalid_page_or_scale_is_an_error() {
    let mut page = letter_page();
    let mut run = GlyphRun::new("F", 10.0, "x", rect(0.0, 0.0, 1.0, 1.0));
    run.font_size = f32::NAN;
    page.items.push(PageItem::GlyphRun(run));
    assert_eq!(
        render_page_svg(&page, &OverlayOptions::default()),
        Err(RenderError::InvalidPage {
            rule: Some(ValidationError::NonFiniteNumber { item: 0 })
        })
    );
    for scale in [
        0.0,
        -1.0,
        f32::NAN,
        f32::INFINITY,
        OverlayOptions::MAX_SCALE * 1.01,
    ] {
        let mut options = OverlayOptions::default();
        options.scale = scale;
        assert_eq!(
            render_page_svg(&letter_page(), &options),
            Err(RenderError::InvalidOptions),
            "{scale}"
        );
    }
    let mut options = OverlayOptions::default();
    options.scale = OverlayOptions::MAX_SCALE;
    assert!(render_page_svg(&letter_page(), &options).is_ok());
}

#[test]
fn the_byte_limit_is_exact() {
    let page = realistic_page(3);
    let overlays: Vec<OverlayBox> = (0..40)
        .map(|index| {
            let mut overlay = OverlayBox::new(
                format!("b{index}"),
                KINDS[index % 14],
                rect(10.0, 10.0, 90.0, 40.0),
            );
            overlay.reading_order = Some(index as u32);
            overlay
        })
        .collect();
    let full = render_overlay_svg(&page, &overlays, &OverlayOptions::default()).unwrap();
    let mut options = OverlayOptions::default();
    options.max_svg_bytes = full.len();
    let exact = render_overlay_svg(&page, &overlays, &options).unwrap();
    assert_eq!(exact, full);
    assert!(exact.capacity() <= full.len());
    options.max_svg_bytes = full.len() - 1;
    assert_eq!(
        render_overlay_svg(&page, &overlays, &options),
        Err(RenderError::OutputLimit {
            limit: full.len() - 1
        })
    );
}

#[test]
fn many_boxes_or_a_hostile_page_stop_at_the_limit() {
    let overlays: Vec<OverlayBox> = (0..10_000)
        .map(|index| {
            OverlayBox::new(
                format!("b{index}"),
                OverlayKind::TableCell,
                rect(1.0, 1.0, 2.0, 2.0),
            )
        })
        .collect();
    let mut options = OverlayOptions::default();
    options.max_svg_bytes = 4096;
    assert_eq!(
        render_overlay_svg(&letter_page(), &overlays, &options),
        Err(RenderError::OutputLimit { limit: 4096 })
    );

    let mut page = letter_page();
    let run = GlyphRun::new("F", 10.0, "&".repeat(1000), rect(0.0, 0.0, 10.0, 10.0));
    page.items = vec![PageItem::GlyphRun(run); 1000];
    options.max_svg_bytes = 64 * 1024;
    assert_eq!(
        render_page_svg(&page, &options),
        Err(RenderError::OutputLimit { limit: 64 * 1024 })
    );
    options.max_svg_bytes = 0;
    assert_eq!(
        render_page_svg(&letter_page(), &options),
        Err(RenderError::OutputLimit { limit: 0 })
    );
}

#[test]
fn many_ordered_boxes_stop_at_the_limit() {
    let overlays: Vec<OverlayBox> = (0..200_000)
        .rev()
        .map(|order| {
            let mut overlay = OverlayBox::new(
                format!("b{order}"),
                OverlayKind::Paragraph,
                rect(1.0, 1.0, 2.0, 2.0),
            );
            overlay.reading_order = Some(order);
            overlay
        })
        .collect();
    for limit in [0, 4096] {
        let mut options = OverlayOptions::default();
        options.max_svg_bytes = limit;
        assert_eq!(
            render_overlay_svg(&letter_page(), &overlays, &options),
            Err(RenderError::OutputLimit { limit })
        );
    }
}

#[test]
fn the_arrow_marker_needs_two_shown_reading_orders() {
    let ordered = |locator: &str, order: Option<u32>| {
        let mut overlay = OverlayBox::new(
            locator,
            OverlayKind::Paragraph,
            rect(10.0, 10.0, 50.0, 50.0),
        );
        overlay.reading_order = order;
        overlay
    };
    let markers = |overlays: &[OverlayBox], show_reading_order: bool| {
        let mut options = OverlayOptions::default();
        options.show_reading_order = show_reading_order;
        let svg = render_overlay_svg(&letter_page(), overlays, &options).unwrap();
        named(&xml::parse(&svg), "marker").len()
    };
    let one = [
        ordered("a", None),
        ordered("b", Some(1)),
        ordered("c", None),
    ];
    let two = [
        ordered("a", Some(2)),
        ordered("b", None),
        ordered("c", Some(1)),
    ];
    assert_eq!(markers(&[], true), 0);
    assert_eq!(markers(&one, true), 0);
    assert_eq!(markers(&two, true), 1);
    assert_eq!(markers(&two, false), 0);
}

#[test]
fn the_output_is_deterministic_with_canonical_numbers() {
    let mut page = realistic_page(4);
    page.boxes = page.boxes.with_rotation(Rotation::Deg270);
    let overlay = OverlayBox::new(
        "x",
        OverlayKind::Figure,
        rect(-0.0, 1.0 / 3.0, 2.0 / 3.0, 7.0),
    );
    let mut options = OverlayOptions::default();
    options.scale = 300.0 / 72.0;
    let first = render_overlay_svg(&page, std::slice::from_ref(&overlay), &options).unwrap();
    let second = render_overlay_svg(&page, &[overlay], &options).unwrap();
    assert_eq!(first, second);
    for element in xml::parse(&first) {
        for (key, value) in &element.attributes {
            if !matches!(
                key.as_str(),
                "x" | "y" | "width" | "height" | "font-size" | "stroke-width"
            ) {
                continue;
            }
            let decimals = value.split('.').nth(1).map_or(0, str::len);
            assert!(
                decimals <= 3 && !value.ends_with('0') || !value.contains('.'),
                "{key}={value}"
            );
            assert!(
                value != "-0" && value.parse::<f64>().unwrap().is_finite(),
                "{key}={value}"
            );
        }
    }
    let elements = xml::parse(&first);
    let figure = boxes(&elements)[0];
    assert_eq!(
        (figure.attr("x"), figure.attr("y"), figure.attr("width")),
        (Some("0"), Some("0.333"), Some("0.667"))
    );
}

#[test]
fn reading_order_numbers_and_joins_the_boxes() {
    let page = letter_page();
    let mut overlays = Vec::new();
    for (locator, order, x) in [
        ("c", Some(3), 300.0),
        ("a", Some(1), 100.0),
        ("n", None, 400.0),
        ("b", Some(2), 200.0),
    ] {
        let mut overlay = OverlayBox::new(
            locator,
            OverlayKind::Paragraph,
            rect(x, 100.0, x + 50.0, 150.0),
        );
        overlay.reading_order = order;
        overlays.push(overlay);
    }
    let elements =
        xml::parse(&render_overlay_svg(&page, &overlays, &OverlayOptions::default()).unwrap());
    let orders: Vec<Option<&str>> = boxes(&elements)
        .iter()
        .map(|e| e.attr("data-order"))
        .collect();
    assert_eq!(orders, [Some("3"), Some("1"), None, Some("2")]);
    let lines = named(&elements, "line");
    let joins: Vec<(f64, f64)> = lines.iter().map(|l| (l.num("x1"), l.num("x2"))).collect();
    assert_eq!(joins, [(125.0, 225.0), (225.0, 325.0)]);
    assert!(
        lines
            .iter()
            .all(|l| l.attr("marker-end") == Some("url(#weavon-page-1-arrow)"))
    );
    let badges: Vec<&str> = named(&elements, "text")
        .iter()
        .filter(|t| t.text.parse::<u32>().is_ok())
        .map(|t| t.text.as_str())
        .collect();
    assert_eq!(badges, ["1", "2", "3"]);
    assert_eq!(named(&elements, "circle").len(), 3);

    let mut options = OverlayOptions::default();
    options.show_reading_order = false;
    options.show_labels = false;
    options.show_page_items = false;
    let quiet = xml::parse(&render_overlay_svg(&page, &overlays, &options).unwrap());
    assert!(named(&quiet, "line").is_empty() && named(&quiet, "circle").is_empty());
    assert!(named(&quiet, "text").is_empty());
    assert_eq!(boxes(&quiet).len(), 4);
    assert_eq!(boxes(&quiet)[0].attr("data-order"), Some("3"));
}

#[test]
fn each_kind_has_its_own_name_and_look() {
    let page = letter_page();
    let overlays: Vec<OverlayBox> = KINDS
        .iter()
        .map(|&kind| OverlayBox::new(kind.name(), kind, rect(10.0, 10.0, 20.0, 20.0)))
        .collect();
    let elements =
        xml::parse(&render_overlay_svg(&page, &overlays, &OverlayOptions::default()).unwrap());
    let drawn = boxes(&elements);
    let names: BTreeSet<&str> = KINDS.iter().map(|kind| kind.name()).collect();
    assert_eq!(names.len(), KINDS.len());
    let looks: BTreeSet<(Option<&str>, Option<&str>)> = drawn
        .iter()
        .map(|e| (e.attr("stroke"), e.attr("stroke-dasharray")))
        .collect();
    assert_eq!(looks.len(), KINDS.len());
    for (element, kind) in drawn.iter().zip(KINDS) {
        assert_eq!(element.attr("data-kind"), Some(kind.name()));
        assert_eq!(element.attr("fill"), element.attr("stroke"));
    }
    let labels: Vec<&str> = named(&elements, "text")
        .iter()
        .map(|t| t.text.as_str())
        .collect();
    assert_eq!(labels, KINDS.map(OverlayKind::name));
    assert_eq!(OverlayKind::TableCell.name(), "table-cell");
}
