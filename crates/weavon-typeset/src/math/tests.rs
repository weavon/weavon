use super::*;
use crate::display::{Point, RunText, TEST_CANVAS};

fn actual_texts(list: &DisplayList) -> Vec<&str> {
    let mut found = Vec::new();
    for op in list.ops() {
        match op {
            DrawOp::BeginActual(text) => found.push(text.as_str()),
            DrawOp::Symbol(symbol) => found.extend(symbol.actual),
            DrawOp::Text(text) => {
                found.extend(text.actual.as_deref());
                found.extend(text.runs.iter().filter_map(|run| match &run.text {
                    RunText::Actual(text) => Some(text.as_str()),
                    RunText::Glyphs | RunText::Joined => None,
                }));
            }
            _ => {}
        }
    }
    found
}

fn body_items(list: &MathList) -> &[MathItem] {
    match &list.items {
        Items::Body(items) => items,
        Items::OpenType(items) => panic!("{items:?}"),
    }
}

#[test]
fn lays_out_with_the_embedded_fonts_and_draws_vector_operators() {
    let mut fonts = Fonts::core().unwrap();
    let list = layout_tex(r"\frac{a}{\sqrt{b}}", true, 64, &fonts).unwrap();
    assert!(list.width > 0.0);
    let mut out = DisplayList::new(TEST_CANVAS);
    draw(
        &list,
        &mut fonts,
        &mut out,
        (10.0, 100.0),
        10.0,
        [0.0; 3],
        false,
    );
    let has = |test: fn(&DrawOp) -> bool| out.ops().iter().any(test);
    assert!(has(|op| matches!(op, DrawOp::Text(_))));
    assert!(has(|op| matches!(
        op,
        DrawOp::Path(Path {
            shape: Shape::Rect(_),
            paint: PaintOp::Fill,
            ..
        })
    )));
    assert!(has(|op| matches!(
        op,
        DrawOp::Path(Path { shape: Shape::Segments(segments), .. })
            if matches!(segments[..], [Segment::Move(_), Segment::Line(_), ..])
    )));
    assert_eq!(plain_letter('\u{211D}'), Some('R'));
    assert_eq!(plain_letter('\u{1D44E}'), Some('a'));
}

#[test]
fn writes_common_math_as_text() {
    assert_eq!(tex_to_text(r"\frac{a+b}{2}"), "(a+b)/2");
    assert_eq!(
        tex_to_text(r"x^2 + y_{ij} \le \sqrt{z}"),
        "x\u{B2} + y_(ij) \u{2264} sqrt(z)"
    );
    assert_eq!(tex_to_text(r"\alpha \cdot \mathbf{v}"), "alpha \u{B7} v");
    assert_eq!(tex_to_text(r"a \less b"), "a < b");
    assert_eq!(tex_to_text(r"a \greater b"), "a > b");
    assert_eq!(tex_to_text(r"a \lt b"), "a < b");
    assert_eq!(tex_to_text(r"a \gt b"), "a > b");
    assert_eq!(tex_to_text(r"\sin x"), "sin x");
}

#[test]
fn renders_cdot_less_greater_and_common_operators_without_missing_glyphs() {
    let mut fonts = Fonts::core().unwrap();
    let formulas = [
        r"a \less b",
        r"a \greater b",
        r"a \lt b",
        r"a \gt b",
        r"a \cdot b",
        r"a \cdotp b",
        r"a + \cdots + b",
        r"a + \ldots + b",
        r"a \times b \div c \pm d",
        r"a \le b \ge c \ne d \approx e \equiv f \sim g",
        r"a \to b \leftarrow c \leftrightarrow d",
        r"a \mid b \parallel c \setminus d \ast e \star f \circ g \bullet h",
        r"\sum \prod \int \partial \infty \cap \neg",
    ];
    let mut out = DisplayList::new(TEST_CANVAS);
    for tex in formulas {
        let list = layout_tex(tex, false, 64, &fonts)
            .unwrap_or_else(|e| panic!("failed to layout {tex}: {e:?}"));
        assert!(list.width > 0.0, "{tex}");
        draw(
            &list,
            &mut fonts,
            &mut out,
            (10.0, 100.0),
            10.0,
            [0.0; 3],
            false,
        );
    }
    let mut context = weavon_core::Context::pure();
    fonts.report(&mut context);
    assert!(
        context.diagnostics().is_empty(),
        "expected no missing glyph diagnostics, got: {:?}",
        context.diagnostics()
    );
    assert!(actual_texts(&out).contains(&"\u{22C5}"), "{out:?}");
    let list = layout_tex(r"a \cdot b", false, 64, &fonts).unwrap();
    let mut artifact_out = DisplayList::new(TEST_CANVAS);
    draw(
        &list,
        &mut fonts,
        &mut artifact_out,
        (10.0, 100.0),
        10.0,
        [0.0; 3],
        true,
    );
    assert!(actual_texts(&artifact_out).is_empty(), "{artifact_out:?}");
}

