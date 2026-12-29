//! Custom shapes, patterns, image tiles and lines.

use crate::common::*;
use weavon_pptx_scene::WarningKind;
use weavon_pptx_scene::geometry::{Angle, Emu, Flip, Point, Size, Xfrm};
use weavon_pptx_scene::scene::{Content, Fill, Geometry, Line, PathStep, ShapeFormat, ShapePath};
use weavon_pptx_scene::source::{
    self, Cap, CustomGeometry, CustomPath, CustomStep, Element, FillSource, Guide, Image, ImageFit,
    Join, LineSource, PathFill, Pattern, Place, Shape, Sides, StyleRef,
};

fn guide(name: &str, formula: &str) -> Guide {
    Guide {
        name: name.to_owned(),
        formula: formula.to_owned(),
    }
}

fn at_point(x: &str, y: &str) -> [String; 2] {
    [x.to_owned(), y.to_owned()]
}

fn point(x: i64, y: i64) -> Point {
    Point::new(emu(x), emu(y))
}

fn element(xfrm: Xfrm, shape: Shape) -> Element {
    crate::common::shape("Shape", Some(xfrm), shape)
}

fn custom(xfrm: Xfrm, custom: CustomGeometry) -> Element {
    let shape = Shape {
        geometry: Some(source::Geometry::Custom(custom)),
        ..Shape::default()
    };
    element(xfrm, shape)
}

fn format(content: &Content) -> &ShapeFormat {
    match content {
        Content::Shape { shape } => shape,
        other => panic!("not a shape: {other:?}"),
    }
}

fn paths(content: &Content) -> (&[ShapePath], &Sides<weavon_pptx_scene::units::Percent>) {
    match &format(content).geometry {
        Geometry::Custom { paths, text_area } => (paths, text_area),
        other => panic!("not a custom shape: {other:?}"),
    }
}

/// The value of the last guide of a shape of 1000 by 400.
fn value(guides: &[(&str, &str)]) -> i64 {
    let name = guides.last().unwrap().0;
    let guides = guides.iter().map(|(name, formula)| guide(name, formula));
    let geometry = CustomGeometry {
        guides: guides.collect(),
        paths: vec![CustomPath {
            steps: vec![CustomStep::Move(at_point(name, "0"))],
            ..CustomPath::default()
        }],
        text_area: None,
    };
    let slide = slide(&deck(vec![custom(at(0, 0, 1000, 400), geometry)]));
    match paths(&slide.shapes[0].content).0[0].steps[0] {
        PathStep::Move { to } => to.x.get(),
        other => panic!("not a move: {other:?}"),
    }
}

#[test]
fn each_formula_has_its_value() {
    for (formula, expected) in [
        ("val 7", 7),
        ("*/ w 1 3", 333),
        ("*/ w 2 3", 667),
        ("+- w 20 h", 620),
        ("+/ w h 3", 467),
        ("?: 1 5 6", 5),
        ("?: 0 5 6", 6),
        ("?: -1 5 6", 6),
        ("abs -8", 8),
        ("max 3 9", 9),
        ("min 3 9", 3),
        ("pin 10 5 20", 10),
        ("pin 10 15 20", 15),
        ("pin 10 25 20", 20),
        ("mod 3 4 12", 13),
        ("sqrt 1000000", 1000),
        ("sin 1000 cd4", 1000),
        ("sin 1000 1800000", 500),
        ("cos 1000 3600000", 500),
        ("cos 1000 cd2", -1000),
        ("tan 1000 2700000", 1000),
        ("tan 1000 -2700000", -1000),
        ("at2 1 1", 2_700_000),
        ("at2 0 5", 5_400_000),
        ("at2 -1 0", 10_800_000),
        ("at2 1 -1", -2_700_000),
        ("at2 0 0", 0),
        ("cat2 1000 3 4", 600),
        ("sat2 1000 3 4", 800),
        ("  */   w  1   2 ", 500),
    ] {
        assert_eq!(value(&[("x", formula)]), expected, "{formula}");
    }
}

#[test]
fn a_formula_uses_the_names_of_the_shape_and_earlier_guides() {
    for (name, expected) in [
        ("l", 0),
        ("t", 0),
        ("r", 1000),
        ("b", 400),
        ("hc", 500),
        ("vc", 200),
        ("wd4", 250),
        ("hd8", 50),
        ("ss", 400),
        ("ls", 1000),
        ("ssd16", 25),
        ("cd8", 2_700_000),
        ("3cd4", 16_200_000),
        ("7cd8", 18_900_000),
    ] {
        assert_eq!(value(&[("x", &format!("val {name}"))]), expected, "{name}");
    }
    let chain = [
        ("adj", "val 25000"),
        ("a", "pin 0 adj 50000"),
        ("third", "*/ ss 1 3"),
        ("x", "*/ third 3 1"),
        ("y", "*/ ss a 100000"),
    ];
    assert_eq!(value(&chain[..4]), 400);
    assert_eq!(value(&chain), 100);
}

