//! Master, layout and slide.

use crate::common::*;
use weavon_pptx_scene::WarningKind;
use weavon_pptx_scene::color::{Rgb, ThemeColor};
use weavon_pptx_scene::geometry::{Size, Xfrm};
use weavon_pptx_scene::scene::{Content, Drawing, Fill, Geometry};
use weavon_pptx_scene::source::PlaceholderKind as Kind;
use weavon_pptx_scene::source::{
    self, Align, Anchor, Autofit, Dash, Deck, Element, FillSource, FontRef, FrameSource,
    LineSource, ParaSource, Paragraph, Preset, Run, RunSource, Shape, ShapeStyle, Sides, Slide,
    StyleRef, TextBody, TextStyle, ThemeFont,
};
use weavon_pptx_scene::units::FontSize;

fn plain(kind: Kind, index: u32, xfrm: Option<Xfrm>) -> Element {
    placeholder(kind, index, xfrm, with_text(body(vec![paragraph("Text")])))
}

fn styled(kind: Kind, index: u32, list_style: TextStyle, frame: FrameSource) -> Element {
    let text = TextBody {
        frame,
        list_style,
        ..TextBody::default()
    };
    placeholder(kind, index, None, with_text(text))
}

fn place(drawing: &Drawing) -> Xfrm {
    Xfrm::at(drawing.offset, drawing.size)
}

/// A deck with one layout and the placeholders of each part.
fn three(master: Vec<Element>, layout: Vec<Element>, slide: Vec<Element>) -> Deck {
    let mut deck = deck(slide);
    deck.masters[0].elements = master;
    deck.layouts[0].elements = layout;
    deck
}

#[test]
fn the_nearest_part_with_a_transform_gives_the_place() {
    let (master, layout, own) = (at(1, 1, 10, 10), at(2, 2, 20, 20), at(3, 3, 30, 30));
    let title = |xfrm| vec![plain(Kind::Title, 0, xfrm)];
    let result = |a, b, c| place(&slide(&three(title(a), title(b), title(c))).shapes[0]);
    assert_eq!(result(Some(master), Some(layout), Some(own)), own);
    assert_eq!(result(Some(master), Some(layout), None), layout);
    assert_eq!(result(Some(master), None, None), master);
}

#[test]
fn each_kind_of_placeholder_finds_the_one_of_the_master_with_its_role() {
    let kinds = [
        Kind::Title,
        Kind::Body,
        Kind::Date,
        Kind::Footer,
        Kind::SlideNumber,
    ];
    let master: Vec<Element> = (1..)
        .zip(kinds)
        .map(|(n, kind)| plain(kind, n as u32, Some(at(n, n, n, n))))
        .collect();
    for (kind, expected) in [
        (Kind::Title, 1),
        (Kind::CenteredTitle, 1),
        (Kind::Subtitle, 2),
        (Kind::Body, 2),
        (Kind::Object, 2),
        (Kind::Picture, 2),
        (Kind::Date, 3),
        (Kind::Footer, 4),
        (Kind::SlideNumber, 5),
    ] {
        let part = vec![plain(kind, 40, None)];
        let deck = three(master.clone(), part.clone(), part);
        let n = expected;
        assert_eq!(place(&slide(&deck).shapes[0]), at(n, n, n, n), "{kind:?}");
    }
}

#[test]
fn a_slide_joins_the_layout_by_index_and_by_kind_when_no_index_fits() {
    let layout = vec![
        plain(Kind::Title, 0, Some(at(1, 1, 1, 1))),
        plain(Kind::Body, 1, Some(at(2, 2, 2, 2))),
        plain(Kind::Body, 13, Some(at(3, 3, 3, 3))),
        plain(Kind::Picture, 14, Some(at(4, 4, 4, 4))),
        plain(Kind::SlideNumber, 12, Some(at(5, 5, 5, 5))),
    ];
    let own = vec![
        plain(Kind::Object, 13, None),
        plain(Kind::Object, 1, None),
        plain(Kind::Picture, 99, None),
        plain(Kind::SlideNumber, 4, None),
        plain(Kind::CenteredTitle, 7, None),
    ];
    let slide = slide(&three(vec![], layout, own));
    let found: Vec<Xfrm> = slide.shapes.iter().map(place).collect();
    assert_eq!(found, [3, 2, 4, 5, 1].map(|n| at(n, n, n, n)));
}

