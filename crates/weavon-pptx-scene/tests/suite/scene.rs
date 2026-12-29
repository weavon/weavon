//! Whole decks and their canonical JSON.

use crate::common::*;
use weavon_pptx_scene::geometry::Size;
use weavon_pptx_scene::scene::{self, Content, Drawing};
use weavon_pptx_scene::source::*;

fn names(shapes: &[Drawing]) -> Vec<&str> {
    shapes.iter().map(|shape| shape.name.as_str()).collect()
}

fn picture(src: &str) -> Element {
    Element {
        name: "Picture".to_owned(),
        description: "A chart".to_owned(),
        xfrm: Some(at(10, 20, 30, 40)),
        kind: ElementKind::Picture(Box::new(Picture {
            image: Image {
                crop: Sides {
                    left: pct(25_000),
                    ..Sides::default()
                },
                ..Image::new(src)
            },
            geometry: Some(Geometry::preset("ellipse")),
            line: Some(LineSource {
                fill: Some(FillSource::Solid(scheme("accent1"))),
                ..LineSource::default()
            }),
        })),
        ..Element::default()
    }
}

fn empty_table() -> Element {
    Element {
        name: "Table".to_owned(),
        xfrm: Some(at(0, 0, 10, 10)),
        kind: ElementKind::Table(Table::default()),
        ..Element::default()
    }
}

#[test]
fn a_deck_keeps_its_size_and_the_order_of_its_shapes() {
    for size in [Size::WIDESCREEN, Size::STANDARD] {
        let whole = at(0, 0, size.width().get(), size.height().get());
        let mut source = deck(vec![
            shape("Back", Some(whole), Shape::default()),
            picture("ppt/media/image1.png"),
            group(
                at(0, 0, 9, 9),
                rect(0, 0, 9, 9),
                vec![text_box(at(0, 0, 1, 1), "In")],
            ),
            empty_table(),
            text_box(at(0, 0, 10, 10), "Front"),
        ]);
        source.size = Some(size);
        let lowered = lowered(&source);
        assert_eq!(lowered.scene.size, size);
        let shapes = &lowered.scene.slides[0].shapes;
        assert_eq!(
            names(shapes),
            ["Back", "Picture", "Group", "Table", "Front"]
        );
        assert_eq!(shapes[0].visible, Some(whole.rect));
        let kinds: Vec<_> = shapes
            .iter()
            .map(|drawing| match drawing.content {
                Content::TextBox { .. } => "text",
                Content::Shape { .. } => "shape",
                Content::ImageRef { .. } => "image",
                Content::Table { .. } => "table",
                Content::Group { .. } => "group",
            })
            .collect();
        assert_eq!(kinds, ["shape", "image", "group", "table", "text"]);
    }
}

#[test]
fn a_picture_keeps_its_source_its_crop_and_its_line() {
    let slide = slide(&deck(vec![picture("ppt/media/image1.png")]));
    let drawing = &slide.shapes[0];
    assert_eq!(drawing.description, "A chart");
    let Content::ImageRef {
        image,
        geometry,
        line,
    } = &drawing.content
    else {
        panic!("not a picture");
    };
    assert_eq!(image.src, "ppt/media/image1.png");
    assert_eq!(image.crop.left, pct(25_000));
    assert_eq!(*geometry, scene::Geometry::Preset(Preset::new("ellipse")));
    assert_eq!(line.unwrap().width, emu(9525));
}

#[test]
fn hidden_shapes_and_the_placeholders_of_a_base_are_not_drawn() {
    let hidden = |name| Element {
        hidden: true,
        ..shape(name, Some(at(0, 0, 1, 1)), Shape::default())
    };
    let shown = |name| shape(name, Some(at(0, 0, 1, 1)), Shape::default());
    let prompt = placeholder(
        PlaceholderKind::Title,
        0,
        Some(at(0, 0, 1, 1)),
        Shape::default(),
    );
    let mut deck = deck(vec![hidden("No"), shown("Yes"), prompt.clone()]);
    deck.masters[0].elements = vec![prompt.clone(), shown("Logo"), hidden("No")];
    deck.layouts[0].elements = vec![shown("Bar"), prompt];
    deck.layouts[0].hide_master_shapes = true;
    deck.slides[0].hide_base_shapes = true;
    deck.slides[0].hidden = true;
    let scene = lowered(&deck).scene;
    assert_eq!(names(&scene.masters[0].shapes), ["Logo"]);
    assert_eq!(names(&scene.layouts[0].shapes), ["Bar"]);
    assert_eq!(names(&scene.slides[0].shapes), ["Yes", "title"]);
    assert!(scene.layouts[0].hide_master_shapes);
    assert!(scene.slides[0].hide_base_shapes && scene.slides[0].hidden);
}

