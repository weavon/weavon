use super::*;
use crate::display::TEST_CANVAS;

fn text_objects(list: &DisplayList) -> Vec<&TextObject> {
    (list.ops().iter())
        .map(|op| match op {
            DrawOp::Text(text) => text,
            _ => panic!("{op:?} is not text"),
        })
        .collect()
}

#[test]
fn measures_the_core_faces_like_helvetica_and_courier() {
    let mut fonts = Fonts::core().unwrap();
    assert!((fonts.measure("Hi", Font::REGULAR) - 0.944).abs() < 0.01);
    assert!((fonts.measure("Hi!", Font::MONO) - 1.8).abs() < 0.01);
    assert!(fonts.measure("Hi", Font::BOLD) > fonts.measure("Hi", Font::REGULAR) - 0.01);
}

#[test]
fn names_the_core_resources_and_records_glyphs() {
    let mut fonts = Fonts::core().unwrap();
    let mut out = DisplayList::new(TEST_CANVAS);
    fonts.show(
        &mut out,
        "Ab",
        Font::OBLIQUE,
        10.0,
        [0.0; 3],
        (1.0, 2.0),
        Direction::Ltr,
        1.0,
    );
    let [text] = text_objects(&out)[..] else {
        panic!("{out:?}");
    };
    assert!(text.origin.is_some_and(|origin| origin.skew > 0.0));
    assert_eq!(
        (text.runs[0].font, text.runs[0].size),
        (FontId::Program(3), 10.0)
    );
    fonts.show(
        &mut out,
        "x",
        Font::MONO_BOLD,
        10.0,
        [0.0; 3],
        (1.0, 2.0),
        Direction::Ltr,
        1.0,
    );
    let [_, text] = text_objects(&out)[..] else {
        panic!("{out:?}");
    };
    assert_eq!(
        (text.runs[0].font, text.runs[0].size),
        (FontId::Program(6), 10.0)
    );
    assert!(text.runs[0].bold && text.bold_width.is_some());
    assert_eq!(fonts.faces[0].used.len(), 2);
}

#[test]
fn a_shared_glyph_keeps_each_text_with_actual_text() {
    let mut fonts = Fonts::core().unwrap();
    let face = fonts.faces[0].data.face();
    let (fraction, division) = (face.glyph('\u{2044}'), face.glyph('\u{2215}'));
    assert!(
        fraction.is_some() && fraction == division,
        "Arimo shares the glyph"
    );
    let mut out = DisplayList::new(TEST_CANVAS);
    fonts.show(
        &mut out,
        "1\u{2044}2 1\u{2215}2",
        Font::REGULAR,
        10.0,
        [0.0; 3],
        (0.0, 0.0),
        Direction::Ltr,
        1.0,
    );
    let actual = |list: &DisplayList| -> Vec<String> {
        text_objects(list)
            .iter()
            .flat_map(|text| {
                let runs = text.runs.iter().filter_map(|run| match &run.text {
                    RunText::Actual(text) => Some(text),
                    RunText::Glyphs | RunText::Joined => None,
                });
                runs.chain(&text.actual).cloned()
            })
            .collect()
    };
    assert_eq!(actual(&out), ["\u{2215}"]);
    let glyph = fraction.unwrap().0;
    assert_eq!(
        fonts.faces[0].used.get(&GlyphId(glyph)),
        Some(&vec!['\u{2044}'])
    );
    // The same character again needs no `/ActualText`.
    let mut again = DisplayList::new(TEST_CANVAS);
    fonts.show(
        &mut again,
        "\u{2044}",
        Font::REGULAR,
        10.0,
        [0.0; 3],
        (0.0, 0.0),
        Direction::Ltr,
        1.0,
    );
    assert!(actual(&again).is_empty());
}