#[test]
fn a_date_with_no_index_does_not_join_the_title() {
    let layout = vec![
        plain(Kind::Title, 0, Some(at(1, 1, 1, 1))),
        plain(Kind::Date, 10, Some(at(2, 2, 2, 2))),
        plain(Kind::SlideNumber, 12, Some(at(3, 3, 3, 3))),
    ];
    let own = vec![
        plain(Kind::Date, 0, None),
        plain(Kind::SlideNumber, 0, None),
    ];
    let slide = slide(&three(vec![], layout, own));
    let found: Vec<Xfrm> = slide.shapes.iter().map(place).collect();
    assert_eq!(found, [2, 3].map(|n| at(n, n, n, n)));
}

#[test]
fn the_first_of_two_placeholders_with_one_role_counts() {
    let master = vec![
        plain(Kind::Body, 1, Some(at(1, 1, 1, 1))),
        plain(Kind::Body, 2, Some(at(2, 2, 2, 2))),
    ];
    let own = vec![plain(Kind::Body, 1, None)];
    let slide = slide(&three(master, vec![], own));
    assert_eq!(place(&slide.shapes[0]), at(1, 1, 1, 1));
}

#[test]
fn a_placeholder_with_no_place_has_the_default_place_at_the_scale_of_the_slide() {
    let deck = |size| Deck {
        size: Some(size),
        ..deck(vec![plain(Kind::Title, 0, None)])
    };
    let title = |size| place(&lowered(&deck(size)).scene.slides[0].shapes[0]);
    assert_eq!(
        title(Size::STANDARD),
        at(457_200, 274_638, 8_229_600, 1_143_000)
    );
    assert_eq!(
        title(Size::WIDESCREEN),
        at(609_600, 274_638, 10_972_800, 1_143_000)
    );
    assert_eq!(
        warnings(&deck(Size::WIDESCREEN)),
        [WarningKind::MissingTransform]
    );
}

#[test]
fn a_shape_with_no_place_has_no_size() {
    let source = shape("Lost", None, with_text(body(vec![paragraph("Text")])));
    let lowered = lowered(&deck(vec![source]));
    assert_eq!(place(&lowered.scene.slides[0].shapes[0]), at(0, 0, 0, 0));
    assert_eq!(lowered.warnings[0].kind, WarningKind::MissingTransform);
    assert_eq!(lowered.warnings[0].detail, "Lost");
}

#[test]
fn text_takes_each_property_from_the_nearest_style_that_has_it() {
    let red = Rgb([255, 0, 0]);
    let style = |format: ParaSource| TextStyle::default().with_level(0, format);
    let mut deck = three(
        vec![styled(
            Kind::Body,
            1,
            style(ParaSource {
                align: Some(Align::Right),
                run: RunSource {
                    italic: Some(true),
                    size: Some(FontSize::new(3000)),
                    ..RunSource::default()
                },
                ..ParaSource::default()
            }),
            FrameSource::default(),
        )],
        vec![styled(
            Kind::Body,
            1,
            style(ParaSource {
                indent: Some(emu(-100)),
                ..sized(2600)
            }),
            FrameSource::default(),
        )],
        vec![placeholder(
            Kind::Object,
            1,
            Some(at(0, 0, 1000, 1000)),
            with_text(TextBody {
                list_style: style(ParaSource {
                    margin_right: Some(emu(7)),
                    ..sized(2200)
                }),
                paragraphs: vec![
                    paragraph("From the shape"),
                    Paragraph {
                        format: sized(2000),
                        ..paragraph("From the paragraph")
                    },
                    Paragraph {
                        format: sized(2000),
                        runs: vec![Run {
                            format: sized(1000).run,
                            ..Run::text("From the run")
                        }],
                        ..Paragraph::default()
                    },
                ],
                ..TextBody::default()
            }),
        )],
    );
    deck.default_text = style(ParaSource {
        margin_left: Some(emu(1)),
        margin_right: Some(emu(1)),
        run: RunSource {
            language: Some("de-CH".to_owned()),
            ..RunSource::default()
        },
        ..ParaSource::default()
    });
    deck.masters[0].body_style = style(ParaSource {
        margin_left: Some(emu(500)),
        align: Some(Align::Center),
        run: RunSource {
            color: Some(weavon_pptx_scene::color::ColorSource::rgb(red)),
            ..sized(2800).run
        },
        ..ParaSource::default()
    });

    let slide = slide(&deck);
    let found = paragraphs(&slide.shapes[0]);
    let first = &found[0];
    assert_eq!(first.margin_left, emu(500));
    assert_eq!(first.margin_right, emu(7));
    assert_eq!(first.indent, emu(-100));
    assert_eq!(first.align, Align::Right);
    let format = &first.runs[0].format;
    assert!(format.italic);
    assert_eq!(format.paint.color.rgb(), red);
    assert_eq!(format.language.as_deref(), Some("de-CH"));
    let sizes = found.iter().map(|item| item.runs[0].format.size.get());
    assert_eq!(sizes.collect::<Vec<_>>(), [2200, 2000, 1000]);
}

