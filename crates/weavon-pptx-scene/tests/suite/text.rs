//! Labels, fields, autofit and run formats.

use crate::common::*;
use weavon_pptx_scene::color::ColorSource;
use weavon_pptx_scene::geometry::Emu;
use weavon_pptx_scene::numbering::NumberStyle;
use weavon_pptx_scene::scene::{Content, Drawing};
use weavon_pptx_scene::source::*;
use weavon_pptx_scene::units::{FontSize, Percent};

fn with_bullet(level: u8, bullet: Bullet, text: &str) -> Paragraph {
    Paragraph {
        format: ParaSource {
            bullet: Some(bullet),
            ..ParaSource::default()
        },
        ..at_level(level, text)
    }
}

fn number(level: u8, style: &str, start: u32) -> Paragraph {
    let style = NumberStyle::from_name(style).unwrap();
    with_bullet(level, Bullet::Number { style, start }, "Text")
}

fn drawing(text: TextBody) -> Drawing {
    let own = shape("Text", Some(at(0, 0, 1000, 1000)), with_text(text));
    slide(&deck(vec![own])).shapes.remove(0)
}

fn labels(source: Vec<Paragraph>) -> Vec<String> {
    let drawing = drawing(body(source));
    let labels = paragraphs(&drawing).iter().map(|item| {
        let label = item.label.as_ref();
        label.map_or(String::new(), |label| label.text.clone())
    });
    labels.collect()
}

#[test]
fn numbers_count_for_each_level() {
    let found = labels(vec![
        number(0, "arabicPeriod", 1),
        number(1, "alphaLcParenR", 1),
        number(1, "alphaLcParenR", 1),
        number(0, "arabicPeriod", 1),
        number(1, "alphaLcParenR", 1),
        with_bullet(1, Bullet::Char("•".to_owned()), "Text"),
        number(1, "alphaLcParenR", 1),
        number(0, "arabicPeriod", 1),
        number(0, "romanUcPeriod", 1),
        number(0, "arabicPeriod", 7),
        number(0, "arabicPeriod", 7),
        number(0, "arabicPeriod", 3),
    ]);
    let expected = [
        "1.", "a)", "b)", "2.", "a)", "•", "a)", "3.", "I.", "7.", "8.", "3.",
    ];
    assert_eq!(found, expected);
}

#[test]
fn an_empty_paragraph_has_no_label_and_does_not_count() {
    let empty = Paragraph {
        runs: vec![],
        ..number(0, "arabicPeriod", 1)
    };
    let found = labels(vec![
        number(0, "arabicPeriod", 1),
        empty,
        number(0, "arabicPeriod", 1),
    ]);
    assert_eq!(found, ["1.", "", "2."]);
}

#[test]
fn a_start_number_outside_the_range_is_at_the_limit() {
    let found = labels(vec![
        number(0, "arabicPlain", 0),
        number(0, "arabicPeriod", u32::MAX),
        number(0, "arabicPeriod", u32::MAX),
    ]);
    assert_eq!(found, ["1", "32767.", "32768."]);
}

