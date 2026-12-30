use weavon_pptx_scene::color::{ColorMap, ColorTransform, ThemeColor};
use weavon_pptx_scene::source::*;
use weavon_pptx_scene::{Limits, LowerError, Part, lower};

use crate::common::{at, body, deck, emu, paragraph, pct, placeholder, scheme, shape, with_text};

const LONG: usize = 100_000;

fn long() -> String {
    "x".repeat(LONG)
}

fn limit(max_bytes: u64) -> Limits {
    Limits {
        max_bytes,
        ..Limits::default()
    }
}

fn texts(count: usize) -> Element {
    let text = body(vec![paragraph("text"); count]);
    shape("Text", Some(at(0, 0, 10, 10)), with_text(text))
}

fn long_gradient() -> FillSource {
    let stop = (pct(0), scheme("accent1"));
    FillSource::Gradient(GradientSource {
        stops: vec![stop; LONG / 10],
        path: GradientPath::Linear {
            angle: Default::default(),
            scaled: false,
        },
        upright: false,
    })
}

fn styled(count: usize, theme_fill: FillSource) -> Deck {
    let own = Shape {
        style: Some(ShapeStyle {
            fill: Some(StyleRef {
                index: 1,
                color: None,
            }),
            ..ShapeStyle::default()
        }),
        ..Shape::default()
    };
    let mut deck = deck(vec![shape("Styled", Some(at(0, 0, 10, 10)), own); count]);
    deck.themes[0].fills = vec![theme_fill];
    deck
}

fn long_font(count: usize) -> Deck {
    let mut deck = deck(vec![texts(count)]);
    deck.masters[0].other_style.all.run.fonts.latin = Some(long());
    deck
}

fn long_tabs(count: usize) -> Deck {
    let mut deck = deck(vec![texts(count)]);
    deck.default_text.all.tabs = Some(vec![Tab::default(); LONG / 10]);
    deck
}

fn long_bullet(count: usize) -> Deck {
    let mut deck = deck(vec![texts(count)]);
    deck.default_text.all.bullet = Some(Bullet::Char(long()));
    deck
}

fn long_stops(count: usize) -> Deck {
    styled(count, long_gradient())
}

fn long_transforms(count: usize) -> Deck {
    let mut color = scheme("accent1");
    color.transforms = vec![ColorTransform::Tint(pct(50_000)); LONG / 50];
    styled(count, FillSource::Solid(color))
}

fn long_guides(count: usize) -> Deck {
    let own = placeholder(PlaceholderKind::Body, 1, None, Shape::default());
    let mut deck = deck(vec![own; count]);
    let outline = Shape {
        geometry: Some(Geometry::Custom(CustomGeometry {
            guides: vec![Guide {
                name: long(),
                formula: "val 1".to_owned(),
            }],
            ..CustomGeometry::default()
        })),
        ..Shape::default()
    };
    let place = Some(at(0, 0, 10, 10));
    deck.layouts[0].elements = vec![placeholder(PlaceholderKind::Body, 1, place, outline)];
    deck
}

fn long_table_style(count: usize) -> Deck {
    let table = Table {
        columns: vec![emu(10)],
        rows: vec![
            TableRow {
                height: emu(10),
                cells: vec![TableCell::default()],
            };
            count
        ],
        style: Some("{A}".to_owned()),
        ..Table::default()
    };
    let mut deck = deck(vec![Element {
        xfrm: Some(at(0, 0, 10, 10)),
        kind: ElementKind::Table(table),
        ..Element::default()
    }]);
    deck.table_styles = vec![TableStyle {
        id: "{a}".to_owned(),
        whole: TablePartStyle {
            fill: Some(long_gradient()),
            ..TablePartStyle::default()
        },
        ..TableStyle::default()
    }];
    deck
}

fn long_base_shape(count: usize) -> Deck {
    let mut deck = deck(Vec::new());
    deck.masters[0].elements = vec![shape(&long(), Some(at(0, 0, 10, 10)), Shape::default())];
    let map = ColorMap::default().with("tx1", ThemeColor::Light1);
    deck.slides[0].color_map = Some(map);
    deck.slides = vec![deck.slides[0].clone(); count];
    deck
}

#[test]
fn each_copy_of_an_inherited_value_counts() {
    type Copies = fn(usize) -> Deck;
    let cases: [(&str, Copies); 8] = [
        ("font", long_font),
        ("tabs", long_tabs),
        ("bullet", long_bullet),
        ("gradient stops", long_stops),
        ("colour transforms", long_transforms),
        ("guides", long_guides),
        ("table style", long_table_style),
        ("base shape", long_base_shape),
    ];
    for (name, deck) in cases {
        let limit = limit(20 * LONG as u64);
        assert!(lower(&deck(1), &limit).is_ok(), "one copy: {name}");
        let error = lower(&deck(100), &limit).err();
        assert!(
            matches!(error, Some(LowerError::TooLarge { .. })),
            "a hundred copies: {name}"
        );
    }
}

#[test]
fn the_text_of_the_notes_counts() {
    let mut deck = deck(Vec::new());
    deck.slides[0].notes = Some(vec![paragraph(&long())]);
    assert!(lower(&deck, &limit(2 * LONG as u64)).is_ok());
    assert!(lower(&deck, &limit(LONG as u64)).is_err());
}