#[test]
fn each_of_the_nine_levels_has_its_own_format() {
    let style = (0..9).fold(TextStyle::default(), |style, level| {
        let format = ParaSource {
            margin_left: Some(emu(i64::from(level) * 457_200)),
            ..sized(3200 - i64::from(level) * 200)
        };
        style.with_level(level, format)
    });
    let texts = (0..11).map(|level| at_level(level, "Text")).collect();
    let own = placeholder(
        Kind::Body,
        1,
        Some(at(0, 0, 10, 10)),
        with_text(body(texts)),
    );
    let mut deck = deck(vec![own]);
    deck.masters[0].body_style = style;
    let slide = slide(&deck);
    let found: Vec<_> = paragraphs(&slide.shapes[0])
        .iter()
        .map(|item| {
            let size = item.runs[0].format.size.get();
            (item.level, item.margin_left.get() / 457_200, size)
        })
        .collect();
    let mut expected: Vec<_> = (0..9)
        .map(|level| (level, i64::from(level), 3200 - u32::from(level) * 200))
        .collect();
    expected.extend([(8, 8, 1600), (8, 8, 1600)]);
    assert_eq!(found, expected);
}

#[test]
fn a_title_a_body_and_another_shape_use_their_own_style_of_the_master() {
    let box_ = Some(at(0, 0, 10, 10));
    let mut deck = deck(vec![
        plain(Kind::Title, 0, box_),
        plain(Kind::CenteredTitle, 0, box_),
        plain(Kind::Subtitle, 1, box_),
        plain(Kind::Object, 1, box_),
        plain(Kind::Date, 10, box_),
        plain(Kind::Footer, 11, box_),
        plain(Kind::SlideNumber, 12, box_),
        text_box(at(0, 0, 10, 10), "Text"),
    ]);
    let style = |size| TextStyle::default().with_level(0, sized(size));
    deck.masters[0].title_style = style(4400);
    deck.masters[0].body_style = style(2800);
    deck.masters[0].other_style = style(1200);
    let sizes: Vec<_> = slide(&deck)
        .shapes
        .iter()
        .map(|shape| paragraphs(shape)[0].runs[0].format.size.get())
        .collect();
    assert_eq!(sizes, [4400, 4400, 2800, 2800, 1200, 1200, 1200, 1200]);
}

#[test]
fn the_frame_takes_each_property_from_the_nearest_placeholder() {
    let part = |frame| vec![styled(Kind::Title, 0, TextStyle::default(), frame)];
    let master = FrameSource {
        insets: Sides {
            left: Some(emu(1)),
            top: Some(emu(2)),
            ..Sides::default()
        },
        anchor: Some(Anchor::Bottom),
        autofit: Some(Autofit::ShapeAutofit),
        ..FrameSource::default()
    };
    let layout = FrameSource {
        anchor: Some(Anchor::Center),
        wrap: Some(false),
        ..FrameSource::default()
    };
    let own = FrameSource {
        insets: Sides {
            top: Some(emu(9)),
            ..Sides::default()
        },
        autofit: Some(Autofit::normal(Some(pct(90_000)), Some(pct(10_000)))),
        ..FrameSource::default()
    };
    let mut own = part(own);
    own[0].xfrm = Some(at(0, 0, 10, 10));
    let slide = slide(&three(part(master), part(layout), own));
    let Content::TextBox { frame, .. } = &slide.shapes[0].content else {
        panic!("not a text box");
    };
    let insets = Sides {
        left: emu(1),
        top: emu(9),
        right: emu(91_440),
        bottom: emu(45_720),
    };
    assert_eq!(frame.insets, insets);
    assert_eq!(frame.anchor, Anchor::Center);
    assert!(!frame.wrap);
    let expected = Autofit::NormalAutofit {
        font_scale_pct: pct(90_000),
        ln_spc_reduction_pct: pct(10_000),
    };
    assert_eq!(frame.autofit, expected);
}

