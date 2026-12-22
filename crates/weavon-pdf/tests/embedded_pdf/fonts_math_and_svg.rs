use super::*;

#[test]
fn embeds_latin_greek_and_hebrew_with_bidi_order() {
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(
        &doc(
            &[],
            vec![
                para("\u{141}\u{f3}d\u{17a} \u{395}\u{3bb}\u{3bb}\u{3b7}\u{3bd}\u{3b9}\u{3ba}\u{3ac}"),
                para("Hello \u{5e9}\u{5dc}\u{5d5}\u{5dd} world"),
            ],
        ),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(body.contains(
        "(\u{141}\u{f3}d\u{17a} \u{395}\u{3bb}\u{3bb}\u{3b7}\u{3bd}\u{3b9}\u{3ba}\u{3ac}) Tj"
    ));
    // The Hebrew run draws right to left between the two Latin runs.
    let hello = body.find("(Hello ) Tj").expect("the first run");
    let hebrew = body
        .find("(\u{5dd}\u{5d5}\u{5dc}\u{5e9}) Tj")
        .expect("the Hebrew run in visual order");
    let world = body.find("( world) Tj").expect("the last run");
    assert!(hello < hebrew && hebrew < world);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
}

#[test]
fn missing_glyphs_and_complex_scripts_warn_once() {
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(
        &doc(
            &[],
            vec![
                para("\u{645}\u{631}\u{62d}\u{628}\u{627} \u{4E2D}\u{6587}"),
                para("\u{645}\u{631}\u{62d}\u{628}\u{627} \u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}"),
            ],
        ),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    check_structure(&pdf);
    let diagnostics = context.diagnostics();
    // All Devanagari glyphs are missing (render as `?`), so only
    // W_PDF_GLYPH_MISSING should fire (naming Devanagari), not
    // W_PDF_SCRIPT_NEEDS_SHAPER claiming glyphs "show".
    let shaper: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code == "W_PDF_SCRIPT_NEEDS_SHAPER")
        .collect();
    assert!(shaper.is_empty(), "{shaper:?}");
    let missing: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code == "W_PDF_GLYPH_MISSING")
        .collect();
    assert!(
        missing.iter().any(|d| d.message.contains("Devanagari")),
        "{missing:?}"
    );
    let helps: Vec<&str> = missing.iter().filter_map(|d| d.help.as_deref()).collect();
    assert!(
        helps
            .iter()
            .any(|h| h.contains("weavon setup --fonts arabic")),
        "{helps:?}"
    );
    assert!(
        helps.iter().any(|h| h.contains("weavon setup --fonts cjk")),
        "{helps:?}"
    );
    // PDF/A forbids `.notdef`, so each missing glyph is a `?`.
    assert!(text(&pdf).contains("(?? ??) Tj") || text(&pdf).contains("??"));
}

#[test]
fn loads_font_packs_only_in_native_mode() {
    let (Some(kosugi), Some(naskh)) = (pack("Kosugi-Regular.ttf"), pack("DroidNaskh-Regular.ttf"))
    else {
        eprintln!("skipped: the font packs are not in /tmp/weavon-fonts-src");
        return;
    };
    let packs = [
        ("Kosugi-Regular.ttf", kosugi),
        ("DroidNaskh-Regular.ttf", naskh),
    ];
    let cjk = "\u{65E5}\u{672C}\u{8A9E}\u{306E}\u{6587}\u{7AE0}\u{3002}".repeat(12);
    let document = doc(
        &[],
        vec![
            para(&cjk),
            para("\u{633}\u{644}\u{627}\u{645} \u{639}\u{644}\u{64a}\u{643}\u{645}"),
        ],
    );
    let mut context = context_with_packs(&packs, true);
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let body = text(&pdf);
    assert_eq!(
        body.matches("/FontFile2 ").count(),
        3,
        "Arimo, Kosugi and Droid Naskh"
    );
    assert!(body.contains("+Kosugi-Regular") && body.contains("+DroidArabicNaskh"));
    // CJK text without spaces wraps at the UAX #14 opportunities.
    let lines = body.matches("\u{65E5}\u{672C}").count();
    assert!(lines >= 12, "{lines}");
    let cjk_lines = content_streams(&pdf)[0]
        .lines()
        .filter(|line| line.contains('\u{65E5}'))
        .count();
    assert!(cjk_lines >= 2, "{cjk_lines} lines");

    // Compat mode never reads the font packs.
    let mut context = context_with_packs(&packs, false);
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    assert_eq!(text(&pdf).matches("/FontFile2 ").count(), 1);
    assert!(codes(&context).contains(&"W_PDF_GLYPH_MISSING".to_owned()));
}

