//! Short constructors for the parts of a test deck.

use weavon_pptx_scene::color::{ColorSource, Rgb, SchemeColor};
use weavon_pptx_scene::geometry::{Emu, Point, Rect, Size, Xfrm};
use weavon_pptx_scene::scene::{Content, Drawing, SlideSection};
use weavon_pptx_scene::source::*;
use weavon_pptx_scene::units::{FontSize, Percent};
use weavon_pptx_scene::{Limits, Lowered, WarningKind, lower};

pub(crate) fn emu(n: i64) -> Emu {
    Emu::new(n).unwrap()
}

pub(crate) fn rect(x: i64, y: i64, w: i64, h: i64) -> Rect {
    Rect::new(Point::new(emu(x), emu(y)), Size::new(emu(w), emu(h)))
}

pub(crate) fn at(x: i64, y: i64, w: i64, h: i64) -> Xfrm {
    let rect = rect(x, y, w, h);
    Xfrm::at(rect.origin, rect.size)
}

pub(crate) fn pct(thousandths: i32) -> Percent {
    Percent::new(thousandths)
}

pub(crate) fn scheme(name: &str) -> ColorSource {
    ColorSource::scheme(SchemeColor::from_name(name).unwrap())
}

pub(crate) fn hex(text: &str) -> Rgb {
    Rgb::parse(text).unwrap()
}

pub(crate) fn paragraph(text: &str) -> Paragraph {
    Paragraph {
        runs: vec![Run::text(text)],
        ..Paragraph::default()
    }
}

pub(crate) fn at_level(level: u8, text: &str) -> Paragraph {
    Paragraph {
        level,
        ..paragraph(text)
    }
}

pub(crate) fn body(paragraphs: Vec<Paragraph>) -> TextBody {
    TextBody {
        paragraphs,
        ..TextBody::default()
    }
}

pub(crate) fn sized(hundredths: i64) -> ParaSource {
    ParaSource {
        run: RunSource {
            size: Some(FontSize::new(hundredths)),
            ..RunSource::default()
        },
        ..ParaSource::default()
    }
}

pub(crate) fn shape(name: &str, xfrm: Option<Xfrm>, shape: Shape) -> Element {
    Element {
        name: name.to_owned(),
        xfrm,
        kind: ElementKind::Shape(Box::new(shape)),
        ..Element::default()
    }
}

pub(crate) fn text_box(xfrm: Xfrm, text: &str) -> Element {
    shape(text, Some(xfrm), with_text(body(vec![paragraph(text)])))
}

pub(crate) fn placeholder(
    kind: PlaceholderKind,
    index: u32,
    xfrm: Option<Xfrm>,
    own: Shape,
) -> Element {
    Element {
        placeholder: Some(Placeholder { kind, index }),
        ..shape(kind.name(), xfrm, own)
    }
}

pub(crate) fn with_text(text: TextBody) -> Shape {
    Shape {
        text: Some(text),
        ..Shape::default()
    }
}

pub(crate) fn group(xfrm: Xfrm, child_box: Rect, children: Vec<Element>) -> Element {
    Element {
        name: "Group".to_owned(),
        xfrm: Some(xfrm),
        kind: ElementKind::Group(Group {
            child_box,
            children,
            ..Group::default()
        }),
        ..Element::default()
    }
}

pub(crate) fn deck(elements: Vec<Element>) -> Deck {
    Deck {
        size: Some(Size::WIDESCREEN),
        themes: vec![Theme::default()],
        masters: vec![Master {
            theme: Some(0),
            ..Master::default()
        }],
        layouts: vec![Layout::default()],
        slides: vec![Slide {
            layout: Some(0),
            elements,
            ..Slide::default()
        }],
        ..Deck::default()
    }
}

pub(crate) fn lowered(deck: &Deck) -> Lowered {
    lower(deck, &Limits::default()).unwrap()
}

/// Lowers a deck with one slide that has no warnings.
pub(crate) fn slide(deck: &Deck) -> SlideSection {
    let lowered = lowered(deck);
    assert_eq!(lowered.warnings, []);
    lowered.scene.slides.into_iter().next().unwrap()
}

pub(crate) fn warnings(deck: &Deck) -> Vec<WarningKind> {
    let warnings = lowered(deck).warnings;
    warnings.into_iter().map(|warning| warning.kind).collect()
}

pub(crate) fn children(drawing: &Drawing) -> &[Drawing] {
    match &drawing.content {
        Content::Group { children, .. } => children,
        other => panic!("not a group: {other:?}"),
    }
}

pub(crate) fn paragraphs(drawing: &Drawing) -> &[weavon_pptx_scene::scene::Paragraph] {
    match &drawing.content {
        Content::TextBox { paragraphs, .. } => paragraphs,
        other => panic!("not a text box: {other:?}"),
    }
}

pub(crate) fn table(drawing: &Drawing) -> &weavon_pptx_scene::scene::Table {
    match &drawing.content {
        Content::Table { table } => table,
        other => panic!("not a table: {other:?}"),
    }
}
