//! Theme colours, colour maps, transforms and backgrounds.

use crate::common::*;
use weavon_pptx_scene::color::{
    ColorMap, ColorRef, ColorScheme, ColorSource, ColorTransform, Paint, Palette, Rgb, SchemeColor,
    ThemeColor,
};
use weavon_pptx_scene::geometry::Angle;
use weavon_pptx_scene::scene::{Background, Content, Drawing, Fill};
use weavon_pptx_scene::source::*;
use weavon_pptx_scene::units::{NumberError, Percent};

fn value(source: &ColorSource) -> String {
    Palette::default()
        .resolve(source, None)
        .color
        .rgb()
        .to_string()
}

fn changed(name: &str, transforms: &[(&str, &str)]) -> String {
    let color = SchemeColor::from_name(name)
        .map_or_else(|| ColorSource::rgb(hex(name)), ColorSource::scheme);
    let source = transforms.iter().fold(color, |color, (name, value)| {
        color.with(ColorTransform::parse(name, value).unwrap().unwrap())
    });
    value(&source)
}

#[test]
fn each_name_of_the_theme_gives_its_colour() {
    let expected = [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("dk2", "44546A"),
        ("lt2", "E7E6E6"),
        ("accent1", "4472C4"),
        ("accent2", "ED7D31"),
        ("accent3", "A5A5A5"),
        ("accent4", "FFC000"),
        ("accent5", "5B9BD5"),
        ("accent6", "70AD47"),
        ("hlink", "0563C1"),
        ("folHlink", "954F72"),
        ("tx1", "000000"),
        ("bg1", "FFFFFF"),
        ("tx2", "44546A"),
        ("bg2", "E7E6E6"),
    ];
    for (name, rgb) in expected {
        assert_eq!(changed(name, &[]), rgb, "{name}");
    }
    assert_eq!(SchemeColor::from_name("accent7"), None);
    assert_eq!(
        SchemeColor::from_name("phClr"),
        Some(SchemeColor::Placeholder)
    );
}

#[test]
fn transforms_give_the_colours_of_the_powerpoint_palette() {
    let lighter = |rest, off| [("lumMod", rest), ("lumOff", off)];
    assert_eq!(changed("accent1", &lighter("20000", "80000")), "DAE3F3");
    assert_eq!(changed("accent1", &lighter("40000", "60000")), "B4C7E7");
    assert_eq!(changed("accent1", &lighter("60000", "40000")), "8FAADC");
    assert_eq!(changed("accent1", &[("lumMod", "75000")]), "2F5597");
    assert_eq!(changed("accent1", &[("lumMod", "50%")]), "203864");
    assert_eq!(changed("accent2", &[("lumMod", "75000")]), "C55A11");
    assert_eq!(changed("accent2", &lighter("20000", "80000")), "FBE5D6");
    assert_eq!(changed("tx1", &[("tint", "75000")]), "898989");
}

#[test]
fn a_transform_with_no_effect_keeps_each_channel_value() {
    for channel in 0..=255 {
        let color = Rgb([channel, 255 - channel, channel / 2]);
        for name in ["tint", "shade", "lumMod", "satMod", "hueMod"] {
            let source = ColorSource::rgb(color);
            let same = ColorTransform::parse(name, "100000").unwrap().unwrap();
            assert_eq!(value(&source.with(same)), color.to_string(), "{name}");
        }
    }
}

#[test]
fn hue_and_saturation() {
    assert_eq!(changed("FF0000", &[("hueOff", "7200000")]), "00FF00");
    assert_eq!(changed("FF0000", &[("hueOff", "14400000")]), "0000FF");
    assert_eq!(changed("00FF00", &[("hueMod", "50000")]), "FFFF00");
    assert_eq!(changed("FF00FF", &[("hueMod", "50000")]), "00FF80");
    assert_eq!(changed("FF0000", &[("satMod", "0")]), "808080");
    assert_eq!(changed("BF4040", &[("satOff", "50000")]), "FF0000");
    assert_eq!(changed("808080", &[("satMod", "300000")]), "808080");
    assert_eq!(changed("4472C4", &[("shade", "0")]), "000000");
    assert_eq!(changed("4472C4", &[("tint", "0")]), "FFFFFF");
}