#[test]
fn stops_at_deep_groups() {
    let deep = format!("{}x{}", "{".repeat(10_000), "}".repeat(10_000));
    assert_eq!(tex_to_text(&deep), "x");
}

#[test]
fn renders_set_calculus_vector_symbols_and_upright_mathbf() {
    let mut fonts = Fonts::core().unwrap();
    let formulas = [
        r"x \in A \notin B \ni c",
        r"\nabla f = 0",
        r"A \cap B = \emptyset",
        r"\forall x \exists y (x \cup y \subseteq Z)",
        r"p \land q \lor r \Rightarrow s \Leftrightarrow t",
        r"u \oplus v \otimes w \perp n",
        r"x \mapsto f(x)",
    ];
    let mut out = DisplayList::new(TEST_CANVAS);
    for tex in formulas {
        let list = layout_tex(tex, false, 64, &fonts)
            .unwrap_or_else(|e| panic!("failed to layout {tex}: {e:?}"));
        assert!(list.width > 0.0, "{tex}");
        draw(
            &list,
            &mut fonts,
            &mut out,
            (10.0, 100.0),
            10.0,
            [0.0; 3],
            false,
        );
    }
    let mut ctx = weavon_core::Context::pure();
    fonts.report(&mut ctx);
    assert!(
        ctx.diagnostics().is_empty(),
        "expected no missing-glyph warnings, got: {:?}",
        ctx.diagnostics()
    );
    let actual = actual_texts(&out);
    for symbol in ["\u{2208}", "\u{2207}", "\u{2205}", "\u{2200}", "\u{2203}"] {
        assert!(actual.contains(&symbol), "missing {symbol} in {actual:?}");
    }

    // `\mathbf{A}` renders in upright bold roman (`MathFont::Bold`), not bold-italic.
    let bold_list = layout_tex(r"\mathbf{A}", false, 64, &fonts).unwrap();
    let has_upright_bold = body_items(&bold_list).iter().any(|item| {
        matches!(
            item,
            MathItem::Glyph {
                font: MathFont::Bold,
                text,
                ..
            } if text == "A"
        )
    });
    assert!(
        has_upright_bold,
        "expected upright bold A: {:?}",
        bold_list.items
    );

    let boldit_list = layout_tex(r"\mathbfit{A}", false, 64, &fonts).unwrap();
    let has_bold_italic = body_items(&boldit_list).iter().any(|item| {
        matches!(
            item,
            MathItem::Glyph {
                font: MathFont::BoldItalic,
                text,
                ..
            } if text == "A"
        )
    });
    assert!(
        has_bold_italic,
        "expected bold-italic A for \\mathbfit: {:?}",
        boldit_list.items
    );
}

#[test]
fn vector_nabla_at_4_1pt_keeps_its_place_in_hundredths_of_a_point() {
    let mut fonts = Fonts::core().unwrap();
    let mut out = DisplayList::new(TEST_CANVAS);
    assert!(draw_vector_symbol(
        &mut fonts,
        &mut out,
        '\u{2207}',
        (0.0, 0.0),
        4.1,
        [0.0; 3],
        true,
    ));
    let [DrawOp::Symbol(symbol)] = out.ops() else {
        panic!("{out:?}");
    };
    let Shape::Segments(segments) = &symbol.paths[0].shape else {
        panic!("{symbol:?}");
    };
    let at =
        |point: &Point| [point.inline, point.block_from_end].map(|v| (v * 100.0).round() as i32);
    let points: Vec<_> = segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Move(point) | Segment::Line(point) => Some(at(point)),
            _ => None,
        })
        .collect();
    assert_eq!(points, [[33, 262], [254, 262], [143, 16]]);
}

fn drawn_glyphs(list: &DisplayList) -> Vec<u16> {
    let mut out = Vec::new();
    for op in list.ops() {
        if let DrawOp::Text(text) = op {
            for run in &text.runs {
                out.extend_from_slice(&run.glyphs);
            }
        }
    }
    out
}