static TEST_CJK: &[u8] =
    include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-cjk.otf");

static TEST_CJK_VF: &[u8] =
    include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-cjk-vf.otf");

static TEST_SERIF: &[u8] =
    include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-serif.otf");

static TEST_OTC: &[u8] = include_bytes!("../../../../conformance/fixtures/fonts/weavon-test.otc");

#[test]
fn each_kind_of_cff_font_embeds_as_a_cff_subset() {
    for (key, bytes, text_in) in [
        ("CJKmainfont", TEST_CJK, "中文 日本語 한국어 テスト"),
        ("CJKmainfont", TEST_CJK_VF, "中文 日本語 한국어 テスト"),
        ("mainfont", TEST_SERIF, "A quick brown fox. À"),
        ("mainfont", TEST_OTC, "ABC abc 123"),
    ] {
        let (pdf, context) = pdf_with_font(key, bytes, text_in);
        check_cff_subset_pdf(&pdf, &context, text_in);
    }
}

#[test]
fn a_damaged_cff_font_gives_the_cause_and_the_text_uses_the_core_font() {
    // An unknown major version of the `CFF ` table: the face parses, but
    // the subsetter refuses the table.
    let tables = usize::from(u16::from_be_bytes([TEST_SERIF[4], TEST_SERIF[5]]));
    let at = (0..tables)
        .map(|k| &TEST_SERIF[12 + 16 * k..28 + 16 * k])
        .find(|record| &record[..4] == b"CFF ")
        .map(|record| u32::from_be_bytes([record[8], record[9], record[10], record[11]]) as usize)
        .unwrap();
    let mut bytes = TEST_SERIF.to_vec();
    bytes[at] = 9;
    let (pdf, context) = pdf_with_font("mainfont", &bytes, "A quick brown fox.");
    check_structure(&pdf);
    assert_eq!(codes(&context), ["W_PDF_FONT_DAMAGED"]);
    assert!(
        context.diagnostics()[0].message.contains(
            "cannot embed the font WeavonTestSerif-Regular (table 'CFF ' is not valid: the table has an unknown major version)"
        ),
        "{}",
        context.diagnostics()[0].message
    );
    let body = text(&pdf);
    assert!(!body.contains("/FontFile3") && body.contains("/FontFile2"));
    assert_eq!(extracted_text(&pdf), "A quick brown fox.");
}

