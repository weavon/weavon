use super::*;

/// Joins single fonts into a font collection (`ttcf`) with the major
/// version `major`. The table offsets of each font change to offsets from
/// the start of the collection file, as the format requires.
fn font_collection(major: u16, fonts: &[&[u8]]) -> Vec<u8> {
    let be32 = |bytes: &[u8], pos: usize| {
        u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
    };
    let mut header = b"ttcf".to_vec();
    header.extend(major.to_be_bytes());
    header.extend(0u16.to_be_bytes());
    header.extend(u32::try_from(fonts.len()).unwrap().to_be_bytes());
    let mut base = 12 + 4 * fonts.len() + if major == 2 { 12 } else { 0 };
    let mut body = Vec::new();
    for font in fonts {
        header.extend(u32::try_from(base).unwrap().to_be_bytes());
        let mut copy = font.to_vec();
        let tables = usize::from(u16::from_be_bytes([copy[4], copy[5]]));
        for i in 0..tables {
            let pos = 12 + 16 * i + 8;
            let moved = be32(&copy, pos) + u32::try_from(base).unwrap();
            copy[pos..pos + 4].copy_from_slice(&moved.to_be_bytes());
        }
        base += copy.len();
        body.extend(copy);
    }
    if major == 2 {
        header.extend([0u8; 12]);
    }
    header.extend(body);
    header
}

#[test]
fn a_font_collection_main_font_gives_its_regular_and_bold_faces() {
    use weavon_data::fonts::{arimo_bold, cousine_regular};
    for major in [1, 2] {
        // Cousine (weight 400) and Arimo Bold (weight 700) in one file.
        let ttc = font_collection(major, &[cousine_regular(), arimo_bold()]);
        let mut context = context_with_files(&[("/fonts/pair.ttc", ttc)]);
        let pdf = write_embedded_pdf(
            &doc(
                &[("mainfont", meta_text("/fonts/pair.ttc"))],
                vec![Block::Para(vec![
                    Inline::Str("Plain".into()),
                    Inline::Space,
                    Inline::Strong(vec![Inline::Str("Heavy".into())]),
                ])],
            ),
            &EmbeddedPdfOptions::default(),
            &mut context,
        )
        .unwrap();
        check_structure(&pdf);
        assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
        let file = String::from_utf8_lossy(&pdf);
        // Regular text uses the regular face, bold text the real bold face
        // of the collection, without synthetic bold.
        assert!(file.contains("+Cousine-Regular /"), "regular face");
        assert!(file.contains("+Arimo-Bold /"), "bold face");
        assert!(!file.contains("Cousine-Regular-Bold"), "no synthetic bold");
        assert_eq!(file.matches("/FontFile2 ").count(), 2);
        let words = extracted_text(&pdf);
        assert!(
            words.contains("Plain") && words.contains("Heavy"),
            "{words}"
        );
    }
}