#[test]
fn a_placeholder_shows_the_fill_the_line_and_the_form_of_its_layout() {
    let look = Shape {
        geometry: Some(source::Geometry::preset("roundRect")),
        fill: Some(FillSource::Solid(scheme("accent2"))),
        line: Some(LineSource {
            width: Some(emu(25_400)),
            fill: Some(FillSource::Solid(scheme("accent1"))),
            ..LineSource::default()
        }),
        ..Shape::default()
    };
    let layout = vec![placeholder(Kind::Body, 1, Some(at(0, 0, 10, 10)), look)];
    let empty = Shape {
        fill: Some(FillSource::None),
        line: Some(LineSource {
            width: Some(emu(3)),
            ..LineSource::default()
        }),
        ..Shape::default()
    };
    let own = vec![
        placeholder(Kind::Body, 1, None, Shape::default()),
        placeholder(Kind::Body, 1, None, empty),
    ];
    let slide = slide(&three(vec![], layout, own));
    let shapes: Vec<_> = slide
        .shapes
        .iter()
        .map(|drawing| match &drawing.content {
            Content::Shape { shape } => shape,
            other => panic!("not a shape: {other:?}"),
        })
        .collect();
    let expected = Geometry::Preset(Preset::new("roundRect"));
    assert_eq!(shapes[0].geometry, expected);
    let Some(Fill::Solid(paint)) = &shapes[0].fill else {
        panic!("no solid fill");
    };
    assert_eq!(paint.color.rgb(), hex("ED7D31"));
    assert_eq!(shapes[0].line.unwrap().width, emu(25_400));
    assert_eq!(shapes[1].fill, None);
    let line = shapes[1].line.unwrap();
    assert_eq!(
        (line.width, line.paint.color.rgb()),
        (emu(3), hex("4472C4"))
    );
}

#[test]
fn a_shape_style_gives_the_font_and_the_colours_of_a_shape() {
    let style = ShapeStyle {
        fill: Some(StyleRef {
            index: 1,
            color: Some(scheme("accent1")),
        }),
        line: Some(StyleRef {
            index: 2,
            color: Some(scheme("accent6")),
        }),
        font: Some(FontRef {
            font: Some(ThemeFont::Major),
            color: Some(scheme("lt1")),
        }),
    };
    let own = Shape {
        style: Some(style),
        ..with_text(body(vec![paragraph("Text")]))
    };
    let mut deck = deck(vec![shape("Styled", Some(at(0, 0, 10, 10)), own)]);
    deck.themes[0].major.latin = Some("Aptos Display".to_owned());
    deck.themes[0].fills = vec![FillSource::Solid(scheme("phClr"))];
    let line = |width| LineSource {
        width: Some(emu(width)),
        fill: Some(FillSource::Solid(scheme("phClr"))),
        dash: Some(Dash::Dash),
        ..LineSource::default()
    };
    deck.themes[0].lines = vec![line(6350), line(12_700), line(19_050)];
    deck.masters[0].other_style.all.run.color = Some(scheme("tx1"));

    let slide = slide(&deck);
    let Content::TextBox { shape, .. } = &slide.shapes[0].content else {
        panic!("not a text box");
    };
    let Some(Fill::Solid(paint)) = shape.fill else {
        panic!("no solid fill");
    };
    assert_eq!(paint.color.rgb(), hex("4472C4"));
    let line = shape.line.unwrap();
    assert_eq!((line.width, line.dash), (emu(12_700), Dash::Dash));
    assert_eq!(line.paint.color.rgb(), hex("70AD47"));
    let format = &paragraphs(&slide.shapes[0])[0].runs[0].format;
    assert_eq!(format.paint.color.rgb(), hex("FFFFFF"));
    assert_eq!(format.fonts.latin.as_deref(), Some("Aptos Display"));
}