/// Only the file of the selected `mainfont` gives the bold face of
/// `mainfont`: the bold face of a later collection is not paired.
#[test]
fn main_bold_comes_from_the_selected_mainfont_file() {
    let core = core_faces().unwrap();
    let (cousine, arimo, arimo_bold) = (&core[2], &core[0], &core[1]);
    // The faces of the extras have the indices 3, 4 and 5.
    let fonts = Fonts::with_extras(vec![
        (Role::Main, Arc::clone(cousine)),
        (Role::Main, Arc::clone(arimo)),
        (Role::MainBold, Arc::clone(arimo_bold)),
    ])
    .unwrap();
    assert_eq!(fonts.stacks[1].1, [3, 1, 0, 4]);
    let fonts = Fonts::with_extras(vec![
        (Role::Main, Arc::clone(arimo)),
        (Role::MainBold, Arc::clone(arimo_bold)),
    ])
    .unwrap();
    assert_eq!(fonts.stacks[1].1, [4, 3, 1, 0]);
}

#[test]
fn a_missing_glyph_becomes_a_question_mark_and_a_warning() {
    let mut fonts = Fonts::core().unwrap();
    let runs = fonts.runs("\u{4E2D}", Font::REGULAR, Direction::Ltr);
    assert_eq!(runs.len(), 1);
    let question = fonts.faces[0].data.face().glyph('?').unwrap().0;
    assert_eq!(runs[0].glyphs, vec![(question, 0)]);
    let mut context = Context::pure();
    fonts.report(&mut context);
    let diagnostic = &context.diagnostics()[0];
    assert_eq!(diagnostic.code, "W_PDF_GLYPH_MISSING");
}

#[test]
fn the_missing_glyph_warning_names_each_script_and_its_fix() {
    let mut fonts = Fonts::core().unwrap();
    let text = "\u{C548}\u{B155} \u{65E5}\u{672C} \u{30C6} \u{645}\u{631} \u{1D400} \u{928}";
    fonts.runs(text, Font::REGULAR, Direction::Ltr);
    let mut context = Context::pure();
    fonts.report(&mut context);
    let missing: Vec<_> = context
        .diagnostics()
        .iter()
        .filter(|d| d.code == "W_PDF_GLYPH_MISSING")
        .collect();
    let find = |name: &str| {
        missing
            .iter()
            .find(|d| d.message.contains(name))
            .unwrap_or_else(|| panic!("{name}: {missing:?}"))
    };
    let hangul = find("Korean (Hangul)");
    assert!(
        hangul
            .message
            .contains("2 distinct Korean (Hangul) characters (U+B155, U+C548)"),
        "{}",
        hangul.message
    );
    let help = hangul.help.as_deref().unwrap_or_default();
    assert!(help.contains("weavon setup --fonts cjk"), "{help}");
    assert!(
        help.contains("pdf-font") && help.contains("--pdf-engine=lualatex"),
        "{help}"
    );
    assert!(find("Japanese (kana)").message.contains("U+30C6"));
    assert!(find("(CJK)").message.contains("U+65E5"));
    let arabic = find("Arabic").help.as_deref().unwrap_or_default();
    assert!(arabic.contains("weavon setup --fonts arabic"), "{arabic}");
    let math = find("math symbol").help.as_deref().unwrap_or_default();
    assert!(math.contains("weavon setup --fonts math"), "{math}");
    let devanagari = find("Devanagari").help.as_deref().unwrap_or_default();
    assert!(
        !devanagari.contains("weavon setup") && devanagari.contains("pdf-font"),
        "{devanagari}"
    );
    assert_eq!(missing.len(), 6, "{missing:?}");
    // No complex-shaper warning when every Devanagari glyph is missing.
    assert!(
        !context
            .diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_SCRIPT_NEEDS_SHAPER"),
        "{:?}",
        context.diagnostics()
    );
}