#[test]
fn rtl_text_in_math_matches_body_visual_glyph_order() {
    let mut fonts = Fonts::core().unwrap();
    let body_glyphs = |fonts: &mut Fonts, word: &str| {
        let mut out = DisplayList::new(TEST_CANVAS);
        fonts.show(
            &mut out,
            word,
            Font::REGULAR,
            10.0,
            [0.0; 3],
            (0.0, 0.0),
            Direction::Rtl,
            1.0,
        );
        drawn_glyphs(&out)
    };
    let hebrew = body_glyphs(&mut fonts, "שלום");
    let arabic = body_glyphs(&mut fonts, "مرحبا");
    assert_eq!(hebrew.len(), 4);
    assert_eq!(arabic.len(), 5);

    for (tex, expected) in [
        (r"\text{שלום}", &hebrew),
        (r"\mathrm{שלום}", &hebrew),
        (r"\operatorname{שלום}", &hebrew),
        (r"\text{مرحبا}", &arabic),
        (r"\mathrm{مرحبا}", &arabic),
        (r"\operatorname{مرحبا}", &arabic),
    ] {
        let list = layout_tex(tex, false, 64, &fonts).unwrap();
        let mut out = DisplayList::new(TEST_CANVAS);
        draw(
            &list,
            &mut fonts,
            &mut out,
            (10.0, 100.0),
            10.0,
            [0.0; 3],
            false,
        );
        assert_eq!(drawn_glyphs(&out), *expected, "{tex}");
    }

    let sub_list = layout_tex(r"x_{\text{שלום}}", false, 64, &fonts).unwrap();
    let mut sub_out = DisplayList::new(TEST_CANVAS);
    draw(
        &sub_list,
        &mut fonts,
        &mut sub_out,
        (10.0, 100.0),
        10.0,
        [0.0; 3],
        false,
    );
    let sub_glyphs = drawn_glyphs(&sub_out);
    assert!(
        sub_glyphs.ends_with(&hebrew),
        "expected subscript glyphs to end with visual Hebrew {hebrew:?}, got {sub_glyphs:?}"
    );

    let mixed = layout_tex(r"\text{A שלום}", false, 64, &fonts).unwrap();
    let mut mixed_out = DisplayList::new(TEST_CANVAS);
    draw(
        &mixed,
        &mut fonts,
        &mut mixed_out,
        (10.0, 100.0),
        10.0,
        [0.0; 3],
        false,
    );
    let mixed_glyphs = drawn_glyphs(&mixed_out);
    assert!(
        mixed_glyphs.ends_with(&hebrew),
        "expected mixed bidi text to draw Hebrew visually {hebrew:?}, got {mixed_glyphs:?}"
    );
}

#[test]
fn rtl_math_with_embedded_digits_and_latin_matches_text_visual_order() {
    let mut fonts = Fonts::core().unwrap();
    let render_glyphs = |fonts: &mut Fonts, tex: &str| {
        let list = layout_tex(tex, false, 64, fonts).unwrap();
        let mut out = DisplayList::new(TEST_CANVAS);
        draw(&list, fonts, &mut out, (10.0, 100.0), 10.0, [0.0; 3], false);
        drawn_glyphs(&out)
    };
    for (reference, candidate) in [
        (r"\text{אב12גד}", r"\mathrm{אב12גד}"),
        (r"\text{אב12גד}", r"\operatorname{אב12גד}"),
        (r"\text{שלום123ABC}", r"\mathrm{שלום123ABC}"),
        (r"\text{שלום123ABC}", r"\operatorname{שלום123ABC}"),
        (r"\text{مرحبا123ABC}", r"\mathrm{مرحبا123ABC}"),
        (r"\text{ABCאב12גדDEF}", r"\mathrm{ABCאב12גדDEF}"),
        (r"x_{\text{אב12גד}}", r"x_{\mathrm{אב12גד}}"),
    ] {
        let want = render_glyphs(&mut fonts, reference);
        let got = render_glyphs(&mut fonts, candidate);
        assert_eq!(got, want, "{candidate} differed from {reference}");
    }
    let frac = render_glyphs(&mut fonts, r"\frac{\text{אב12גד}}{\mathrm{אב12גד}}");
    let single = render_glyphs(&mut fonts, r"\text{אב12גד}");
    assert_eq!(frac, [single.as_slice(), single.as_slice()].concat());
}