#[test]
fn a_formula_with_extreme_values_has_a_result() {
    let names = [
        "val", "*/", "+-", "+/", "?:", "abs", "max", "min", "pin", "mod", "sqrt", "at2", "cat2",
        "sat2", "sin", "cos", "tan",
    ];
    let values = [
        "9223372036854775807",
        "-9223372036854775808",
        "0",
        "1",
        "-1",
    ];
    for name in names {
        for x in values {
            for y in values {
                for z in values {
                    let result = value(&[("x", &format!("{name} {x} {y} {z}"))]);
                    assert!((Emu::MIN.get()..=Emu::MAX.get()).contains(&result));
                }
            }
        }
    }
    assert_eq!(value(&[("x", "*/ 5 5 0")]), 0);
    assert_eq!(value(&[("x", "tan 1 cd4")]), Emu::MAX.get());
}

#[test]
fn a_custom_shape_keeps_its_paths_and_its_text_area() {
    let geometry = CustomGeometry {
        guides: vec![guide("mid", "*/ w 1 2"), guide("low", "*/ h 3 4")],
        paths: vec![
            CustomPath {
                space: Size::new(emu(21_600), emu(21_600)),
                steps: vec![
                    CustomStep::Move(at_point("0", "10800")),
                    CustomStep::Arc {
                        rx: "10800".to_owned(),
                        ry: "-5".to_owned(),
                        start: "cd2".to_owned(),
                        sweep: "-5400000".to_owned(),
                    },
                    CustomStep::Quad([at_point("1", "2"), at_point("3", "4")]),
                    CustomStep::Cubic([at_point("1", "2"), at_point("3", "4"), at_point("5", "6")]),
                    CustomStep::Close,
                ],
                fill: PathFill::DarkenLess,
                no_line: true,
            },
            CustomPath::default(),
            CustomPath {
                steps: vec![CustomStep::Line(at_point("mid", "low"))],
                ..CustomPath::default()
            },
        ],
        text_area: Some(Sides {
            left: "mid".to_owned(),
            top: "0".to_owned(),
            right: "r".to_owned(),
            bottom: "low".to_owned(),
        }),
    };
    let source = group(
        at(0, 0, 2000, 400),
        rect(0, 0, 1000, 400),
        vec![custom(at(0, 0, 1000, 400), geometry)],
    );
    let slide = slide(&deck(vec![source]));
    let (paths, text_area) = paths(&children(&slide.shapes[0])[0].content);
    let first = ShapePath {
        space: Size::new(emu(21_600), emu(21_600)),
        steps: vec![
            PathStep::Move {
                to: point(0, 10_800),
            },
            PathStep::Arc {
                rx: emu(10_800),
                ry: Emu::ZERO,
                start: Angle::degrees(180),
                sweep: -5_400_000,
            },
            PathStep::Quad {
                control: point(1, 2),
                to: point(3, 4),
            },
            PathStep::Cubic {
                control1: point(1, 2),
                control2: point(3, 4),
                to: point(5, 6),
            },
            PathStep::Close,
        ],
        fill: PathFill::DarkenLess,
        no_line: true,
    };
    let last = ShapePath {
        space: Size::default(),
        steps: vec![
            PathStep::Move { to: point(0, 0) },
            PathStep::Line {
                to: point(1000, 300),
            },
        ],
        fill: PathFill::Normal,
        no_line: false,
    };
    assert_eq!(paths, [first, last]);
    let expected = Sides {
        left: pct(50_000),
        top: pct(0),
        right: pct(0),
        bottom: pct(25_000),
    };
    assert_eq!(*text_area, expected);
}

#[test]
fn a_custom_shape_with_no_paths_draws_nothing() {
    let slide = slide(&deck(vec![custom(
        at(0, 0, 0, 0),
        CustomGeometry {
            text_area: Some(Sides {
                left: "0".to_owned(),
                top: "0".to_owned(),
                right: "5".to_owned(),
                bottom: "5".to_owned(),
            }),
            ..CustomGeometry::default()
        },
    )]));
    let (paths, text_area) = paths(&slide.shapes[0].content);
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].steps, [PathStep::Move { to: point(0, 0) }]);
    assert!(paths[0].no_line && paths[0].fill == PathFill::None);
    assert_eq!(*text_area, Sides::default());
}