#[test]
fn a_label_has_the_look_of_the_first_run_or_its_own() {
    let run = Run {
        format: RunSource {
            color: Some(scheme("accent2")),
            fonts: Fonts {
                latin: Some("Georgia".to_owned()),
                ..Fonts::default()
            },
            ..sized(2000).run
        },
        ..Run::text("Text")
    };
    let of_text = Paragraph {
        runs: vec![run.clone()],
        ..with_bullet(0, Bullet::Char("•".to_owned()), "")
    };
    let mut own = of_text.clone();
    own.format.bullet_color = Some(BulletPart::Own(scheme("accent1")));
    own.format.bullet_size = Some(BulletPart::Own(BulletSize::Percent(pct(75_000))));
    own.format.bullet_font = Some(BulletPart::Own("Wingdings".to_owned()));
    let mut points = own.clone();
    let size = BulletSize::Points(FontSize::new(900));
    points.format.bullet_size = Some(BulletPart::Own(size));
    let mut small = own.clone();
    small.format.bullet_size = Some(BulletPart::Own(BulletSize::Percent(pct(1))));

    let drawing = drawing(body(vec![of_text, own, points, small]));
    let found: Vec<_> = paragraphs(&drawing)
        .iter()
        .map(|item| {
            let label = item.label.as_ref().unwrap();
            let color = label.paint.color.rgb().to_string();
            (color, label.size.get(), label.font.as_deref())
        })
        .collect();
    let blue = || "4472C4".to_owned();
    let expected = [
        ("ED7D31".to_owned(), 2000, Some("Georgia")),
        (blue(), 1500, Some("Wingdings")),
        (blue(), 900, Some("Wingdings")),
        (blue(), 500, Some("Wingdings")),
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_paragraph_can_remove_the_bullet_of_its_level() {
    let mut text = body(vec![paragraph("One"), with_bullet(0, Bullet::None, "Two")]);
    text.list_style = TextStyle::default().with_level(
        0,
        ParaSource {
            bullet: Some(Bullet::Char("–".to_owned())),
            ..ParaSource::default()
        },
    );
    let drawing = drawing(text);
    let has: Vec<_> = paragraphs(&drawing)
        .iter()
        .map(|item| item.label.is_some())
        .collect();
    assert_eq!(has, [true, false]);
}

#[test]
fn normal_autofit_keeps_the_sizes_and_gives_the_scale() {
    let fit = Autofit::normal(Some(pct(62_500)), Some(pct(20_000)));
    let mut text = body(vec![Paragraph {
        format: sized(3200),
        ..paragraph("Text")
    }]);
    text.frame.autofit = Some(fit);
    let drawing = drawing(text);
    let Content::TextBox { frame, .. } = &drawing.content else {
        panic!("not a text box");
    };
    assert_eq!(frame.autofit, fit);
    let size = paragraphs(&drawing)[0].runs[0].format.size;
    assert_eq!(size.get(), 3200);
    assert_eq!(fit.font_size(size).get(), 2000);
    assert_eq!(fit.line_spacing(Percent::FULL), pct(80_000));
    assert_eq!(fit.line_spacing(pct(90_000)), pct(72_000));
}

#[test]
fn autofit_values_have_defaults_and_limits() {
    let normal = |font_scale_pct, ln_spc_reduction_pct| Autofit::NormalAutofit {
        font_scale_pct: pct(font_scale_pct),
        ln_spc_reduction_pct: pct(ln_spc_reduction_pct),
    };
    assert_eq!(Autofit::normal(None, None), normal(100_000, 0));
    let wild = Autofit::normal(Some(pct(-5)), Some(pct(i32::MAX)));
    assert_eq!(wild, normal(1000, 100_000));
    assert_eq!(wild.font_size(FontSize::new(100)).get(), 100);
    assert_eq!(wild.line_spacing(pct(i32::MIN)).get(), 0);
    for fixed in [Autofit::NoAutofit, Autofit::ShapeAutofit] {
        assert_eq!(fixed.font_size(FontSize::new(1800)).get(), 1800);
        assert_eq!(fixed.line_spacing(pct(90_000)), pct(90_000));
    }
}

#[test]
fn a_slide_number_field_has_the_number_of_its_slide() {
    let field = |kind| Paragraph {
        runs: vec![Run {
            kind: RunKind::Field {
                kind,
                text: "‹#›".to_owned(),
            },
            format: RunSource::default(),
        }],
        ..Paragraph::default()
    };
    let own = || {
        let text = body(vec![
            field(FieldKind::from_name("slidenum")),
            field(FieldKind::from_name("datetime1")),
        ]);
        shape("Number", Some(at(0, 0, 10, 10)), with_text(text))
    };
    let mut deck = deck(vec![own()]);
    deck.first_slide_number = Some(5);
    deck.slides.push(deck.slides[0].clone());
    deck.masters[0].elements = vec![own()];
    let scene = lowered(&deck).scene;
    let texts = |drawing: &Drawing| {
        let texts = paragraphs(drawing)
            .iter()
            .map(|item| match &item.runs[0].kind {
                RunKind::Field { text, .. } => text.clone(),
                other => panic!("not a field: {other:?}"),
            });
        texts.collect::<Vec<_>>()
    };
    assert_eq!(texts(&scene.slides[0].shapes[0]), ["5", "‹#›"]);
    assert_eq!(texts(&scene.slides[1].shapes[0]), ["6", "‹#›"]);
    assert_eq!(texts(&scene.masters[0].shapes[0]), ["‹#›", "‹#›"]);
    assert_eq!(scene.slides[1].number, 6);
}

#[test]
fn a_link_has_the_link_colour_and_a_line() {
    let run = |format| Run {
        format,
        ..Run::text("Text")
    };
    let link = Some(Link::Url("https://example.org/".to_owned()));
    let source = Paragraph {
        runs: vec![
            run(RunSource {
                link: link.clone(),
                color: Some(ColorSource::rgb(hex("FF0000"))),
                ..RunSource::default()
            }),
            run(RunSource {
                link,
                underline: Some(Underline::Double),
                ..RunSource::default()
            }),
            run(RunSource {
                color: Some(ColorSource::rgb(hex("FF0000"))),
                ..RunSource::default()
            }),
        ],
        ..Paragraph::default()
    };
    let drawing = drawing(body(vec![source]));
    let runs = &paragraphs(&drawing)[0].runs;
    let found = runs.iter().map(|run| {
        let format = &run.format;
        (format.paint.color.rgb().to_string(), format.underline)
    });
    let expected = [
        ("0563C1".to_owned(), Underline::Single),
        ("0563C1".to_owned(), Underline::Double),
        ("FF0000".to_owned(), Underline::None),
    ];
    assert_eq!(found.collect::<Vec<_>>(), expected);
}

#[test]
fn theme_fonts_have_the_names_of_the_theme() {
    let fonts = |latin: &str, asian: &str, complex: &str| Fonts {
        latin: Some(latin.to_owned()),
        east_asian: Some(asian.to_owned()),
        complex: Some(complex.to_owned()),
    };
    let own = |fonts| {
        let mut source = text_box(at(0, 0, 10, 10), "Text");
        if let ElementKind::Shape(shape) = &mut source.kind {
            shape.text.as_mut().unwrap().paragraphs[0].runs[0]
                .format
                .fonts = fonts;
        }
        source
    };
    let mut deck = deck(vec![
        own(fonts("+mj-lt", "+mn-ea", "+mn-cs")),
        own(fonts("Arial", "", "+zz-lt")),
    ]);
    deck.themes[0].major = fonts("Aptos Display", "", "");
    deck.themes[0].minor = fonts("Aptos", "Yu Gothic", "");
    let slide = slide(&deck);
    let found = |index: usize| {
        let fonts = &paragraphs(&slide.shapes[index])[0].runs[0].format.fonts;
        [&fonts.latin, &fonts.east_asian, &fonts.complex].map(|name| name.as_deref())
    };
    assert_eq!(found(0), [Some("Aptos Display"), Some("Yu Gothic"), None]);
    assert_eq!(found(1), [Some("Arial"), None, None]);
}

#[test]
fn a_text_with_no_formats_has_the_defaults() {
    let drawing = drawing(body(vec![paragraph("Text")]));
    let item = &paragraphs(&drawing)[0];
    assert_eq!(item.line, Spacing::Percent(Percent::FULL));
    assert_eq!(
        (item.before, item.after),
        (Spacing::Points(0), Spacing::Points(0))
    );
    assert_eq!((item.align, item.rtl), (Align::Left, false));
    let format = &item.runs[0].format;
    assert_eq!(format.size.get(), 1800);
    assert_eq!(format.spacing, Emu::ZERO);
    assert!(!format.bold && !format.italic);
}

#[test]
fn tab_stops_are_in_order_and_the_nearest_list_counts() {
    let tab = |at, align| Tab { at: emu(at), align };
    let with = |tabs| ParaSource {
        tabs: Some(tabs),
        ..ParaSource::default()
    };
    let mut text = body(vec![
        paragraph("Inherited"),
        Paragraph {
            format: with(vec![tab(300, TabAlign::Right), tab(100, TabAlign::Decimal)]),
            ..paragraph("Own")
        },
    ]);
    text.list_style.all = with(vec![tab(50, TabAlign::Center)]);
    let drawing = drawing(text);
    let found = paragraphs(&drawing);
    assert_eq!(found[0].tabs, [tab(50, TabAlign::Center)]);
    let own = [tab(100, TabAlign::Decimal), tab(300, TabAlign::Right)];
    assert_eq!(found[1].tabs, own);
}

#[test]
fn extreme_text_values_stay_in_the_range() {
    let text = TextBody {
        frame: FrameSource {
            insets: Sides {
                left: Some(emu(-5)),
                ..Sides::default()
            },
            columns: Some(0),
            column_gap: Some(emu(-5)),
            ..FrameSource::default()
        },
        paragraphs: vec![Paragraph {
            level: u8::MAX,
            format: ParaSource {
                run: RunSource {
                    spacing: Some(i32::MIN),
                    ..sized(i64::MIN).run
                },
                ..ParaSource::default()
            },
            ..paragraph("Text")
        }],
        ..TextBody::default()
    };
    let drawing = drawing(text);
    let Content::TextBox {
        frame, paragraphs, ..
    } = &drawing.content
    else {
        panic!("not a text box");
    };
    assert_eq!(frame.insets.left, Emu::ZERO);
    assert_eq!((frame.columns, frame.column_gap), (1, Emu::ZERO));
    assert_eq!(paragraphs[0].level, 8);
    let format = &paragraphs[0].runs[0].format;
    assert_eq!(format.size.get(), 100);
    assert_eq!(format.spacing, emu(-272_730_423_296));
}

#[test]
fn notes_have_the_other_text_style_of_the_master() {
    let mut deck = deck(vec![]);
    deck.masters[0].other_style = TextStyle::default().with_level(0, sized(1200));
    deck.slides[0].notes = Some(vec![paragraph("Say hello"), number(0, "arabicPeriod", 1)]);
    let notes = slide(&deck).notes.unwrap();
    assert_eq!(notes[0].runs[0].kind, RunKind::Text("Say hello".to_owned()));
    assert_eq!(notes[0].runs[0].format.size.get(), 1200);
    assert_eq!(notes[1].label.as_ref().unwrap().text, "1.");
    deck.slides[0].notes = None;
    assert_eq!(slide(&deck).notes, None);
}

#[test]
fn direct_autofit_values_use_the_same_ranges_as_parsed_values() {
    let raw = Autofit::NormalAutofit {
        font_scale_pct: pct(i32::MAX),
        ln_spc_reduction_pct: pct(i32::MIN),
    };
    assert_eq!(raw.line_spacing(Percent::FULL), Percent::FULL);
    assert_eq!(raw.font_size(FontSize::DEFAULT), FontSize::DEFAULT);
    let mut text = body(vec![paragraph("Text")]);
    text.frame.autofit = Some(raw);
    let Content::TextBox { frame, .. } = drawing(text).content else {
        panic!("missing frame")
    };
    assert_eq!(frame.autofit, Autofit::normal(None, None));
}

#[test]
fn line_and_paragraph_spacing_stay_within_drawingml_ranges() {
    let mut source = paragraph("Spacing");
    source.format.line = Some(Spacing::Percent(pct(-1)));
    source.format.before = Some(Spacing::Points(u32::MAX));
    source.format.after = Some(Spacing::Percent(pct(i32::MAX)));
    let drawing = drawing(body(vec![source]));
    let para = &paragraphs(&drawing)[0];
    assert_eq!(para.line, Spacing::Percent(Percent::ZERO));
    assert_eq!(para.before, Spacing::Points(158_400));
    assert_eq!(para.after, Spacing::Percent(pct(13_200_000)));
}