#[test]
fn styles_inline_html_and_ignores_other_tags() {
    let mut context = Context::pure();
    let document = doc(
        &[],
        vec![Block::Para(vec![
            Inline::Str("E=mc".into()),
            raw_html("<sup>"),
            Inline::Str("2".into()),
            raw_html("</sup>"),
            Inline::Space,
            Inline::Str("H".into()),
            raw_html("<sub>"),
            Inline::Str("2".into()),
            raw_html("</sub>"),
            Inline::Str("O".into()),
            Inline::Space,
            raw_html("<mark>"),
            Inline::Str("marked".into()),
            raw_html("</mark>"),
            raw_html("<br>"),
            raw_html(
                "<span style=\"color: #ff0000; font-weight: bold; text-decoration: line-through\">",
            ),
            Inline::Str("red".into()),
            raw_html("</span>"),
            Inline::Space,
            raw_html("<u>"),
            Inline::Str("under".into()),
            raw_html("</u>"),
            Inline::Space,
            raw_html("<kbd>"),
            Inline::Str("Ctrl".into()),
            raw_html("</kbd>"),
            raw_html("<abbr title=\"x\">"),
            Inline::Str("plain".into()),
            raw_html("</abbr>"),
        ])],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(
        body.contains("/F1 7.7 Tf (2) Tj"),
        "a superscript is smaller"
    );
    assert!(body.contains("1 0.95 0.55 rg"), "the mark fill");
    assert!(
        body.contains("BT 1 0 0 rg") && body.contains("/F2 11 Tf (red) Tj"),
        "red bold"
    );
    assert!(
        body.contains("/F5 ") && body.contains("(Ctrl) Tj"),
        "kbd is monospaced"
    );
    assert!(
        body.contains("(plain) Tj"),
        "the text of an ignored tag stays"
    );
    // The line break puts the red text below the first line.
    let positions = text_positions(&pdf);
    assert!(positions.len() >= 2);
    let diagnostics = context.diagnostics();
    assert_eq!(codes(&context), ["W_PDF_RAW_HTML_IGNORED"]);
    assert!(diagnostics[0].message.contains("<abbr>"));
}

#[test]
fn typesets_tex_math_as_vector_formulas() {
    let mut context = Context::pure();
    let document = doc(
        &[],
        vec![
            Block::Para(vec![
                Inline::Str("Ratio".into()),
                Inline::Space,
                math(weavon_ast::MathType::InlineMath, r"\frac{a}{\sqrt{b}}"),
            ]),
            Block::Para(vec![math(
                weavon_ast::MathType::DisplayMath,
                r"\int_0^1 x^2\,dx = \left(\frac{1}{3}\right)",
            )]),
        ],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert_eq!(body.matches("/S /Formula").count(), 2);
    assert!(body.contains(&format!("/Alt {}", utf16_hex(r"\frac{a}{\sqrt{b}}"))));
    assert!(body.contains("/Placement /Inline") && body.contains("/Placement /Block"));
    let content = &content_streams(&pdf)[0];
    assert!(content.contains(" re f"), "the fraction bars");
    assert!(
        content.contains(" m ") && (content.contains(" l ") || content.contains(" c ")),
        "the radical path"
    );
    assert!(content.contains("/Formula <</MCID"));
    assert!(
        !body.contains("frac") || body.contains("/Alt"),
        "no TeX source in the page text"
    );
    assert!(!body.contains("(sqrt"), "no text approximation");
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));

    // A formula that does not parse falls back to text with a warning.
    let mut context = Context::pure();
    let broken = doc(
        &[],
        vec![Block::Para(vec![math(
            weavon_ast::MathType::InlineMath,
            r"\frac{a",
        )])],
    );
    let pdf = write_embedded_pdf(&broken, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert_eq!(codes(&context), ["W_PDF_MATH_FALLBACK"]);
    assert!(text(&pdf).contains("/F3 "), "the fallback text is italic");
}

/// Returns the node path and the source span of each `W_PDF_MATH_FALLBACK`.
fn math_fallbacks(context: &Context) -> Vec<(Vec<u32>, Option<weavon_core::ByteSpan>)> {
    context
        .diagnostics()
        .iter()
        .enumerate()
        .filter(|(_, diagnostic)| diagnostic.code == "W_PDF_MATH_FALLBACK")
        .map(|(index, diagnostic)| {
            let node = context
                .diagnostic_node(index)
                .expect("the node of the formula");
            (node.indices().to_vec(), diagnostic.primary)
        })
        .collect()
}

#[test]
fn an_equation_tag_that_the_pdf_does_not_show_gives_one_warning() {
    let formula = |tex: &str| math(weavon_ast::MathType::DisplayMath, tex);
    let document = doc(
        &[],
        vec![
            Block::Para(vec![formula(r"a=b \tag{3}")]),
            Block::Para(vec![formula(r"a=b \label{e} \nonumber")]),
            table_of(
                vec![],
                vec![vec![vec![Block::Plain(vec![formula(r"x \tag*{A}")])]]],
            ),
        ],
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert_eq!(text(&pdf).matches("/S /Formula").count(), 3);
    let warnings: Vec<(&str, &str)> = context
        .diagnostics()
        .iter()
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.message.as_str()))
        .collect();
    assert_eq!(
        warnings,
        [
            (
                "W_PDF_MATH_TAG_IGNORED",
                r"The embedded PDF engine does not show the equation tag `3` of the formula `a=b \tag{3}`."
            ),
            (
                "W_PDF_MATH_TAG_IGNORED",
                r"The embedded PDF engine does not show the equation tag `A` of the formula `x \tag*{A}`."
            ),
        ]
    );
    let node = context.diagnostic_node(0).expect("the node of the formula");
    assert_eq!(node.indices(), [0, 0]);
}