#[test]
fn a_face_index_selects_one_face_of_a_collection() {
    use weavon_data::fonts::{arimo_bold, cousine_regular};
    let ttc = font_collection(2, &[cousine_regular(), arimo_bold()]);
    let mut context = context_with_files(&[("/fonts/pair.ttc", ttc)]);
    let pdf = write_embedded_pdf(
        &doc(
            &[("mainfont", meta_text("/fonts/pair.ttc#1"))],
            vec![para("Indexed face")],
        ),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let file = String::from_utf8_lossy(&pdf);
    assert!(file.contains("+Arimo-Bold /"));
    assert!(!file.contains("+Cousine-Regular"));
    assert_eq!(extracted_text(&pdf), "Indexed face");

    // An index that the collection does not have gives a warning.
    let ttc = font_collection(1, &[cousine_regular(), arimo_bold()]);
    let mut context = context_with_files(&[("/fonts/pair.ttc", ttc)]);
    write_embedded_pdf(
        &doc(
            &[("mainfont", meta_text("/fonts/pair.ttc#7"))],
            vec![para("Text")],
        ),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    assert_eq!(codes(&context), ["W_PDF_FONT_UNAVAILABLE"]);
    assert!(
        context.diagnostics()[0]
            .message
            .contains("face index 7 is out of range: the file has 2 faces"),
        "{}",
        context.diagnostics()[0].message
    );
}

#[test]
fn a_damaged_font_collection_warns_and_uses_the_core_fonts() {
    let mut damaged = font_collection(1, &[weavon_data::fonts::cousine_regular()]);
    damaged.truncate(14);
    let mut context = context_with_files(&[("/fonts/bad.ttc", damaged)]);
    let pdf = write_embedded_pdf(
        &doc(
            &[("pdf-font", meta_text("/fonts/bad.ttc"))],
            vec![para("Text")],
        ),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    check_structure(&pdf);
    assert_eq!(codes(&context), ["W_PDF_FONT_UNAVAILABLE"]);
    assert!(
        context.diagnostics()[0]
            .message
            .contains("font collection is not valid: the header is truncated")
    );
    assert!(String::from_utf8_lossy(&pdf).contains("+Arimo-Regular"));
}

#[test]
fn a_cjk_system_font_embeds_as_a_small_cff_subset() {
    // The CID-keyed CFF system fonts, where they are on disk: Hiragino on
    // macOS, Noto Sans CJK on Linux.
    let paths = [
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    ];
    let mut found = 0;
    for path in paths {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        found += 1;
        let text_in = "中文 日本語";
        let (pdf, context) = pdf_with_font("CJKmainfont", &bytes, text_in);
        check_cff_subset_pdf(&pdf, &context, text_in);
        eprintln!("{path}: {} bytes", pdf.len());
    }
    if found == 0 {
        eprintln!("skipped: no CJK CFF system font on this system");
    }
}

#[test]
fn a_css_font_family_selects_the_face_of_that_family() {
    use weavon_data::fonts::{arimo_bold, cousine_regular};
    // The main font is Cousine and the fallback is Arimo Bold, so a
    // `font-family: Arimo` run must take the Arimo face, not the main face.
    let ttc = font_collection(2, &[cousine_regular(), arimo_bold()]);
    let css = "span.family { font-family: \"Arimo\"; } h1 { font-family: Arimo; }";
    let mut context = context_with_files(&[("/fonts/pair.ttc", ttc)]);
    let pdf = write_embedded_pdf(
        &doc(
            &[
                ("mainfont", meta_text("/fonts/pair.ttc")),
                ("pdf-font", meta_text("/fonts/pair.ttc#1")),
                ("pdf-css", meta_text(css)),
            ],
            vec![
                header(1, "title", "Arimo heading"),
                Block::Para(vec![
                    Inline::Span(
                        (
                            Attr::new("", vec!["family".into()], vec![]),
                            words("Arimo run"),
                        )
                            .into(),
                    ),
                    Inline::Space,
                    Inline::Str("Main run".into()),
                ]),
            ],
        ),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let file = String::from_utf8_lossy(&pdf);
    assert!(file.contains("+Arimo-Bold /"), "the Arimo face");
    let words = extracted_text(&pdf);
    assert!(
        words.contains("Arimo heading")
            && words.contains("Arimo run")
            && words.contains("Main run"),
        "{words}"
    );
}

static TEST_SERIF: &[u8] =
    include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-serif.otf");

/// Returns a native context whose host has `files` in the platform font
/// folder, so the system font index finds them.
fn context_with_system_fonts(
    files: &[(&str, &[u8])],
    sandboxed: bool,
    environment: &[(&str, &str)],
) -> Context {
    let dir = if cfg!(target_os = "windows") {
        "C:/Windows/Fonts"
    } else if cfg!(target_os = "macos") {
        "/Library/Fonts"
    } else {
        "/usr/share/fonts"
    };
    let mut host = PureHost {
        sandboxed,
        ..PureHost::default()
    };
    if cfg!(target_os = "windows") {
        host.environment
            .insert("WINDIR".into(), "C:/Windows".into());
    }
    for (name, value) in environment {
        host.environment.insert((*name).into(), (*value).into());
    }
    for (name, bytes) in files {
        host.files
            .insert(format!("{dir}/{name}").into(), (*bytes).to_vec());
    }
    let mut context = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    context.set_source_date_epoch(Some(1_700_000_000));
    context
}

#[test]
fn a_body_font_family_loads_an_installed_system_font() {
    let mut context =
        context_with_system_fonts(&[("WeavonTestSerif-Regular.otf", TEST_SERIF)], false, &[]);
    let css = "body { font-family: \"WeavonTestSerif Regular\", sans-serif; }";
    let pdf = write_embedded_pdf(
        &doc(
            &[("pdf-css", meta_text(css))],
            vec![para("Installed family")],
        ),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let file = String::from_utf8_lossy(&pdf);
    assert!(
        file.contains("+WeavonTestSerif-Regular"),
        "the installed face"
    );
    assert_eq!(extracted_text(&pdf), "Installed family");
}

#[test]
fn an_inline_style_font_family_loads_an_installed_system_font() {
    let mut context =
        context_with_system_fonts(&[("WeavonTestSerif-Regular.otf", TEST_SERIF)], false, &[]);
    let span = Inline::raw_inline(
        Format::new("html"),
        "<span style=\"font-family: WeavonTestSerif Regular\">Inline family</span>".into(),
    );
    let pdf = write_embedded_pdf(
        &doc(&[], vec![Block::Para(vec![span])]),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let file = String::from_utf8_lossy(&pdf);
    assert!(
        file.contains("+WeavonTestSerif-Regular"),
        "the installed face"
    );
    assert_eq!(extracted_text(&pdf), "Inline family");
}

#[test]
fn a_sandboxed_conversion_resolves_no_installed_system_font() {
    let mut context =
        context_with_system_fonts(&[("WeavonTestSerif-Regular.otf", TEST_SERIF)], true, &[]);
    let css = "body { font-family: \"WeavonTestSerif Regular\"; }";
    let pdf = write_embedded_pdf(
        &doc(&[("pdf-css", meta_text(css))], vec![para("Bundled family")]),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let file = String::from_utf8_lossy(&pdf);
    assert!(!file.contains("WeavonTestSerif"));
    assert_eq!(extracted_text(&pdf), "Bundled family");
}

#[test]
fn the_environment_can_disable_font_family_resolution() {
    let mut context = context_with_system_fonts(
        &[("WeavonTestSerif-Regular.otf", TEST_SERIF)],
        false,
        &[("WEAVON_NO_SYSTEM_FONTS", "1")],
    );
    let css = "body { font-family: \"WeavonTestSerif Regular\"; }";
    let pdf = write_embedded_pdf(
        &doc(&[("pdf-css", meta_text(css))], vec![para("Bundled family")]),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let file = String::from_utf8_lossy(&pdf);
    assert!(!file.contains("WeavonTestSerif"));
}