#[test]
fn each_cjk_script_points_to_the_cjk_group() {
    for c in [
        '\u{3131}', '\u{318E}', '\u{AC00}', '\u{D7A3}', '\u{3042}', '\u{FF71}', '\u{4E2D}',
        '\u{3400}', '\u{FF0C}', '\u{FFE5}',
    ] {
        let script = Script::of(c);
        assert_eq!(script.pack_for(c), Some("cjk"), "U+{:04X}", u32::from(c));
    }
    assert_eq!(Script::of('\u{AC00}').name(), "Korean (Hangul)");
    assert_eq!(Script::of('A').pack_for('A'), None);
}

#[test]
fn uncovered_codepoints_inside_script_blocks_get_no_pack_hint() {
    // U+332C (SQUARE PAATU) is absent from all three CJK packs;
    // U+0609 is absent from Droid Naskh; U+27CA is absent from STIX Two Math.
    for c in ['\u{332C}', '\u{0609}', '\u{27CA}'] {
        let script = Script::of(c);
        assert_eq!(script.pack_for(c), None, "U+{:04X}", u32::from(c));
        let help = script.help_for(script.pack_for(c));
        assert!(
            !help.contains("weavon setup --fonts"),
            "U+{:04X}: {help}",
            u32::from(c)
        );
    }
    // Covered neighbors still get their exact pack hints.
    assert_eq!(Script::of('\u{0627}').pack_for('\u{0627}'), Some("arabic"));
    assert_eq!(Script::of('\u{222B}').pack_for('\u{222B}'), Some("math"));

    // End-to-end report with a mix of covered and uncovered code points in the same script.
    let mut fonts = Fonts::core().unwrap();
    fonts.runs(
        "\u{332C}\u{0609}\u{27CA}\u{4E2D}",
        Font::REGULAR,
        Direction::Ltr,
    );
    let mut context = Context::pure();
    fonts.report(&mut context);
    let warnings: Vec<_> = context
        .diagnostics()
        .iter()
        .filter(|d| d.code == "W_PDF_GLYPH_MISSING")
        .collect();
    for codepoint in ["U+332C", "U+0609", "U+27CA"] {
        let diag = warnings
            .iter()
            .find(|d| d.message.contains(codepoint))
            .unwrap_or_else(|| panic!("missing warning for {codepoint}: {warnings:?}"));
        let help = diag.help.as_deref().unwrap_or_default();
        assert!(
            !help.contains("weavon setup --fonts"),
            "{codepoint}: {help}"
        );
    }
    let covered_han = warnings
        .iter()
        .find(|d| d.message.contains("U+4E2D"))
        .unwrap();
    assert!(
        covered_han
            .help
            .as_deref()
            .unwrap_or_default()
            .contains("weavon setup --fonts cjk")
    );
}

#[test]
fn conjoining_jamo_get_no_font_pack_hint() {
    for c in ['\u{1100}', '\u{A960}', '\u{D7B0}', '\u{FFA1}', '\u{3164}'] {
        let script = Script::of(c);
        assert_eq!(
            script.name(),
            "Korean (Hangul Jamo)",
            "U+{:04X}",
            u32::from(c)
        );
        assert_eq!(script.pack_for(c), None);
        let help = script.help_for(script.pack_for(c));
        assert!(!help.contains("--fonts"), "{help}");
        assert!(
            help.contains("pdf-font") && help.contains("--pdf-engine=lualatex"),
            "{help}"
        );
    }
}

#[test]
fn symbols_next_to_cjk_blocks_are_not_cjk() {
    // Yijing Hexagram Symbols come between Extension A and the unified
    // ideographs.
    let han = "Chinese/Japanese (CJK)";
    let other = "other script or Unicode symbol";
    for (c, name) in [
        ('\u{4DC0}', other),
        ('\u{4DFF}', other),
        ('\u{4DBF}', han),
        ('\u{4E00}', han),
        ('\u{20000}', "rare CJK ideograph"),
    ] {
        assert_eq!(Script::of(c).name(), name);
    }
    // Kana Supplement and Extension B: the packs do not cover them.
    assert_eq!(Script::of('\u{1B001}').pack_for('\u{1B001}'), None);
    assert_eq!(Script::of('\u{20000}').pack_for('\u{20000}'), None);
}