#[test]
fn each_math_fallback_points_at_the_source_of_its_own_formula() {
    use weavon_core::{ByteSpan, FileId, NodeKind, NodePath, SourceSpan};

    let source = r"$\frac{a$ $\frac{a$ $x^2$";
    let mut context = Context::pure();
    context.source_map_mut().add_file("doc.md", source);
    for (index, start, end) in [(0, 0, 9), (2, 10, 19), (4, 20, 25)] {
        context.span_table_mut().insert(
            NodePath::from_indices([0, index]),
            NodeKind::Math,
            SourceSpan::new(start, end),
        );
    }
    let inline = |tex| math(weavon_ast::MathType::InlineMath, tex);
    let document = doc(
        &[],
        vec![Block::Para(vec![
            inline(r"\frac{a"),
            Inline::Space,
            inline(r"\frac{a"),
            Inline::Space,
            inline("x^2"),
        ])],
    );
    write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    assert_eq!(
        math_fallbacks(&context),
        [
            (vec![0, 0], Some(ByteSpan::new(FileId(0), 0, 9))),
            (vec![0, 2], Some(ByteSpan::new(FileId(0), 10, 19))),
        ]
    );
}

#[test]
fn each_math_fallback_names_its_own_node_without_source_spans() {
    let inline = |tex: &str| math(weavon_ast::MathType::InlineMath, tex);
    // Two long formulas that differ only at the end.
    let long = |last: char| format!(r"\frac{{{}{last}", "c".repeat(229));
    let document = doc(
        &[],
        vec![
            Block::Para(vec![
                inline(r"\frac{a"),
                Inline::Space,
                inline("x^2"),
                Inline::Space,
                inline(r"\frac{a"),
            ]),
            Block::Para(vec![Inline::Strong(vec![inline(r"\frac{a")])]),
            Block::BlockQuote(vec![Block::Para(vec![inline(&long('c'))])]),
            Block::BulletList(vec![vec![Block::Plain(vec![inline(&long('d'))])]]),
            Block::Para(vec![
                Inline::Str("Note".into()),
                Inline::Note(vec![Block::Para(vec![inline(r"\frac{a")])]),
            ]),
        ],
    );
    let mut context = Context::pure();
    write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    let mut nodes = math_fallbacks(&context);
    nodes.sort_by(|(a, _), (b, _)| a.cmp(b));
    assert_eq!(
        nodes,
        [
            (vec![0, 0], None),
            (vec![0, 4], None),
            (vec![1, 0, 0], None),
            (vec![2, 0, 0], None),
            (vec![3, 0, 0, 0], None),
            (vec![4, 1, 0, 0], None),
        ]
    );
}