#[test]
fn a_shape_with_an_empty_text_is_a_shape() {
    let own = |text| shape("Box", Some(at(0, 0, 1, 1)), with_text(text));
    let slide = slide(&deck(vec![
        own(TextBody::default()),
        own(body(vec![Paragraph::default()])),
    ]));
    for drawing in &slide.shapes {
        assert!(matches!(drawing.content, Content::Shape { .. }));
    }
}

#[test]
fn an_empty_deck_has_an_empty_scene() {
    let lowered = lowered(&Deck {
        size: Some(Size::WIDESCREEN),
        ..Deck::default()
    });
    assert_eq!(lowered.warnings, []);
    assert_eq!(
        lowered.scene.to_canonical_json(),
        r#"{"layouts":[],"masters":[],"size":{"height":6858000,"width":12192000},"slides":[],"themes":[],"version":1}"#
    );
}

#[test]
fn the_canonical_json_has_sorted_keys_integers_and_no_empty_values() {
    let mut source = deck(vec![Element {
        source: 7,
        ..text_box(at(914_400, 0, 1_828_800, 914_400), "A \"b\"\n\u{1}é😀")
    }]);
    source.slides[0].notes = Some(vec![]);
    let scene = lowered(&source).scene;
    let slides = r##""slides":[{"background":{"kind":"inherit"},"hidden":false,"hideBaseShapes":false,"layout":0,"notes":[],"number":1,"shapes":[{"content":{"frame":{"anchor":"top","autofit":{"kind":"none"},"centered":false,"columnGap":0,"columns":1,"direction":"horizontal","insets":{"bottom":45720,"left":91440,"right":91440,"top":45720},"wrap":true},"kind":"textBox","paragraphs":[{"after":{"points":0},"align":"left","before":{"points":0},"indent":0,"level":0,"line":{"percent":100000},"marginLeft":0,"marginRight":0,"mark":{"baseline":0,"bold":false,"caps":"none","fonts":{},"italic":false,"paint":{"opacity":100000,"rgb":"000000","theme":"dk1"},"size":1800,"spacing":0,"strike":"none","underline":"none"},"rtl":false,"runs":[{"format":{"baseline":0,"bold":false,"caps":"none","fonts":{},"italic":false,"paint":{"opacity":100000,"rgb":"000000","theme":"dk1"},"size":1800,"spacing":0,"strike":"none","underline":"none"},"kind":"text","text":"A \"b\"\n\u0001é😀"}],"tabs":[]}],"shape":{"geometry":{"adjust":[],"preset":"rect"}}},"description":"","flip":{"horizontal":false,"vertical":false},"name":"A \"b\"\n\u0001é😀","offset":{"x":914400,"y":0},"rotation":0,"size":{"height":914400,"width":1828800},"source":7,"visible":{"height":914400,"width":1828800,"x":914400,"y":0}}]}]"##;
    let json = scene.to_canonical_json();
    let start = json.find(r#""slides""#).unwrap();
    let end = json.find(r#","themes""#).unwrap();
    assert_eq!(&json[start..end], slides);
    let theme = r##""themes":[{"colors":{"accent1":"4472C4","accent2":"ED7D31","accent3":"A5A5A5","accent4":"FFC000","accent5":"5B9BD5","accent6":"70AD47","dk1":"000000","dk2":"44546A","folHlink":"954F72","hlink":"0563C1","lt1":"FFFFFF","lt2":"E7E6E6"},"major":{},"minor":{},"name":""}],"version":1}"##;
    assert_eq!(&json[end + 1..], theme);
}

#[test]
fn equal_decks_have_equal_json_and_a_change_of_one_emu_shows() {
    let json = |x| {
        let source = deck(vec![
            group(
                at(x, 0, 90, 90),
                rect(0, 0, 30, 30),
                vec![text_box(at(1, 2, 3, 4), "In")],
            ),
            picture("a.png"),
        ]);
        lowered(&source).scene.to_canonical_json()
    };
    assert_eq!(json(5), json(5));
    assert_ne!(json(5), json(6));
}

#[test]
fn the_json_keeps_large_link_indices_distinct() {
    let mut source = deck(vec![]);
    let mut note = paragraph("Target");
    note.runs[0].format.link = Some(Link::Slide(usize::MAX));
    source.slides[0].notes = Some(vec![note]);
    assert!(
        lowered(&source)
            .scene
            .to_canonical_json()
            .contains(&format!(r#""slide":{}"#, usize::MAX))
    );
}