#[test]
fn a_style_with_no_theme_gives_its_own_colour() {
    let reference = |index| StyleRef {
        index,
        color: Some(scheme("accent1")),
    };
    let own = |index| {
        let style = ShapeStyle {
            fill: Some(reference(index)),
            line: Some(reference(index)),
            font: None,
        };
        let own = Shape {
            style: Some(style),
            ..Shape::default()
        };
        shape("Styled", Some(at(0, 0, 10, 10)), own)
    };
    let slide = slide(&deck(vec![own(3), own(0), own(u32::MAX), own(1000)]));
    let has: Vec<_> = slide
        .shapes
        .iter()
        .map(|drawing| match &drawing.content {
            Content::Shape { shape } => (shape.fill.is_some(), shape.line.is_some()),
            other => panic!("not a shape: {other:?}"),
        })
        .collect();
    assert_eq!(
        has,
        [(true, true), (false, false), (true, true), (false, true)]
    );
}

#[test]
fn a_part_that_does_not_exist_gives_a_warning_and_a_slide() {
    let mut deck = deck(vec![text_box(at(0, 0, 10, 10), "Text")]);
    deck.layouts[0].master = 9;
    deck.masters[0].theme = Some(9);
    deck.slides.push(Slide {
        layout: Some(9),
        ..Slide::default()
    });
    deck.slides.push(Slide::default());
    let lowered = lowered(&deck);
    let found: Vec<_> = lowered
        .warnings
        .iter()
        .map(|warning| {
            assert_eq!(warning.kind, WarningKind::MissingPart);
            (warning.part.unwrap().to_string(), warning.detail.as_str())
        })
        .collect();
    let expected = [
        ("master 1", "theme"),
        ("layout 1", "slide master"),
        ("slide 2", "slide layout"),
        ("slide 3", "slide layout"),
    ];
    assert_eq!(
        found,
        expected.map(|(part, detail)| (part.to_owned(), detail))
    );
    let layouts: Vec<_> = lowered
        .scene
        .slides
        .iter()
        .map(|slide| slide.layout)
        .collect();
    assert_eq!(layouts, [Some(0), None, None]);
    assert_eq!(lowered.scene.masters[0].theme, None);
    let paint = paragraphs(&lowered.scene.slides[0].shapes[0])[0].runs[0]
        .format
        .paint;
    assert_eq!(
        paint.color.rgb(),
        deck.themes[0].colors.get(ThemeColor::Dark1)
    );
}

#[test]
fn an_untyped_placeholder_uses_its_layout_index_for_geometry_and_text() {
    let mut deck = three(
        vec![plain(Kind::Title, 0, Some(at(7, 8, 9, 10)))],
        vec![
            plain(Kind::Title, 3, None),
            plain(Kind::Object, 2, Some(at(1, 2, 3, 4))),
        ],
        vec![plain(Kind::Object, 3, None)],
    );
    deck.masters[0].title_style.all = sized(4200);
    deck.masters[0].body_style.all = sized(1800);
    let slide = slide(&deck);
    assert_eq!(place(&slide.shapes[0]), at(7, 8, 9, 10));
    assert_eq!(
        paragraphs(&slide.shapes[0])[0].runs[0].format.size.get(),
        4200
    );
}

#[test]
fn a_picture_can_override_only_the_width_of_an_inherited_line() {
    let layout = Shape {
        line: Some(LineSource {
            width: Some(emu(30)),
            fill: Some(FillSource::Solid(scheme("accent1"))),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut own = plain(Kind::Picture, 1, None);
    own.kind = source::ElementKind::Picture(Box::new(source::Picture {
        image: source::Image::new("picture.png"),
        geometry: None,
        line: Some(LineSource {
            width: Some(emu(70)),
            ..Default::default()
        }),
    }));
    let slide = slide(&three(
        vec![],
        vec![placeholder(Kind::Picture, 1, Some(at(0, 0, 1, 1)), layout)],
        vec![own],
    ));
    let Content::ImageRef { line, .. } = &slide.shapes[0].content else {
        panic!("missing picture")
    };
    assert_eq!(line.map(|line| line.width), Some(emu(70)));
}