#[test]
fn extreme_transforms_stay_in_the_range() {
    let names = [
        "tint", "shade", "lumMod", "lumOff", "satMod", "satOff", "hueMod", "alpha", "alphaMod",
        "alphaOff",
    ];
    for name in names {
        for value in ["-2147483648", "-1", "0", "2147483647"] {
            for base in ["000000", "FFFFFF", "4472C4", "FF0001"] {
                let transform = ColorTransform::parse(name, value).unwrap().unwrap();
                let source = ColorSource::rgb(hex(base)).with(transform).with(transform);
                let paint = Palette::default().resolve(&source, None);
                assert!((Percent::ZERO..=Percent::FULL).contains(&paint.opacity));
            }
        }
    }
    assert_eq!(changed("4472C4", &[("lumMod", "2147483647")]), "FFFFFF");
    assert_eq!(changed("4472C4", &[("lumMod", "-2147483648")]), "000000");
}

#[test]
fn opacity_transforms_apply_in_order() {
    let opacity = |transforms: &[ColorTransform]| {
        let color = ColorSource::rgb(Rgb([1, 2, 3]));
        let source = transforms
            .iter()
            .fold(color, |color, next| color.with(*next));
        let paint = Palette::default().resolve(&source, None);
        assert_eq!(paint.color.rgb(), Rgb([1, 2, 3]));
        paint.opacity.get()
    };
    use ColorTransform::{Alpha, AlphaMod, AlphaOff};
    assert_eq!(opacity(&[]), 100_000);
    assert_eq!(opacity(&[Alpha(pct(40_000))]), 40_000);
    assert_eq!(
        opacity(&[Alpha(pct(40_000)), AlphaMod(pct(50_000))]),
        20_000
    );
    assert_eq!(
        opacity(&[AlphaMod(pct(50_000)), Alpha(pct(40_000))]),
        40_000
    );
    assert_eq!(
        opacity(&[Alpha(pct(40_000)), AlphaOff(pct(90_000))]),
        100_000
    );
}

#[test]
fn bad_colours_are_errors() {
    assert_eq!(Rgb::parse("4472c4"), Ok(Rgb([0x44, 0x72, 0xC4])));
    for text in [
        "4472C",
        "4472C4F",
        "+472C4",
        "zzzzzz",
        "４４７２Ｃ４",
        "#4472C4",
    ] {
        assert_eq!(Rgb::parse(text), Err(NumberError::Malformed), "{text}");
    }
    assert_eq!(Rgb::parse(""), Err(NumberError::Empty));
    assert_eq!(ColorTransform::parse("glow", "1"), None);
    let bad = ColorTransform::parse("lumMod", "much");
    assert_eq!(bad, Some(Err(NumberError::Malformed)));
}

#[test]
fn preset_colours_have_long_and_short_names() {
    for (name, rgb) in [
        ("aliceBlue", "F0F8FF"),
        ("yellowGreen", "9ACD32"),
        ("dkBlue", "00008B"),
        ("darkBlue", "00008B"),
        ("ltGray", "D3D3D3"),
        ("lightGrey", "D3D3D3"),
        ("medPurple", "9370DB"),
    ] {
        assert_eq!(Rgb::from_name(name), Some(hex(rgb)), "{name}");
    }
    for name in ["", "dk", "ltd", "medium", "blurple"] {
        assert_eq!(Rgb::from_name(name), None, "{name}");
    }
}

/// The map of a dark deck: the text is light and the background is dark.
fn inverted() -> ColorMap {
    ColorMap::default()
        .with("tx1", ThemeColor::Light1)
        .with("bg1", ThemeColor::Dark1)
        .with("tx2", ThemeColor::Light2)
        .with("bg2", ThemeColor::Dark2)
}

