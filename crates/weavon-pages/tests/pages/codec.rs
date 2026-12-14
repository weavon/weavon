use weavon_pages::{
    Annotation, AnnotationKind, Color, EncodeError, Fill, FillRule, GlyphRun, Page, PageBoxes,
    PageImage, PageItem, PageNumber, PathOp, Rotation, Stroke, StructChild, StructNode,
    TextRenderMode, Transform2D, ValidationError, VectorPath, WritingDirection,
};

use crate::common::{Rng, line, page_number, point, realistic_page, rect};

fn every_variant_page() -> Page {
    let boxes = PageBoxes::new(rect(-10.0, -20.0, 600.0, 800.0))
        .with_crop(rect(0.0, 0.0, 590.0, 790.0))
        .with_bleed(rect(-5.0, -5.0, 595.0, 795.0))
        .with_trim(rect(5.0, 5.0, 585.0, 785.0))
        .with_art(rect(20.0, 20.0, 570.0, 770.0))
        .with_rotation(Rotation::Deg270);
    let mut page = Page::new(page_number(u32::MAX as usize), boxes);
    let colors = [
        Color::Transparent,
        Color::BLACK,
        Color::Rgba {
            r: 1,
            g: 2,
            b: 3,
            a: 4,
        },
        Color::Cmyk {
            c: 5,
            m: 6,
            y: 7,
            k: 8,
        },
    ];
    let directions = [
        WritingDirection::HorizontalLtr,
        WritingDirection::HorizontalRtl,
        WritingDirection::VerticalRl,
        WritingDirection::VerticalLr,
    ];
    for mode in 0..8 {
        let mut run = line("F", 7.5, "ﬁx \u{0}", point(1.0, 2.0 + f32::from(mode)));
        run.render_mode = TextRenderMode::from_pdf(mode).unwrap();
        run.color = colors[usize::from(mode) % colors.len()];
        run.direction = directions[usize::from(mode) % directions.len()];
        run.mcid = Some(u32::MAX);
        run.node_id = Some(u64::MAX);
        run.clipped_out = mode == 7;
        run.opacity = -0.0;
        page.items.push(PageItem::GlyphRun(run));
    }
    page.items
        .push(PageItem::GlyphRun(line("", 0.0, "", point(0.0, 0.0))));
    let mut path = VectorPath::new(
        vec![
            PathOp::MoveTo {
                to: point(0.0, 0.0),
            },
            PathOp::LineTo {
                to: point(1.0, 0.0),
            },
            PathOp::CubicTo {
                c1: point(1.0, 1.0),
                c2: point(0.0, 1.0),
                to: point(0.0, 0.5),
            },
            PathOp::Close,
        ],
        rect(0.0, 0.0, 1.0, 1.0),
    );
    let mut fill = Fill::new(Color::Gray { level: 200 });
    fill.rule = FillRule::EvenOdd;
    path.fill = Some(fill);
    path.stroke = Some(Stroke::new(Color::Transparent, 0.0));
    path.mcid = Some(0);
    page.items.push(PageItem::Path(path));
    page.items.push(PageItem::Path(VectorPath::new(
        Vec::new(),
        rect(0.0, 0.0, 0.0, 0.0),
    )));
    let transform = Transform2D::new([0.0, -1.0, 1.0, 0.0, -5.5, 1e-7]).unwrap();
    let mut image = PageImage::new("", 0, u32::MAX, rect(-1.0, -1.0, 1.0, 1.0), transform);
    image.node_id = Some(0);
    page.items.push(PageItem::Image(image));

    let kinds = [
        AnnotationKind::Link,
        AnnotationKind::Widget,
        AnnotationKind::TextNote,
        AnnotationKind::Highlight,
        AnnotationKind::Redaction,
        AnnotationKind::Other {
            subtype: String::from("3D"),
        },
        AnnotationKind::Other {
            subtype: String::new(),
        },
    ];
    for kind in kinds {
        let mut annotation = Annotation::new(kind, rect(1.0, 1.0, 2.0, 2.0));
        annotation.contents = Some(String::from("note"));
        annotation.uri = Some(String::new());
        annotation.dest_page = Some(PageNumber::FIRST);
        annotation.field_name = Some(String::from("name"));
        annotation.field_value = Some(String::from("väl"));
        annotation.hidden = true;
        annotation.printable = true;
        page.annotations.push(annotation);
    }
    let mut node = StructNode::new("Table");
    node.node_id = Some(7);
    node.alt = Some(String::from("alt"));
    node.actual_text = Some(String::from("actual"));
    node.lang = Some(String::from("de-CH"));
    node.children = vec![
        StructChild::Node(1),
        StructChild::Content {
            page: PageNumber::FIRST,
            mcid: u32::MAX,
        },
    ];
    page.structure.push(node);
    page.structure.push(StructNode::new(""));
    page
}