#[test]
fn the_regular_weight_wins_over_light() {
    let light = FaceStyle {
        weight: 300,
        ..FaceStyle::REGULAR
    };
    let regular = FaceStyle::REGULAR;
    let rank = |index, style| (0usize, style_distance_regular(style), index);
    // `Songti.ttc` face 6 is Regular and face 3 is Light.
    assert!(rank(6, regular) < rank(3, light));
    assert!(rank(0, regular) < rank(1, regular));
}

#[test]
fn the_system_font_selection_skips_missing_files() {
    let mut host = weavon_core::PureHost::default();
    host.files
        .insert("/fonts/arimo.ttf".into(), arimo_regular().to_vec());
    let mut context = Context::new(Box::new(host)).with_compat(weavon_core::CompatMode::Native);
    let file = |path: &str| FontFile {
        path: path.into(),
        index: None,
        lang: Some(CjkLang::ChineseSimplified),
    };
    let chosen = choose_system_font(
        &mut context,
        &[file("/fonts/missing.ttf"), file("/fonts/arimo.ttf")],
        FontClass::Sans,
    )
    .expect("the loadable font");
    assert_eq!(chosen.0.path, "/fonts/arimo.ttf");
    assert_eq!(chosen.1.len(), 1);
    assert!(
        choose_system_font(&mut context, &[file("/fonts/missing.ttf")], FontClass::Sans).is_none(),
        "a missing candidate gives no system font"
    );
}

#[test]
fn the_document_language_puts_its_fonts_first() {
    let system = |path: &str| FontFile {
        path: path.into(),
        index: None,
        lang: Some(CjkLang::ChineseSimplified),
    };
    let names = |lang, system| -> Vec<String> {
        fallback_files(Some("/data"), lang, system)
            .into_iter()
            .map(|file| file.path)
            .collect()
    };
    let default = [
        "/data/fonts/Kosugi-Regular.ttf",
        "/data/fonts/ChocolateClassicalSans-Regular.ttf",
        "/data/fonts/NanumGothic-Regular.ttf",
        "/data/fonts/DroidNaskh-Regular.ttf",
        "/data/fonts/STIXTwoMath-Regular.otf",
    ];
    assert_eq!(names(None, Vec::new()), default);
    assert_eq!(
        names(Some(CjkLang::ChineseSimplified), Vec::new()),
        [
            "/data/fonts/ChocolateClassicalSans-Regular.ttf",
            "/data/fonts/Kosugi-Regular.ttf",
            "/data/fonts/NanumGothic-Regular.ttf",
            "/data/fonts/DroidNaskh-Regular.ttf",
            "/data/fonts/STIXTwoMath-Regular.otf",
        ]
    );
    assert_eq!(
        names(Some(CjkLang::ChineseTraditional), Vec::new()),
        [
            "/data/fonts/ChocolateClassicalSans-Regular.ttf",
            "/data/fonts/Kosugi-Regular.ttf",
            "/data/fonts/NanumGothic-Regular.ttf",
            "/data/fonts/DroidNaskh-Regular.ttf",
            "/data/fonts/STIXTwoMath-Regular.otf",
        ]
    );
    assert_eq!(
        names(Some(CjkLang::Japanese), Vec::new()),
        [
            "/data/fonts/Kosugi-Regular.ttf",
            "/data/fonts/ChocolateClassicalSans-Regular.ttf",
            "/data/fonts/NanumGothic-Regular.ttf",
            "/data/fonts/DroidNaskh-Regular.ttf",
            "/data/fonts/STIXTwoMath-Regular.otf",
        ]
    );
    assert_eq!(
        names(Some(CjkLang::Korean), Vec::new()),
        [
            "/data/fonts/NanumGothic-Regular.ttf",
            "/data/fonts/ChocolateClassicalSans-Regular.ttf",
            "/data/fonts/Kosugi-Regular.ttf",
            "/data/fonts/DroidNaskh-Regular.ttf",
            "/data/fonts/STIXTwoMath-Regular.otf",
        ]
    );
    // A system font comes after the pack of its language and before the
    // packs of the other languages.
    assert_eq!(
        names(
            Some(CjkLang::ChineseSimplified),
            vec![system("/sys/zh.ttc")]
        ),
        [
            "/data/fonts/ChocolateClassicalSans-Regular.ttf",
            "/sys/zh.ttc",
            "/data/fonts/Kosugi-Regular.ttf",
            "/data/fonts/NanumGothic-Regular.ttf",
            "/data/fonts/DroidNaskh-Regular.ttf",
            "/data/fonts/STIXTwoMath-Regular.otf",
        ]
    );
    // Without a data folder the system font is the only fallback.
    assert_eq!(
        fallback_files(
            None,
            Some(CjkLang::ChineseSimplified),
            vec![system("/sys/zh.ttc")]
        ),
        vec![system("/sys/zh.ttc")]
    );
    // The sandbox path list stays complete and independent of language.
    assert_eq!(font_pack_paths("/data").len(), font_packs().len());
    assert!(
        font_pack_paths("/data")
            .contains(&"/data/fonts/ChocolateClassicalSans-Regular.ttf".to_owned())
    );
}