#[test]
fn a_colour_map_changes_the_text_and_background_names_only() {
    let palette = Palette {
        scheme: ColorScheme::default(),
        map: inverted(),
    };
    let color = |name| match palette.resolve(&scheme(name), None).color {
        ColorRef::Theme { color, .. } => color,
        other => panic!("not a theme colour: {other:?}"),
    };
    assert_eq!(color("tx1"), ThemeColor::Light1);
    assert_eq!(color("bg2"), ThemeColor::Dark2);
    assert_eq!(color("dk1"), ThemeColor::Dark1);
    assert_eq!(color("accent1"), ThemeColor::Accent1);
}

fn solid(background: &Background) -> (Paint, Option<u32>) {
    match background {
        Background::Fill {
            fill: Fill::Solid(paint),
            theme_index,
        } => (*paint, *theme_index),
        other => panic!("not a solid background: {other:?}"),
    }
}

#[test]
fn backgrounds_are_fills_or_styles_of_the_theme() {
    let mut deck = deck(vec![]);
    deck.themes[0].background_fills = vec![
        FillSource::Solid(scheme("phClr")),
        FillSource::Solid(scheme("phClr").with(ColorTransform::LumMod(pct(75_000)))),
    ];
    let style = |index| {
        Some(BackgroundSource::Theme(StyleRef {
            index,
            color: Some(scheme("accent1")),
        }))
    };
    deck.masters[0].background = style(1001);
    deck.layouts[0].background = style(1002);
    deck.slides[0].background = Some(BackgroundSource::Fill(FillSource::Solid(scheme("bg2"))));
    let with = |background| Slide {
        layout: Some(0),
        background,
        ..Slide::default()
    };
    deck.slides.push(with(None));
    deck.slides
        .push(with(Some(BackgroundSource::Fill(FillSource::None))));
    let scene = lowered(&deck).scene;

    let (paint, index) = solid(&scene.masters[0].background);
    assert_eq!((paint.color.rgb(), index), (hex("4472C4"), Some(1001)));
    let (paint, index) = solid(&scene.layouts[0].background);
    assert_eq!((paint.color.rgb(), index), (hex("2F5597"), Some(1002)));
    let (paint, index) = solid(&scene.slides[0].background);
    assert_eq!((paint.color.rgb(), index), (hex("E7E6E6"), None));
    assert_eq!(scene.slides[1].background, Background::Inherit);
    assert_eq!(scene.slides[2].background, Background::None);
}

/// A deck with a text on the master, the layout and the slide.
fn with_base_shapes() -> Deck {
    let text = |name| vec![text_box(at(0, 0, 10, 10), name)];
    let mut deck = deck(text("Slide"));
    deck.masters[0].elements = text("Master");
    deck.layouts[0].elements = text("Layout");
    deck.masters[0].background = Some(BackgroundSource::Fill(FillSource::Solid(scheme("bg1"))));
    deck
}

/// The name and the text colour of each shape.
fn looks(shapes: &[Drawing]) -> Vec<(&str, String)> {
    let look = |shape| {
        let format = &paragraphs(shape)[0].runs[0].format;
        format.paint.color.rgb().to_string()
    };
    let looks = shapes
        .iter()
        .map(|shape| (shape.name.as_str(), look(shape)));
    looks.collect()
}