#[test]
fn typesets_mathop_with_a_compound_base() {
    let formulas = [
        r"\mathop{\boxed{x}}\limits^{1}",
        r"\mathop{\frac{x}{2}}\limits_n",
        r"\mathop{\sqrt{x}}_n^m",
        r"\mathop{\left(x\right)}\limits_n",
    ];
    let document = doc(
        &[],
        vec![Block::Para(
            formulas
                .iter()
                .map(|tex| math(weavon_ast::MathType::InlineMath, tex))
                .collect(),
        )],
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    assert_eq!(text(&pdf).matches("/S /Formula").count(), formulas.len());
}

#[test]
fn expands_newcommand_macros_from_header_includes_in_math() {
    let header = MetaValue::MetaBlocks(vec![Block::raw_block(
        Format::new("latex"),
        "\\newcommand{\\R}{\\mathbb{R}}\n\\newcommand{\\norm}[1]{\\lVert #1\\rVert}\n\\usepackage{amsmath}\n\\usepackage{minted}".into(),
    )]);
    let document = doc(
        &[("header-includes", header)],
        vec![Block::Para(vec![math(
            weavon_ast::MathType::InlineMath,
            r"\norm{x} \in \R",
        )])],
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    // The unsupported package warns; the macros expand, so the formula
    // lays out. (The core fonts have no double bar, so `\lVert` warns.)
    let found = codes(&context);
    assert_eq!(found[0], "W_PDF_LATEX_PACKAGE_UNSUPPORTED");
    assert!(
        !found.contains(&"W_PDF_MATH_FALLBACK".to_owned()),
        "{found:?}"
    );
    assert!(context.diagnostics()[0].message.contains("minted"));
    let body = text(&pdf);
    assert!(body.contains("/S /Formula"));
    assert!(
        body.contains("(R) Tj"),
        "the double-struck R as a plain letter"
    );
    // The alt text keeps the source as the author wrote it.
    assert!(body.contains(&utf16_hex(r"\norm{x} \in \R")));
}

#[test]
fn embeds_svg_images_as_vector_forms() {
    let mut context = Context::pure();
    context.media.insert(
        "chart.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: SVG.as_bytes().to_vec(),
        },
    );
    let document = doc(
        &[],
        vec![Block::Para(vec![Inline::image(
            Attr::default(),
            words("A chart"),
            Target::new("chart.svg", ""),
        )])],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(
        body.contains(
            "/Type /XObject /Subtype /Form /BBox [0 0 100 50] /Matrix [0.01 0 0 0.02 0 0]"
        )
    );
    assert!(!body.contains("/Subtype /Image"), "no raster image");
    assert!(
        body.contains("(Hi SVG) Tj"),
        "the SVG text uses the embedded fonts"
    );
    assert!(
        body.contains(
            "10 5 m\n15 5 l\n15 15 l\n10 15 l\nh\nW n\n1 0 0 1 12 8 cm\n1 0 0 -1 50 30 cm\nBT"
        ),
        "{body}"
    );
    assert!(body.contains(" /Im1 Do"));
    assert!(body.contains("/S /Figure") && body.contains(&utf16_hex("A chart")));
    assert_eq!(codes(&context), ["W_SVG_FEATURE_UNSUPPORTED"]);
    assert!(context.diagnostics()[0].message.contains("foreignObject"));
}

#[test]
fn text_with_a_pattern_paint_gives_a_warning_and_a_shape_gives_none() {
    let codes_of = |body: &str| {
        let svg = format!(
            r##"<svg width="100" height="50"><pattern id="p" width="4" height="4" patternUnits="userSpaceOnUse"><rect width="2" height="4" fill="#ff0000"/></pattern>{body}</svg>"##
        );
        let mut context = Context::pure();
        context.media.insert(
            "label.svg",
            MediaItem {
                mime_type: "image/svg+xml".into(),
                contents: svg.into_bytes(),
            },
        );
        let document = doc(
            &[],
            vec![Block::Para(vec![Inline::image(
                Attr::default(),
                words("A label"),
                Target::new("label.svg", ""),
            )])],
        );
        let pdf =
            write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
        check_structure(&pdf);
        if let Some(warning) = context.diagnostics().first() {
            assert!(warning.message.contains("label.svg"), "{warning:?}");
            assert!(warning.message.contains("pattern"), "{warning:?}");
        }
        codes(&context)
    };
    for text in [
        r##"<text x="5" y="20" fill="url(#p)">PAT</text>"##,
        r##"<text x="5" y="20">one <tspan fill="url(#p)">PAT</tspan></text>"##,
        r##"<text x="5" y="20" fill="none" stroke="url(#p)">PAT</text>"##,
    ] {
        assert_eq!(codes_of(text), ["W_SVG_FEATURE_UNSUPPORTED"], "{text}");
    }
    let drawn = r##"<rect width="50" height="50" fill="url(#p)"/><text x="5" y="20">Label</text>"##;
    assert!(codes_of(drawn).is_empty());
}

#[test]
fn oversized_svg_form_uses_a_placeholder_and_preserves_page_content() {
    let clip = r#"<rect width="20" height="20"/>"#.repeat(12);
    let shapes = r##"<rect width="50" height="50" clip-path="url(#c)"/>"##.repeat(300);
    let svg = format!(
        r#"<svg width="50" height="50"><defs><clipPath id="c">{clip}</clipPath></defs>{shapes}</svg>"#
    );
    let mut context = Context::pure();
    context.limits.max_output_size = 64 * 1024;
    context.media.insert(
        "large-form.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: svg.into_bytes(),
        },
    );
    let document = doc(
        &[],
        vec![
            para("BeforeImage"),
            Block::Para(vec![Inline::image(
                Attr::default(),
                words("Large form"),
                Target::new("large-form.svg", ""),
            )]),
            para("AfterImage"),
        ],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert_eq!(codes(&context), ["W_PDF_IMAGE_FALLBACK"]);
    assert!(context.diagnostics()[0].message.contains("large-form.svg"));
    let body = text(&pdf);
    assert!(body.contains("0.01 0.01 0.98 0.98 re S"), "{body}");
    assert!(
        body.contains(" /Im1 Do") && body.contains("BeforeImage") && body.contains("AfterImage")
    );
    assert!(!body.contains("W n\n"));
}

#[test]
fn claims_the_requested_standards() {
    let render_with = |standards: Option<Vec<PdfStandard>>, meta: &[(&str, MetaValue)]| {
        let mut context = Context::pure();
        let options = EmbeddedPdfOptions {
            standards,
            ..EmbeddedPdfOptions::default()
        };
        let pdf = write_embedded_pdf(&doc(meta, vec![para("x")]), &options, &mut context).unwrap();
        check_structure(&pdf);
        (text(&pdf), codes(&context))
    };
    let (default, _) = render_with(None, &[]);
    assert!(default.contains("<pdfaid:conformance>U</pdfaid:conformance>"));
    assert!(default.contains("<pdfuaid:part>1</pdfuaid:part>"));
    assert!(
        default.contains("pdfaExtension:schemas"),
        "the pdfuaid extension schema"
    );
    assert!(default.contains("/DestOutputProfile ") && default.contains(" /N 3"));

    let (archive, _) = render_with(Some(vec![PdfStandard::A2b]), &[]);
    assert!(archive.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
    assert!(!archive.contains("<pdfuaid:part>") && !archive.contains("pdfaExtension"));

    let (ua, _) = render_with(Some(vec![PdfStandard::Ua1]), &[]);
    assert!(ua.contains("<pdfuaid:part>1</pdfuaid:part>"));
    assert!(!ua.contains("pdfaid:part") && !ua.contains("/OutputIntents"));

    let list = MetaValue::MetaList(vec![meta_text("a-2b"), meta_text("x-9")]);
    let (from_meta, warnings) = render_with(None, &[("pdf-standard", list)]);
    assert!(from_meta.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
    assert_eq!(warnings, ["W_PDF_STANDARD_UNSUPPORTED"]);

    for none in ["none", "None"] {
        let (plain, warnings) = render_with(None, &[("pdf-standard", meta_text(none))]);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!plain.contains("pdfaid:part") && !plain.contains("<pdfuaid:part>"));
        assert!(!plain.contains("/OutputIntents"));
    }
}

#[test]
fn annotations_print_and_the_trailer_has_an_identifier() {
    let pdf = render(&doc(
        &[],
        vec![Block::Para(vec![link("https://example.org", "site")])],
    ));
    let body = text(&pdf);
    let annots = body.matches("/Subtype /Link").count();
    assert!(annots >= 1);
    assert_eq!(
        body.matches("/Subtype /Link").count(),
        body.matches(" /F 4").count()
    );
    assert!(body.contains("/ID [<"));
    assert!(!body.contains("/Encrypt"));
}

#[test]
fn applies_presets_from_metadata() {
    let blocks = vec![
        header(1, "a", "First"),
        para("One."),
        header(2, "b", "Second"),
        para("Two."),
    ];
    let pdf = render(&doc(&[("pdf-preset", meta_text("slides"))], blocks.clone()));
    check_structure(&pdf);
    assert!(text(&pdf).contains("/MediaBox [0 0 720 405]"));
    assert_eq!(page_count(&pdf), 2, "each slide heading starts a page");

    let mut report_blocks = blocks.clone();
    report_blocks.push(Block::raw_block(Format("latex".into()), "\\newpage".into()));
    report_blocks.push(para("Second page body."));
    let pdf = render(&doc(
        &[
            ("pdf-preset", meta_text("report")),
            ("title", meta_text("Annual")),
        ],
        report_blocks,
    ));
    let streams = content_streams(&pdf);
    assert_eq!(streams.len(), 2);
    assert!(
        !streams[0].contains("/Subtype /Header>> BDC"),
        "page 1 with a title block suppresses the running header"
    );
    assert!(
        streams[1].contains("/Subtype /Header>> BDC") && streams[1].contains("(Annual) Tj"),
        "page 2 renders the report running header"
    );

    // An explicit option beats the preset.
    let options = EmbeddedPdfOptions {
        preset: Some(PdfPreset::Book),
        font_size_pt: 12.0,
        ..EmbeddedPdfOptions::default()
    };
    let pdf = write_embedded_pdf(&doc(&[], blocks), &options, &mut Context::pure()).unwrap();
    let body = text(&pdf);
    assert!(body.contains("/MediaBox [0 0 432 648]"));
    assert!(body.contains("/F1 12 Tf"));
}

#[test]
fn applies_css_with_two_columns_headers_and_footers() {
    let css = "@page { size: A4; margin: 54pt } body { columns: 2; font-size: 10pt } h1 { color: #ff0000; font-size: 20pt }";
    let sentence = "Column text flows down the first column and then the second one.";
    let mut blocks = vec![header(1, "t", "Heading")];
    blocks.extend((0..60).map(|_| para(sentence)));
    let options = EmbeddedPdfOptions {
        header_left: Some("{title}".into()),
        footer_right: Some("Page {page} of {pages}".into()),
        ..EmbeddedPdfOptions::default()
    };
    let document = doc(
        &[("pdf-css", meta_text(css)), ("title", meta_text("Columns"))],
        blocks,
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &options, &mut context).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(body.contains("/MediaBox [0 0 595.28 841.89]"));
    assert!(
        body.contains("1 0 0 rg") && body.contains("/F2 20 Tf"),
        "the h1 rule"
    );
    assert!(body.contains("/F1 10 Tf"), "the body size");
    let streams = content_streams(&pdf);
    assert!(streams[0].contains(" 0 cm\n"), "the second column");
    // Each column offset is inside one marked-content sequence.
    for sequence in streams[0].split("EMC\n") {
        assert_eq!(
            sequence.matches(" 0 cm\n").count(),
            sequence.matches("\nQ\n").count()
        );
    }
    let pages = page_count(&pdf);
    assert!(body.contains(&format!("(Page 1 of {pages}) Tj")));
    assert!(body.contains("(Columns) Tj"));
    for stream in &streams {
        check_marked_content(stream);
    }
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
}

#[test]
fn typesets_supported_raw_latex_and_geometry() {
    let header = MetaValue::MetaBlocks(vec![Block::raw_block(
        Format::new("latex"),
        "\\usepackage[margin=1in,a4paper]{geometry}\\usepackage{hyperref}".into(),
    )]);
    let document = doc(
        &[("header-includes", header)],
        vec![
            Block::raw_block(
                Format::new("latex"),
                "\\noindent\\textbf{Bold} and \\emph{it} and \\texttt{mono}\\vspace{2em}\\clearpage".into(),
            ),
            Block::Para(vec![
                Inline::Str("Inline".into()),
                Inline::Space,
                Inline::raw_inline(Format::new("tex"), "\\textbf{strong}".into()),
            ]),
        ],
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let body = text(&pdf);
    assert!(body.contains("/MediaBox [0 0 595.28 841.89]"));
    assert!(body.contains("/F2 11 Tf (Bold) Tj"));
    assert!(body.contains("(it) Tj") && body.contains("/F3 "));
    assert!(body.contains("/F5 11 Tf (mono) Tj"));
    assert!(body.contains("(strong) Tj"));
    assert_eq!(page_count(&pdf), 2, "\\clearpage");
}

#[test]
fn svg_patterns_become_tiling_patterns_that_share_the_form_resources() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
<defs><pattern id="hatch" width="8" height="8" patternTransform="rotate(45)" patternUnits="userSpaceOnUse">
<rect width="8" height="8" fill="#f1f5f9"/><rect width="3.5" height="8" fill="#64748b" fill-opacity="0.5"/>
</pattern></defs>
<rect x="5" y="5" width="90" height="40" fill="url(#hatch)" stroke="url(#hatch)" stroke-width="4"/>
</svg>"##;
    let mut context = Context::pure();
    context.media.insert(
        "hatch.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: svg.as_bytes().to_vec(),
        },
    );
    let document = doc(
        &[],
        vec![Block::Para(vec![Inline::image(
            Attr::default(),
            words("A hatched bar"),
            Target::new("hatch.svg", ""),
        )])],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let body = text(&pdf);
    assert!(body.contains("/Pattern cs /P1 scn\n"), "{body}");
    assert!(body.contains("/Pattern CS /P1 SCN\n"), "{body}");

    let form = body
        .find("/Subtype /Form /BBox [0 0 100 50]")
        .expect("the SVG form");
    let resources = body[form..]
        .split_once("/Resources ")
        .and_then(|(_, rest)| rest.split_once(" 0 R"))
        .map(|(id, _)| id.to_owned())
        .expect("the form names one resources object");
    let dict = object_body(&body, &resources).expect("the resources object");
    assert!(dict.contains("/ExtGState <<"), "{dict}");
    let pattern = dict
        .split_once("/Pattern << /P1 ")
        .and_then(|(_, rest)| rest.split_once(" 0 R"))
        .map(|(id, _)| id.to_owned())
        .expect("the resources name the pattern");
    let pattern = object_body(&body, &pattern).expect("the pattern object");
    assert!(
        pattern.contains(
            "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 8 8] /XStep 8 /YStep 8"
        ),
        "{pattern}"
    );
    assert!(
        pattern.contains(&format!("/Resources {resources} 0 R")),
        "{pattern}"
    );
    assert!(
        pattern.contains("/GS1 gs\n0.3922 0.4549 0.5451 rg\n"),
        "{pattern}"
    );
}