#[test]
fn the_language_tag_and_the_text_select_the_document_language() {
    let doc = |text: &str| Pandoc {
        meta: weavon_ast::Meta::default(),
        blocks: vec![Block::Para(vec![Inline::Str(text.into())])],
    };
    assert_eq!(
        document_cjk_lang(&doc("这是一篇中文文档。"), "en"),
        Some(CjkLang::ChineseSimplified)
    );
    assert_eq!(
        document_cjk_lang(&doc("これは日本語の文書です。"), "en"),
        Some(CjkLang::Japanese)
    );
    assert_eq!(
        document_cjk_lang(&doc("한국어 문서입니다."), "en"),
        Some(CjkLang::Korean)
    );
    // The language tag wins over the text.
    assert_eq!(
        document_cjk_lang(&doc("日本語の文書"), "zh-Hans"),
        Some(CjkLang::ChineseSimplified)
    );
    assert_eq!(
        document_cjk_lang(&doc("漢字"), "zh-TW"),
        Some(CjkLang::ChineseTraditional)
    );
    assert_eq!(
        document_cjk_lang(&doc("漢字"), "zh-Hant-HK"),
        Some(CjkLang::ChineseTraditional)
    );
    // Katakana alone is not enough: Chinese text often quotes Japanese.
    assert_eq!(
        document_cjk_lang(&doc("中文 テスト"), "en"),
        Some(CjkLang::ChineseSimplified)
    );
    assert_eq!(document_cjk_lang(&doc("plain text"), "en"), None);
}

#[test]
fn code_blocks_count_for_the_document_language() {
    let doc = Pandoc {
        meta: weavon_ast::Meta::default(),
        blocks: vec![Block::CodeBlock(Box::new((
            weavon_ast::Attr::default(),
            "# 中文注释\nprint('你好')".into(),
        )))],
    };
    assert_eq!(
        document_cjk_lang(&doc, "en"),
        Some(CjkLang::ChineseSimplified)
    );
}

#[test]
fn the_warning_counts_distinct_characters() {
    let mut fonts = Fonts::core().unwrap();
    // Two standalone leading Jamo that do not compose into a Hangul syllable.
    fonts.runs(
        "\u{1100}\u{1100}\u{1102} \u{4DC0}",
        Font::REGULAR,
        Direction::Ltr,
    );
    let mut context = Context::pure();
    fonts.report(&mut context);
    let messages: Vec<&str> = context
        .diagnostics()
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        messages
            .iter()
            .any(|m| m.contains("2 distinct Korean (Hangul Jamo) characters (U+1100, U+1102)")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m.contains("1 distinct other script or Unicode symbol character (U+4DC0)")),
        "{messages:?}"
    );
}