fn with_color<const N: usize>(
    names: [&'static str; N],
    color: &str,
) -> [(&'static str, String); N] {
    names.map(|name| (name, color.to_owned()))
}

#[test]
fn a_slide_with_its_own_colour_map_shows_its_bases_in_its_colours() {
    let mut deck = with_base_shapes();
    let plain = slide(&deck);
    assert_eq!(plain.background, Background::Inherit);
    assert_eq!(looks(&plain.shapes), with_color(["Slide"], "000000"));
    assert!(!plain.hide_base_shapes);

    deck.slides[0].color_map = Some(inverted());
    let dark = slide(&deck);
    assert_eq!(solid(&dark.background).0.color.rgb(), hex("000000"));
    let all = with_color(["Master", "Layout", "Slide"], "FFFFFF");
    assert_eq!(looks(&dark.shapes), all);
    assert!(dark.hide_base_shapes);

    deck.layouts[0].background = Some(BackgroundSource::Fill(FillSource::Solid(scheme("tx1"))));
    let of_layout = slide(&deck);
    assert_eq!(solid(&of_layout.background).0.color.rgb(), hex("FFFFFF"));

    deck.layouts[0].hide_master_shapes = true;
    let two = with_color(["Layout", "Slide"], "FFFFFF");
    assert_eq!(looks(&slide(&deck).shapes), two);
    deck.slides[0].hide_base_shapes = true;
    let one = with_color(["Slide"], "FFFFFF");
    assert_eq!(looks(&slide(&deck).shapes), one);
}

#[test]
fn a_layout_with_its_own_colour_map_shows_its_master_in_its_colours() {
    let mut deck = with_base_shapes();
    deck.layouts[0].color_map = Some(inverted());
    let scene = lowered(&deck).scene;
    let layout = &scene.layouts[0];
    assert_eq!(solid(&layout.background).0.color.rgb(), hex("000000"));
    let both = with_color(["Master", "Layout"], "FFFFFF");
    assert_eq!(looks(&layout.shapes), both);
    assert!(layout.hide_master_shapes);
    let slide = &scene.slides[0];
    assert_eq!(slide.background, Background::Inherit);
    assert_eq!(looks(&slide.shapes), with_color(["Slide"], "FFFFFF"));
    assert!(!slide.hide_base_shapes);
}

#[test]
fn a_gradient_has_its_stops_in_order_and_one_stop_is_a_solid_fill() {
    let path = GradientPath::Linear {
        angle: Angle::degrees(90),
        scaled: false,
    };
    let gradient = |stops: &[(i32, &str)]| {
        let stops = stops.iter().map(|(at, name)| (pct(*at), scheme(name)));
        let source = Shape {
            fill: Some(FillSource::Gradient(GradientSource {
                stops: stops.collect(),
                path,
                upright: false,
            })),
            ..Shape::default()
        };
        let element = shape("Gradient", Some(at(0, 0, 10, 10)), source);
        match slide(&deck(vec![element])).shapes.remove(0).content {
            Content::Shape { shape } => shape.fill,
            other => panic!("not a shape: {other:?}"),
        }
    };
    let three = gradient(&[(100_000, "accent1"), (0, "accent2"), (50_000, "lt1")]);
    let Some(Fill::Gradient { stops, .. }) = three else {
        panic!("not a gradient");
    };
    let found = stops
        .iter()
        .map(|(at, paint)| (at.get(), paint.color.rgb()));
    assert_eq!(
        found.collect::<Vec<_>>(),
        [
            (0, hex("ED7D31")),
            (50_000, hex("FFFFFF")),
            (100_000, hex("4472C4"))
        ]
    );
    let one = gradient(&[(30_000, "accent1")]);
    assert!(matches!(one, Some(Fill::Solid(paint)) if paint.color.rgb() == hex("4472C4")));
    assert_eq!(gradient(&[]), None);
}

#[test]
fn a_group_gives_its_fill_to_the_shapes_that_ask_for_it() {
    let asks = Shape {
        fill: Some(FillSource::Group),
        ..Shape::default()
    };
    let leaf = || shape("Leaf", Some(at(0, 0, 10, 10)), asks.clone());
    let of = |fill, children| Element {
        kind: ElementKind::Group(Group {
            child_box: rect(0, 0, 10, 10),
            fill,
            children,
        }),
        ..group(at(0, 0, 10, 10), rect(0, 0, 10, 10), vec![])
    };
    let accent = Some(FillSource::Solid(scheme("accent4")));
    let slide = slide(&deck(vec![
        of(accent, vec![of(Some(FillSource::Group), vec![leaf()])]),
        of(None, vec![leaf()]),
        leaf(),
    ]));
    let fill = |drawing: &Drawing| match &drawing.content {
        Content::Shape { shape } => shape.fill.clone(),
        other => panic!("not a shape: {other:?}"),
    };
    let deep = fill(&children(&children(&slide.shapes[0])[0])[0]);
    assert!(matches!(deep, Some(Fill::Solid(paint)) if paint.color.rgb() == hex("FFC000")));
    assert_eq!(fill(&children(&slide.shapes[1])[0]), None);
    assert_eq!(fill(&slide.shapes[2]), None);
}