#[test]
fn an_unknown_name_in_a_formula_gives_a_warning() {
    for formula in ["val nowhere", "*/ 1 2 wd0", "twist 1 2", ""] {
        let geometry = CustomGeometry {
            guides: vec![guide("x", formula)],
            ..CustomGeometry::default()
        };
        let deck = deck(vec![custom(at(0, 0, 10, 10), geometry)]);
        assert_eq!(warnings(&deck), [WarningKind::CustomShape], "{formula}");
    }
}

#[test]
fn a_percent_pattern_sets_its_part_of_the_dots() {
    for part in [5, 10, 20, 25, 30, 40, 50, 60, 70, 75, 80, 90] {
        let pattern = Pattern::from_name(&format!("pct{part}")).unwrap();
        let dots: u32 = pattern.tile().iter().map(|row| row.count_ones()).sum();
        let distance = (f64::from(dots) - 0.64 * f64::from(part)).abs();
        assert!(distance <= 0.5, "pct{part} has {dots} dots");
    }
    let tile = |name| Pattern::from_name(name).unwrap().tile();
    assert_eq!(tile("ltVert"), [0x88; 8]);
    assert_eq!(tile("dkHorz"), [0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    assert_eq!(Pattern::from_name("pct15"), None);
}

#[test]
fn a_pattern_has_the_colours_of_the_theme_or_black_and_white() {
    let pattern = Pattern::from_name("cross").unwrap();
    let fill = |foreground, background| {
        let shape = Shape {
            fill: Some(FillSource::Pattern {
                pattern,
                foreground,
                background,
            }),
            ..Shape::default()
        };
        let slide = slide(&deck(vec![element(at(0, 0, 10, 10), shape)]));
        match &format(&slide.shapes[0].content).fill {
            Some(Fill::Pattern {
                pattern: own,
                foreground,
                background,
            }) => {
                assert_eq!(*own, pattern);
                (foreground.color.rgb(), background.color.rgb())
            }
            other => panic!("not a pattern: {other:?}"),
        }
    };
    let own = fill(Some(scheme("accent1")), Some(scheme("accent2")));
    assert_eq!(own, (hex("4472C4"), hex("ED7D31")));
    assert_eq!(fill(None, None), (hex("000000"), hex("FFFFFF")));
}

#[test]
fn an_image_fill_keeps_its_tiles() {
    let fit = ImageFit::Tile {
        offset: point(5, -6),
        scale: (pct(50_000), pct(75_000)),
        mirror: Flip {
            horizontal: true,
            vertical: false,
        },
        place: Place::pair_from_name("br").unwrap(),
    };
    let image = Image {
        fit,
        ..Image::new("a.png")
    };
    let shape = Shape {
        fill: Some(FillSource::Image(image.clone())),
        ..Shape::default()
    };
    let slide = slide(&deck(vec![element(at(0, 0, 10, 10), shape)]));
    let found = &format(&slide.shapes[0].content).fill;
    assert_eq!(*found, Some(Fill::Image(image)));
    assert_eq!(
        Place::pair_from_name("t"),
        Some((Place::Center, Place::Start))
    );
    assert_eq!(Place::pair_from_name("top"), None);
}

#[test]
fn a_line_starts_from_a_style_of_the_theme() {
    let accent = |name| Some(FillSource::Solid(scheme(name)));
    let style = |index| {
        Some(StyleRef {
            index,
            color: Some(scheme("accent3")),
        })
    };
    let lines = [
        LineSource {
            style: style(1),
            ..LineSource::default()
        },
        LineSource {
            style: style(1),
            width: Some(emu(5)),
            fill: accent("accent1"),
            join: Some(Join::Bevel),
            ..LineSource::default()
        },
        LineSource {
            style: style(0),
            width: Some(emu(5)),
            ..LineSource::default()
        },
    ];
    let shapes = lines.map(|line| {
        let shape = Shape {
            line: Some(line),
            ..Shape::default()
        };
        element(at(0, 0, 10, 10), shape)
    });
    let mut deck = deck(shapes.to_vec());
    let limit = pct(800_000);
    deck.themes[0].lines = vec![LineSource {
        style: style(1),
        width: Some(emu(6350)),
        fill: accent("phClr"),
        cap: Some(Cap::Round),
        join: Some(Join::Miter { limit }),
        ..LineSource::default()
    }];
    let slide = slide(&deck);
    let look = |line: Line| {
        (
            line.width.get(),
            line.paint.color.rgb(),
            line.cap,
            line.join,
        )
    };
    let found: Vec<_> = slide
        .shapes
        .iter()
        .map(|drawing| format(&drawing.content).line.map(look))
        .collect();
    let of_theme = (6350, hex("A5A5A5"), Cap::Round, Join::Miter { limit });
    let own = (5, hex("4472C4"), Cap::Round, Join::Bevel);
    assert_eq!(found, [Some(of_theme), Some(own), None]);
}