fn samples() -> Vec<Page> {
    let mut pages = vec![
        Page::new(PageNumber::FIRST, PageBoxes::new(rect(0.0, 0.0, 1.0, 1.0))),
        every_variant_page(),
    ];
    pages.extend([0, 1, 2, 7, 10, 4_999].map(realistic_page));
    pages
}

#[test]
fn each_page_round_trips_to_the_same_page_and_the_same_bytes() {
    for page in samples() {
        let bytes = page.encode().unwrap();
        let decoded = Page::decode(&bytes).unwrap();
        assert_eq!(decoded, page);
        assert_eq!(decoded.encode().unwrap(), bytes);
    }
}

#[test]
fn equal_pages_give_equal_bytes() {
    let page = realistic_page(3);
    let mut spare = page.clone();
    spare.items.reserve(100);
    spare.structure.shrink_to_fit();
    assert_eq!(spare.encode().unwrap(), page.encode().unwrap());
    assert_ne!(realistic_page(4).encode().unwrap(), page.encode().unwrap());
}

fn run_of(page: &mut Page) -> &mut GlyphRun {
    match &mut page.items[0] {
        PageItem::GlyphRun(run) => run,
        other => panic!("item 0 is not a run: {other:?}"),
    }
}

fn path_of(page: &mut Page) -> &mut VectorPath {
    match &mut page.items[1] {
        PageItem::Path(path) => path,
        other => panic!("item 1 is not a path: {other:?}"),
    }
}

fn stroke_of(page: &mut Page) -> &mut Stroke {
    path_of(page).stroke.as_mut().unwrap()
}

fn painted_page() -> Page {
    let mut page = Page::new(PageNumber::FIRST, PageBoxes::new(rect(0.0, 0.0, 1.0, 1.0)));
    let mut path = VectorPath::new(Vec::new(), rect(0.0, 0.0, 1.0, 1.0));
    path.fill = Some(Fill::new(Color::BLACK));
    let mut stroke = Stroke::new(Color::BLACK, 1.0);
    stroke.dash = vec![1.0];
    path.stroke = Some(stroke);
    page.items = vec![
        PageItem::GlyphRun(line("F", 10.0, "a", point(0.0, 1.0))),
        PageItem::Path(path),
    ];
    page
}

type SetFloat = fn(&mut Page, f32);

const SCALARS: [(&str, usize, SetFloat); 8] = [
    ("font size", 0, |page, value| run_of(page).font_size = value),
    ("run opacity", 0, |page, value| run_of(page).opacity = value),
    ("glyph advance", 0, |page, value| {
        run_of(page).glyphs[0].advance = value;
    }),
    ("fill opacity", 1, |page, value| {
        path_of(page).fill.as_mut().unwrap().opacity = value;
    }),
    ("stroke opacity", 1, |page, value| {
        stroke_of(page).opacity = value;
    }),
    ("stroke width", 1, |page, value| {
        stroke_of(page).width = value
    }),
    ("dash length", 1, |page, value| {
        stroke_of(page).dash[0] = value
    }),
    ("dash phase", 1, |page, value| {
        stroke_of(page).dash_phase = value;
    }),
];

#[test]
fn a_finite_scalar_float_keeps_its_bits() {
    let values = [
        -0.0,
        f32::from_bits(1),
        f32::MAX,
        -f32::MIN_POSITIVE,
        f32::MIN,
        0.1,
        -3.5,
        1e-40,
    ];
    let mut page = painted_page();
    for ((_, _, set), value) in SCALARS.into_iter().zip(values) {
        set(&mut page, value);
    }
    let bytes = page.encode().unwrap();
    let decoded = Page::decode(&bytes).unwrap();
    assert_eq!(decoded, page);
    assert_eq!(decoded.encode().unwrap(), bytes);
    for value in values {
        let found = bytes
            .windows(4)
            .filter(|window| *window == value.to_le_bytes())
            .count();
        assert!(found > 0, "{value:?} lost its bits");
    }
}