#[test]
fn a_large_empty_table_is_an_error_of_its_slide() {
    let table = Table {
        columns: vec![emu(1); 40_000],
        rows: vec![TableRow::default(); 40_000],
        ..Table::default()
    };
    let deck = deck(vec![Element {
        xfrm: Some(at(0, 0, 10, 10)),
        kind: ElementKind::Table(table),
        ..Element::default()
    }]);
    let error = lower(&deck, &Limits::default()).unwrap_err();
    assert_eq!(
        error,
        LowerError::TooLarge {
            part: Part::Slide(0)
        }
    );
    assert_eq!(
        error.to_string(),
        "slide 1: the scene is above the memory limit"
    );
}

#[test]
fn each_resolved_theme_font_counts_in_runs_marks_and_labels() {
    let mut source = deck(vec![texts(20)]);
    source.themes[0].major.latin = Some(long());
    source.default_text.all.run.fonts.latin = Some("+mj-lt".into());
    source.default_text.all.bullet = Some(Bullet::Char("•".into()));
    assert!(lower(&source, &limit(65 * LONG as u64)).is_ok());
    assert_eq!(
        lower(&source, &limit(50 * LONG as u64)).err(),
        Some(LowerError::TooLarge {
            part: Part::Slide(0)
        })
    );
}

#[test]
fn the_budget_includes_part_names_and_theme_metadata() {
    for part in ["theme", "master", "layout"] {
        let mut source = deck(vec![]);
        match part {
            "master" => source.masters[0].name = long(),
            "layout" => source.layouts[0].name = long(),
            _ => source.themes[0].minor.complex = Some(long()),
        }
        assert!(lower(&source, &limit(2 * LONG as u64)).is_ok());
        assert!(lower(&source, &limit(50_000)).is_err(), "{part}");
    }
}

#[test]
fn empty_slides_still_use_memory() {
    let mut source = deck(vec![]);
    source.slides = vec![source.slides[0].clone(); 1000];
    assert!(lower(&source, &limit(10_000)).is_err());
}

#[test]
fn the_budget_includes_picture_sources() {
    let source = deck(vec![Element {
        xfrm: Some(at(0, 0, 1, 1)),
        kind: ElementKind::Picture(Box::new(Picture {
            image: Image::new(&long()),
            geometry: None,
            line: None,
        })),
        ..Default::default()
    }]);
    assert!(lower(&source, &limit(50_000)).is_err());
}

#[test]
fn the_budget_includes_grid_dimensions_even_with_no_cells() {
    for table in [
        Table {
            columns: vec![emu(1); 10_000],
            ..Default::default()
        },
        Table {
            rows: vec![TableRow::default(); 10_000],
            ..Default::default()
        },
    ] {
        let source = deck(vec![Element {
            xfrm: Some(at(0, 0, 1, 1)),
            kind: ElementKind::Table(table),
            ..Default::default()
        }]);
        assert!(lower(&source, &limit(50_000)).is_err());
    }
}

#[test]
fn an_empty_deck_still_charges_for_its_warning() {
    let budget = limit(size_of::<weavon_pptx_scene::SlideScene>() as u64);
    let sized = Deck {
        size: Some(weavon_pptx_scene::geometry::Size::STANDARD),
        ..Default::default()
    };
    assert!(lower(&sized, &budget).is_ok());
    assert_eq!(
        lower(&Deck::default(), &budget).err(),
        Some(LowerError::TooLarge { part: Part::Deck })
    );
}

#[test]
fn even_the_largest_part_index_has_a_display_number() {
    let number = usize::MAX as u128 + 1;
    assert_eq!(
        Part::Slide(usize::MAX).to_string(),
        format!("slide {number}")
    );
}

#[test]
fn guide_budget_caps_single_and_split_custom_shapes_and_supports_cancellation() {
    let chained = |count: usize| -> Element {
        let mut guides = Vec::with_capacity(count);
        for i in 0..count {
            let formula = if i == 0 {
                "val 1".to_owned()
            } else {
                format!("+- g{} 1 0", i - 1)
            };
            guides.push(Guide {
                name: format!("g{i}"),
                formula,
            });
        }
        let last = format!("g{}", count.saturating_sub(1));
        shape(
            "Chained",
            Some(at(0, 0, 1000, 1000)),
            Shape {
                geometry: Some(Geometry::Custom(CustomGeometry {
                    guides,
                    paths: vec![CustomPath {
                        steps: vec![CustomStep::Move([last, "0".to_owned()])],
                        ..CustomPath::default()
                    }],
                    text_area: None,
                })),
                ..Shape::default()
            },
        )
    };

    let within = Limits {
        max_guides: 500,
        ..Limits::default()
    };
    let ok = lower(&deck(vec![chained(500)]), &within).unwrap();
    assert_eq!(ok.scene.slides[0].shapes.len(), 1);

    assert_eq!(
        lower(&deck(vec![chained(501)]), &within).unwrap_err(),
        LowerError::TooLarge {
            part: Part::Slide(0)
        }
    );
    assert_eq!(
        lower(&deck(vec![chained(251), chained(250)]), &within).unwrap_err(),
        LowerError::TooLarge {
            part: Part::Slide(0)
        }
    );

    let mut calls = 0usize;
    let cancelled =
        weavon_pptx_scene::lower_checked(&deck(vec![chained(500)]), &within, &mut || {
            calls += 1;
            calls <= 6
        })
        .unwrap_err();
    assert_eq!(
        cancelled,
        LowerError::Cancelled {
            part: Part::Slide(0)
        }
    );
}