#[test]
fn font_pack_paths_order_cjk_by_lang() {
    assert_eq!(CjkLang::from_tag("zh-CN"), Some(CjkLang::ChineseSimplified));
    assert_eq!(
        CjkLang::from_tag("zh-Hans"),
        Some(CjkLang::ChineseSimplified)
    );
    assert_eq!(CjkLang::from_tag("zh"), Some(CjkLang::ChineseSimplified));
    assert_eq!(
        CjkLang::from_tag("zh-TW"),
        Some(CjkLang::ChineseTraditional)
    );
    assert_eq!(
        CjkLang::from_tag("zh-Hant"),
        Some(CjkLang::ChineseTraditional)
    );
    assert_eq!(
        CjkLang::from_tag("zh-HK"),
        Some(CjkLang::ChineseTraditional)
    );
    assert_eq!(
        CjkLang::from_tag("zh-MO"),
        Some(CjkLang::ChineseTraditional)
    );
    assert_eq!(CjkLang::from_tag("ja-JP"), Some(CjkLang::Japanese));
    assert_eq!(CjkLang::from_tag("ko_KR"), Some(CjkLang::Korean));
    assert_eq!(CjkLang::from_tag("en-US"), None);

    let zh = font_pack_paths_for_lang("/data", Some(CjkLang::ChineseSimplified));
    assert!(
        zh[0].ends_with("ChocolateClassicalSans-Regular.ttf"),
        "{zh:?}"
    );
    assert!(zh[1].ends_with("Kosugi-Regular.ttf"), "{zh:?}");

    let ko = font_pack_paths_for_lang("/data", Some(CjkLang::Korean));
    assert!(ko[0].ends_with("NanumGothic-Regular.ttf"), "{ko:?}");

    let ja = font_pack_paths_for_lang("/data", Some(CjkLang::Japanese));
    assert!(ja[0].ends_with("Kosugi-Regular.ttf"), "{ja:?}");
}

#[test]
fn script_names_cover_common_scripts() {
    assert_eq!(Script::of('\u{1EBF}').name(), "Vietnamese");
    assert_eq!(Script::of('\u{0915}').name(), "Devanagari");
    assert_eq!(Script::of('\u{0995}').name(), "Bengali");
    assert_eq!(Script::of('\u{0B95}').name(), "Tamil");
    assert_eq!(Script::of('\u{0E01}').name(), "Thai");
    assert_eq!(Script::of('\u{1780}').name(), "Khmer");
    assert_eq!(Script::of('\u{1000}').name(), "Myanmar");
    assert_eq!(Script::of('\u{10D0}').name(), "Georgian");
    assert_eq!(Script::of('\u{0531}').name(), "Armenian");
    assert_eq!(Script::of('\u{1200}').name(), "Ethiopic");
    assert_eq!(Script::of('\u{0F40}').name(), "Tibetan");
}

#[test]
fn bundled_core_fonts_cover_vietnamese_romanian_combining_and_polytonic_greek() {
    let mut fonts = Fonts::core().unwrap();
    // All 90 Vietnamese precomposed letters (U+1EA0..=U+1EF9), horn letters,
    // Romanian comma-below letters, dong sign, combining marks, and polytonic Greek.
    let mut sample = String::from("Tiếng Việt Đà Nẵng Ơ ơ Ư ư ₫ Ș ș Ț ț ");
    for cp in 0x1EA0u32..=0x1EF9 {
        if let Some(c) = char::from_u32(cp) {
            sample.push(c);
        }
    }
    sample.push_str(" e\u{0301} a\u{0308} Ἀρχὴ σοφίας φόβος");
    fonts.runs(&sample, Font::REGULAR, Direction::Ltr);
    let mut context = Context::pure();
    fonts.report(&mut context);
    assert!(
        context.diagnostics().is_empty(),
        "expected zero missing-glyph warnings, got: {:?}",
        context.diagnostics()
    );
}