#[test]
fn a_scalar_float_that_is_not_finite_fails() {
    for (index, (name, item, set)) in SCALARS.into_iter().enumerate() {
        let marker = 0.25 + index as f32 / 64.0;
        let mut page = painted_page();
        set(&mut page, marker);
        let good = page.encode().unwrap();
        let at: Vec<usize> = good
            .windows(4)
            .enumerate()
            .filter(|(_, window)| *window == marker.to_le_bytes())
            .map(|(at, _)| at)
            .collect();
        assert_eq!(at.len(), 1, "{name}");
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut bytes = good.clone();
            bytes[at[0]..at[0] + 4].copy_from_slice(&bad.to_le_bytes());
            let error = Page::decode(&bytes).unwrap_err();
            assert_eq!(error.offset(), at[0], "{name} {bad}");
            assert!(
                error.to_string().ends_with("number is not finite"),
                "{name} {bad}: {error}"
            );

            let mut broken = page.clone();
            set(&mut broken, bad);
            let invalid = ValidationError::NonFiniteNumber { item };
            assert_eq!(broken.validate(), Err(invalid), "{name} {bad}");
            assert_eq!(broken.encode(), Err(EncodeError::Invalid(invalid)));
        }
    }
}

#[test]
fn each_cut_of_the_bytes_fails() {
    let bytes = every_variant_page().encode().unwrap();
    for len in 0..bytes.len() {
        let error = Page::decode(&bytes[..len]).unwrap_err();
        assert!(error.offset() <= len, "{error}");
    }
}

#[test]
fn a_damaged_byte_gives_an_error_or_a_page_with_exactly_those_bytes() {
    let mut rng = Rng::new(42);
    for (sample, page) in samples().into_iter().enumerate() {
        let bytes = page.encode().unwrap();
        let positions: Vec<usize> = if sample < 2 {
            (0..bytes.len()).collect()
        } else {
            (0..100).map(|_| rng.below(bytes.len())).collect()
        };
        for position in positions {
            for value in [0x00, 0xFF, rng.next() as u8, bytes[position] ^ 0x80] {
                let mut damaged = bytes.clone();
                damaged[position] = value;
                if let Ok(decoded) = Page::decode(&damaged) {
                    assert_eq!(
                        decoded.encode().unwrap(),
                        damaged,
                        "byte {position} = {value}"
                    );
                }
            }
        }
    }
}

#[test]
fn random_bytes_after_a_valid_header_never_panic() {
    let mut rng = Rng::new(7);
    let header = realistic_page(0).encode().unwrap()[..10].to_vec();
    for _ in 0..20_000 {
        let mut bytes = header.clone();
        bytes.extend((0..rng.below(300)).map(|_| rng.next() as u8));
        if let Ok(page) = Page::decode(&bytes) {
            assert_eq!(page.encode().unwrap(), bytes);
        }
    }
}

#[test]
fn a_count_larger_than_the_input_fails_before_any_allocation() {
    let page = Page::new(PageNumber::FIRST, PageBoxes::new(rect(0.0, 0.0, 1.0, 1.0)));
    let mut bytes = page.encode().unwrap();
    let items_count = 4 + 2 + 4 + 16 + 4 + 1;
    assert_eq!(bytes[items_count..items_count + 4], [0, 0, 0, 0]);
    bytes[items_count..items_count + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let error = Page::decode(&bytes).unwrap_err();
    assert_eq!(error.offset(), items_count);
    assert_eq!(
        error.to_string(),
        "invalid page encoding at byte 31: count larger than the remaining bytes allow"
    );

    let smallest_item = 1 + 4 + 1 + 1 + 16 + 1 + 1;
    bytes[items_count..items_count + 4].copy_from_slice(&1u32.to_le_bytes());
    bytes.resize(items_count + 4 + smallest_item - 1, 0);
    let error = Page::decode(&bytes).unwrap_err();
    assert_eq!(error.offset(), items_count);
    assert!(
        error
            .to_string()
            .ends_with("count larger than the remaining bytes allow"),
        "{error}"
    );
}

#[test]
fn a_forged_path_count_fails_at_the_first_path_operator() {
    let media = rect(0.0, 0.0, 1.0, 1.0);
    let mut page = Page::new(PageNumber::FIRST, PageBoxes::new(media));
    page.items
        .push(PageItem::Path(VectorPath::new(Vec::new(), media)));
    let mut bytes = page.encode().unwrap();
    let ops_count = 4 + 2 + 4 + 21 + 4 + 1;
    assert_eq!(bytes[ops_count..ops_count + 4], [0, 0, 0, 0]);
    bytes[ops_count..ops_count + 4].copy_from_slice(&1_000_000u32.to_le_bytes());
    let first_op = ops_count + 4;
    bytes.splice(first_op..first_op, vec![0xFF; 1_000_000]);
    let error = Page::decode(&bytes).unwrap_err();
    assert_eq!(error.offset(), first_op);
    assert!(error.to_string().ends_with("unknown tag"), "{error}");
}

#[test]
fn the_decoder_names_the_first_wrong_byte() {
    let page = Page::new(PageNumber::FIRST, PageBoxes::new(rect(0.0, 0.0, 1.0, 1.0)));
    let good = page.encode().unwrap();
    let change = |at: usize, with: &[u8]| {
        let mut bytes = good.clone();
        bytes[at..at + with.len()].copy_from_slice(with);
        Page::decode(&bytes).unwrap_err()
    };
    let rect_reason = "rectangle is not finite, ordered and canonical";
    let negative_zero = (-0.0f32).to_le_bytes();
    let widest = [-f32::MAX, 0.0, f32::MAX].map(f32::to_le_bytes).concat();
    let cases = [
        (change(0, b"WVP4"), 0, "no WVP3 magic bytes"),
        (change(4, &2u16.to_le_bytes()), 4, "unknown version"),
        (change(6, &0u32.to_le_bytes()), 6, "page number 0"),
        (
            change(10, &f32::NAN.to_le_bytes()),
            10,
            "number is not finite",
        ),
        (change(18, &(-1.0f32).to_le_bytes()), 10, rect_reason),
        (change(10, &negative_zero), 10, rect_reason),
        (change(18, &negative_zero), 10, rect_reason),
        (change(10, &widest), 10, rect_reason),
        (change(26, &[2]), 26, "unknown tag"),
        (change(30, &[4]), 30, "unknown tag"),
    ];
    for (error, offset, reason) in cases {
        assert_eq!(error.offset(), offset, "{error}");
        assert!(error.to_string().ends_with(reason), "{error}");
    }

    let mut trailing = good.clone();
    trailing.push(0);
    assert_eq!(Page::decode(&trailing).unwrap_err().offset(), good.len());

    let mut path = page.clone();
    path.items.push(PageItem::Path(VectorPath::new(
        vec![PathOp::MoveTo {
            to: point(1.0, 2.0),
        }],
        rect(1.0, 2.0, 1.0, 2.0),
    )));
    let mut bytes = path.encode().unwrap();
    let to = [1.0f32, 2.0].map(f32::to_le_bytes).concat();
    let at = bytes
        .windows(to.len())
        .position(|window| window == to)
        .unwrap();
    bytes[at..at + 4].copy_from_slice(&negative_zero);
    let error = Page::decode(&bytes).unwrap_err();
    assert_eq!(error.offset(), at);
    assert!(
        error
            .to_string()
            .ends_with("point is not finite and canonical")
    );

    let mut text = realistic_page(0);
    text.structure[0].role = String::from("AB");
    let mut bytes = text.encode().unwrap();
    let at = 4 + bytes
        .windows(6)
        .position(|window| window == [2, 0, 0, 0, b'A', b'B'])
        .unwrap();
    bytes[at] = 0xC3;
    let error = Page::decode(&bytes).unwrap_err();
    assert_eq!(error.offset(), at);
    assert!(error.to_string().ends_with("text is not UTF-8"));
}