#[test]
fn zh_lang_loads_chinese_pack_before_japanese_pack() {
    let make_ctx = || {
        let mut host = weavon_core::PureHost::default();
        host.files.insert(
            "/data/fonts/Kosugi-Regular.ttf".into(),
            cousine_regular().to_vec(),
        );
        host.files.insert(
            "/data/fonts/ChocolateClassicalSans-Regular.ttf".into(),
            arimo_bold().to_vec(),
        );
        let mut ctx = Context::new(Box::new(host)).with_compat(weavon_core::CompatMode::Native);
        ctx.state.user_data_dir = Some("/data".into());
        ctx
    };
    let mut zh_ctx = make_ctx();
    let zh_fonts = Fonts::load(&mut zh_ctx, &[], Some(CjkLang::ChineseSimplified)).unwrap();
    // faces[0..3] are core; faces[3] is the first loaded pack.
    assert_eq!(
        zh_fonts.faces[3].data.postscript_name(),
        Some("Arimo-Bold"),
        "zh-CN must load chinese pack before japanese pack"
    );

    let mut ja_ctx = make_ctx();
    let ja_fonts = Fonts::load(&mut ja_ctx, &[], Some(CjkLang::Japanese)).unwrap();
    assert_eq!(
        ja_fonts.faces[3].data.postscript_name(),
        Some("Cousine-Regular"),
        "ja must load japanese pack before chinese pack"
    );
}

#[test]
fn css_family_faces_stay_within_the_byte_budget() {
    static SERIF: &[u8] =
        include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-serif.otf");
    let dir = if cfg!(target_os = "macos") {
        "/Library/Fonts"
    } else if cfg!(target_os = "windows") {
        "C:/Windows/Fonts"
    } else {
        "/usr/share/fonts"
    };
    let loaded = |max_bytes: usize| {
        let mut host = weavon_core::PureHost::default();
        if cfg!(target_os = "windows") {
            host.environment
                .insert("WINDIR".into(), "C:/Windows".into());
        }
        host.files.insert(
            format!("{dir}/WeavonTestSerif-Regular.otf").into(),
            SERIF.to_vec(),
        );
        let mut ctx = Context::new(Box::new(host)).with_compat(weavon_core::CompatMode::Native);
        let mut extras = Vec::new();
        let names = ["WeavonTestSerif Regular".to_owned()];
        add_css_family_faces(&mut ctx, &names, &mut extras, max_bytes);
        extras.len()
    };
    assert_eq!(loaded(SERIF.len()), 1, "the file fits the budget");
    assert_eq!(
        loaded(SERIF.len() - 1),
        0,
        "the file is larger than the budget"
    );
}

#[test]
fn system_font_lookup_matches_opentype_name_table_when_filename_differs() {
    // Place Cousine under an unrelated filename in a platform font directory
    // and verify `resolve_system_font_family` finds it via its `name` table.
    let dir = if cfg!(target_os = "macos") {
        "/Library/Fonts"
    } else if cfg!(target_os = "windows") {
        "C:/Windows/Fonts"
    } else {
        "/usr/share/fonts"
    };
    let path = format!("{dir}/OpaqueAliasFont.ttf");
    let mut host = weavon_core::PureHost::default();
    if cfg!(target_os = "windows") {
        host.environment
            .insert("WINDIR".into(), "C:/Windows".into());
    }
    host.files
        .insert(path.clone().into(), cousine_regular().to_vec());
    let mut ctx = Context::new(Box::new(host)).with_compat(weavon_core::CompatMode::Native);
    let found = resolve_system_font_family(&mut ctx, "Cousine");
    assert_eq!(
        found,
        Some(FontFile {
            path,
            index: None,
            lang: None
        })
    );
}
