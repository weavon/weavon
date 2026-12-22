//! Tests of math symbols, OpenType MATH layout, color glyphs, embedding
//! rights and vertical text.

use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use weavon_ast::MathType;

/// Returns the text that Poppler `pdftotext` gives, or `None` when that
/// program is not installed.
fn poppler_text(pdf: &[u8]) -> Option<String> {
    let run = |args: &[&std::ffi::OsStr]| {
        std::process::Command::new("pdftotext")
            .args(args)
            .output()
            .ok()
    };
    let banner = run(&["-v".as_ref()])?;
    if !String::from_utf8_lossy(&banner.stderr).contains("poppler") {
        return None;
    }
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let name = format!("weavon-poppler-{}-{call}.pdf", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, pdf).unwrap();
    let out = run(&["-raw".as_ref(), path.as_os_str(), "-".as_ref()]);
    std::fs::remove_file(&path).unwrap();
    let out = out?;
    assert!(out.status.success(), "{out:?}");
    Some(String::from_utf8(out.stdout).unwrap())
}

fn formula_doc(tex: &str) -> Pandoc {
    doc(
        &[],
        vec![Block::Para(vec![math(MathType::InlineMath, tex)])],
    )
}

#[test]
fn a_reader_extracts_each_math_symbol_that_paths_draw() {
    let cases = [
        (r"\nabla f = 0", "∇f=0"),
        (r"x \in \emptyset", "x∈∅"),
        (r"\forall x \exists y", "∀x∃y"),
        (r"\langle a \rangle", "⟨a⟩"),
        (r"p \Rightarrow q", "p⇒q"),
    ];
    for (tex, expected) in cases {
        let pdf = render(&formula_doc(tex));
        let squeeze = |text: String| text.split_whitespace().collect::<String>();
        assert_eq!(squeeze(extracted_text(&pdf)), expected, "weavon, {tex}");
        if let Some(text) = poppler_text(&pdf) {
            let with_page_number = format!("{expected}1");
            assert_eq!(squeeze(text), with_page_number, "poppler, {tex}");
        }
    }
}

#[path = "../../../weavon-typeset/src/math/fixture.rs"]
mod math_fixture;

/// Writes display formulas with the font `font` as `pdf-font`.
fn formulas_with_font(font: Vec<u8>, formulas: &[&str]) -> (Vec<u8>, Context) {
    let mut context = context_with_files(&[("/fonts/math", font)]);
    let blocks = formulas
        .iter()
        .map(|tex| Block::Para(vec![math(MathType::DisplayMath, tex)]))
        .collect();
    let pdf = write_embedded_pdf(
        &doc(&[("pdf-font", meta_text("/fonts/math"))], blocks),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    (pdf, context)
}

/// Checks the structure, the diagnostics and the two compliance profiles.
fn check_formulas(pdf: &[u8], context: &Context) {
    check_structure(pdf);
    assert_eq!(codes(context), Vec::<String>::new());
    for standard in [
        weavon_pdf::ComplianceStandard::PdfA2u,
        weavon_pdf::ComplianceStandard::PdfUa1,
    ] {
        let report = weavon_pdf::check_pdf_compliance(pdf, standard);
        assert!(report.passed, "{}", report.format_human());
    }
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

#[test]
fn embedded_math_of_a_math_table_extracts_each_symbol_one_time() {
    let rows = ["a"; 12].join(r"\\");
    let tall = format!(r"\left(\begin{{matrix}}{rows}\end{{matrix}}\right.");
    let (pdf, context) = formulas_with_font(
        math_fixture::math_font(),
        &[
            r"\nabla f = 0",
            r"\sum_{i=1}^n x_i",
            r"\frac{a}{b} + \sqrt{c}",
            &tall,
        ],
    );
    check_formulas(&pdf, &context);
    let text = extracted_text(&pdf);
    for (symbol, count) in [('∇', 1), ('∑', 1), ('√', 1), ('=', 2), ('(', 1), ('a', 13)] {
        assert_eq!(text.matches(symbol).count(), count, "{symbol} in {text}");
    }
    if let Some(text) = poppler_text(&pdf) {
        assert!(squeezed(&text).starts_with("∇f=0"), "{text}");
        for (symbol, count) in [('∑', 1), ('√', 1), ('(', 1), ('a', 13)] {
            assert_eq!(text.matches(symbol).count(), count, "{symbol} in {text}");
        }
    }
}

/// An installed OpenType math font with CFF outlines, or `None`.
fn installed_math_font() -> Option<Vec<u8>> {
    [
        "/System/Library/Fonts/Supplemental/STIXTwoMath.otf",
        "/usr/share/fonts/opentype/stix-two/STIXTwoMath-Regular.otf",
        "/usr/share/texmf/fonts/opentype/public/lm-math/latinmodern-math.otf",
    ]
    .iter()
    .find_map(|path| std::fs::read(path).ok())
}

#[test]
fn embedded_math_of_an_installed_font_extracts_plain_letters() {
    let Some(font) = installed_math_font() else {
        return;
    };
    let (pdf, context) = formulas_with_font(
        font,
        &[
            r"\nabla f = 0",
            r"\int_0^1 \left(\frac{x}{y}\right) dx",
            r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
            r"\hat{x} + \mathbb{R} + \mathbf{A}",
        ],
    );
    check_formulas(&pdf, &context);
    let text = poppler_text(&pdf).unwrap_or_else(|| extracted_text(&pdf));
    let text = squeezed(&text);
    assert!(text.starts_with("∇f=0"), "{text}");
    for part in ["∫", "dx", "ℝ", "A"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

use math_fixture::{tables, with_table};
use weavon_data::fonts::arimo_regular;
use weavon_font::{Face, FontLimits};

/// Writes one paragraph with `font` as the main font.
fn text_with_font(font: Vec<u8>, text: &str) -> (Vec<u8>, Context) {
    let mut context = context_with_files(&[("/fonts/main", font)]);
    let meta = [("mainfont", meta_text("/fonts/main"))];
    let pdf = write_embedded_pdf(
        &doc(&meta, vec![para(text)]),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    (pdf, context)
}

/// Checks the text that Weavon and Poppler extract, without the page number.
fn check_text(pdf: &[u8], expected: &str) {
    assert_eq!(extracted_text(pdf), expected);
    if let Some(text) = poppler_text(pdf) {
        assert_eq!(text.lines().next(), Some(expected));
    }
}

mod emoji_and_cid_charset {
    use super::*;

    fn u16s(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    fn u32s(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    /// The glyph of a character in Arimo Regular.
    fn arimo_glyph(c: char) -> u16 {
        let face = Face::parse(arimo_regular(), &FontLimits::default()).unwrap();
        face.glyph(c).unwrap().0
    }

    /// Arimo Regular with the colors red, half transparent green and transparent
    /// blue, and the `COLR` table.
    fn color_font(colr: &[u8]) -> Vec<u8> {
        let mut palettes = u16s(&[0, 3, 1, 3]);
        palettes.extend(u32s(&[14]));
        palettes.extend(u16s(&[0]));
        palettes.extend([0, 0, 255, 255, 0, 255, 0, 128, 255, 0, 0, 0]);
        with_table(
            &with_table(arimo_regular(), *b"CPAL", &palettes),
            *b"COLR",
            colr,
        )
    }

    /// `A` as a red `B` below a `C` in the color of the text.
    fn layered_font() -> Vec<u8> {
        let [a, b, c] = ['A', 'B', 'C'].map(arimo_glyph);
        let mut colr = u16s(&[0, 1]);
        colr.extend(u32s(&[14, 20]));
        colr.extend(u16s(&[2, a, 0, 2, b, 0, c, 0xFFFF]));
        color_font(&colr)
    }

    /// `A` as the shape of `B` with a gradient to a transparent color, mixed with
    /// a red `C` by the composite mode `mode`.
    fn painted_font(mode: u8) -> Vec<u8> {
        let u24 = |value: u8| [0, 0, value];
        let glyph = |child: Vec<u8>, c: char| {
            let mut paint = vec![10];
            paint.extend(u24(6));
            paint.extend(arimo_glyph(c).to_be_bytes());
            paint.extend(child);
            paint
        };
        let mut gradient = vec![4];
        gradient.extend(u24(16));
        gradient.extend(u16s(&[0, 0, 1400, 0, 0, 1400]));
        gradient.push(0);
        gradient.extend(u16s(&[2, 0, 0, 0x4000, 0x4000, 2, 0x4000]));
        let solid = [&[2][..], &u16s(&[0, 0x4000])].concat();
        let (source, backdrop) = (glyph(gradient, 'B'), glyph(solid, 'C'));
        let mut paint = vec![32];
        paint.extend(u24(8));
        paint.push(mode);
        paint.extend(u24(8 + u8::try_from(source.len()).unwrap()));
        paint.extend(source);
        paint.extend(backdrop);

        let mut colr = u16s(&[1, 0]);
        colr.extend(u32s(&[0, 0]));
        colr.extend(u16s(&[0]));
        colr.extend(u32s(&[34, 0, 0, 0, 0, 1]));
        colr.extend(arimo_glyph('A').to_be_bytes());
        colr.extend(u32s(&[10]));
        colr.extend(paint);
        color_font(&colr)
    }

    /// A font with a PNG image for `A` and without outlines.
    fn image_font() -> Vec<u8> {
        let glyphs = Face::parse(arimo_regular(), &FontLimits::default())
            .unwrap()
            .num_glyphs();
        let image = png_rows(1, 6, &[vec![10, 20, 30, 128]], 0);
        let first = 4 + 4 * (u32::from(glyphs) + 1);
        let end = first + 8 + u32::try_from(image.len()).unwrap();
        let mut sbix = u16s(&[1, 1]);
        sbix.extend(u32s(&[1, 12]));
        sbix.extend(u16s(&[128, 72]));
        for glyph in 0..=glyphs {
            let after = glyph > arimo_glyph('A');
            sbix.extend(if after { end } else { first }.to_be_bytes());
        }
        sbix.extend(u16s(&[0, 0]));
        sbix.extend(b"png ");
        sbix.extend(image);
        let mut font = with_table(arimo_regular(), *b"sbix", &sbix);
        let glyf = tables(&font)
            .iter()
            .position(|(tag, _)| tag == b"glyf")
            .unwrap();
        let entry = 12 + 16 * glyf;
        font[entry..entry + 4].copy_from_slice(b"none");
        font
    }

    /// Returns the content of the glyphs of the `Type3` fonts.
    fn picture_programs(pdf: &[u8]) -> Vec<String> {
        let mut programs = Vec::new();
        for stream in raw_streams(pdf) {
            if stream.dict.contains("/FlateDecode") && !stream.dict.contains("/Subtype") {
                let content = inflate(&pdf[stream.data]);
                let content = String::from_utf8_lossy(&content).into_owned();
                if content.contains(" 0 d0\n") {
                    programs.push(content);
                }
            }
        }
        programs
    }

    #[test]
    fn a_glyph_with_color_layers_is_a_picture_with_text() {
        let (pdf, context) = text_with_font(layered_font(), "AN A");
        check_formulas(&pdf, &context);
        check_text(&pdf, "AN A");
        let programs = picture_programs(&pdf);
        let [program] = programs.as_slice() else {
            panic!("one picture, not {programs:?}");
        };
        // The red layer sets its color, and the text layer keeps the text color.
        assert_eq!(program.matches(" rg ").count(), 1, "{program}");
        assert!(program.contains("q 1 0 0 rg "), "{program}");
        assert!(program.trim_end().ends_with(" f"), "{program}");
    }

    #[test]
    fn a_color_glyph_keeps_its_gradient_its_transparency_and_its_blend_mode() {
        let file = |mode: u8| {
            let (pdf, context) = text_with_font(painted_font(mode), "A");
            check_formulas(&pdf, &context);
            check_text(&pdf, "A");
            String::from_utf8_lossy(&pdf).into_owned()
        };
        let soft_light = file(20);
        for part in [
            "/BM /SoftLight",
            "/S /Luminosity",
            "/ShadingType 2 /ColorSpace /DeviceRGB",
            "/ShadingType 2 /ColorSpace /DeviceGray",
        ] {
            assert!(soft_light.contains(part), "{part}");
        }
        // `SourceIn` has the shape of the backdrop, and `SourceOut` the rest.
        let inside = file(5);
        assert!(inside.contains("/S /Alpha") && !inside.contains("/TR"));
        assert!(file(7).contains("/TR << /FunctionType 2"));
    }

    #[test]
    fn a_font_of_images_shows_its_images_and_no_other_character() {
        let (pdf, context) = text_with_font(image_font(), "AN A");
        check_formulas(&pdf, &context);
        check_text(&pdf, "AN A");
        let file = String::from_utf8_lossy(&pdf);
        assert!(file.contains("/Subtype /Image /Width 1 /Height 1"));
        assert!(file.contains("/SMask"), "the image is half transparent");
        let images = |program: &String| program.contains(" cm /X0 Do");
        let programs = picture_programs(&pdf);
        // The space of the font is a picture without content.
        assert_eq!(programs.iter().filter(|p| images(p)).count(), 1);
        assert_eq!(programs.len(), 2, "{programs:?}");
    }

    #[test]
    fn a_cid_font_with_a_damaged_charset_shows_each_character() {
        const CJK: &[u8] =
            include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-cjk.otf");
        let mut font = CJK.to_vec();
        // The first CIDs of the charset. Two glyphs then have the same CID.
        let charset = [0, 1, 0, 13, 0, 15, 0, 18];
        let at = find(&font, &charset, 0).unwrap();
        font[at + 5] = 13;
        let face = Face::parse(&font, &FontLimits::default()).unwrap();
        assert!(face.is_cid_keyed_cff() && face.cid_map().is_none());
        let (pdf, context) = text_with_font(font, "\u{65E5}\u{672C}\u{6F22}\u{5B57}");
        check_formulas(&pdf, &context);
        check_text(&pdf, "\u{65E5}\u{672C}\u{6F22}\u{5B57}");
    }
}

/// Copies a font and sets `fsType`.
fn with_rights(font: &[u8], fs_type: u16) -> Vec<u8> {
    let mut font = font.to_vec();
    let at = tables(&font)
        .into_iter()
        .find(|(tag, _)| tag == b"OS/2")
        .unwrap()
        .1
        .start;
    font[at + 8..at + 10].copy_from_slice(&fs_type.to_be_bytes());
    font
}

const SERIF: &[u8] = include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-serif.otf");

#[test]
fn a_font_that_forbids_embedding_becomes_outlines_with_text() {
    let words = "Hamburgefonts and a line";
    let (embedded, _) = text_with_font(SERIF.to_vec(), words);
    assert!(String::from_utf8_lossy(&embedded).contains("WeavonTestSerif"));
    for fs_type in [0x0002, 0x0200] {
        let (pdf, context) = text_with_font(with_rights(SERIF, fs_type), words);
        assert_eq!(codes(&context), ["W_PDF_FONT_OUTLINED"]);
        check_structure(&pdf);
        let file = text(&pdf);
        assert!(!file.contains("WeavonTestSerif"), "no font data");
        check_text(&pdf, words);
        for standard in [
            weavon_pdf::ComplianceStandard::PdfA2u,
            weavon_pdf::ComplianceStandard::PdfUa1,
        ] {
            let report = weavon_pdf::check_pdf_compliance(&pdf, standard);
            assert!(report.passed, "{}", report.format_human());
        }
    }
}

#[test]
fn a_font_that_forbids_a_subset_embeds_with_all_its_glyphs() {
    let length = |pdf: &[u8]| {
        let programs = raw_streams(pdf).into_iter().filter(|stream| {
            stream.dict.contains("/Length1")
                || stream.dict.contains("/CIDFontType0C")
                || stream.dict.contains("/Subtype /OpenType")
        });
        programs
            .map(|stream| inflate(&pdf[stream.data]).len())
            .max()
            .unwrap()
    };
    for font in [arimo_regular(), SERIF] {
        let (subset, _) = text_with_font(with_rights(font, 0), "One line");
        let (whole, context) = text_with_font(with_rights(font, 0x0100), "One line");
        check_formulas(&whole, &context);
        check_text(&whole, "One line");
        assert!(length(&subset) < length(&whole));
        assert!(length(&whole) * 10 > font.len() * 9);
    }
}

/// Returns `font` with only the characters of `shapes`, in ascending order.
/// Each one has the glyph of its second character.
fn with_characters(font: &[u8], shapes: &[(char, char)]) -> Vec<u8> {
    let face = Face::parse(font, &FontLimits::default()).unwrap();
    let count = shapes.len() as u32;
    let mut cmap = vec![0, 0, 0, 1, 0, 3, 0, 10];
    let mut groups = vec![12, 0x000C_0000, 16 + 12 * count, 0, count];
    for &(c, shape) in shapes {
        let glyph = u32::from(face.glyph(shape).unwrap().0);
        groups.extend([u32::from(c), u32::from(c), glyph]);
    }
    cmap.extend(groups.iter().flat_map(|v| v.to_be_bytes()));
    with_table(font, *b"cmap", &cmap)
}

#[cfg(feature = "shaper-harfrust")]
mod complex_scripts {
    use super::*;

    /// Arimo with a Devanagari letter and a vowel sign that have the glyphs of
    /// `k` and `i`.
    fn devanagari_font() -> Vec<u8> {
        let shapes = [(' ', ' '), ('\u{0915}', 'k'), ('\u{093F}', 'i')];
        with_characters(arimo_regular(), &shapes)
    }

    #[test]
    fn a_vowel_sign_goes_before_its_letter_and_the_text_keeps_its_order() {
        let word = "\u{0915}\u{093F}";
        for rights in [0, 0x0002] {
            let font = with_rights(&devanagari_font(), rights);
            let (pdf, context) = text_with_font(font, word);
            check_structure(&pdf);
            check_text(&pdf, word);
            let warnings = codes(&context);
            if rights == 0 {
                assert_eq!(warnings, Vec::<String>::new());
                assert!(
                    text(&pdf).contains("(\u{093F}\u{0915}) Tj"),
                    "{}",
                    text(&pdf)
                );
            } else {
                assert_eq!(warnings, ["W_PDF_FONT_OUTLINED"]);
            }
        }
    }

    #[test]
    fn a_point_moves_to_its_letter_and_the_word_stays_one_word() {
        let word = "\u{05E9}\u{05B8}\u{05C1}\u{05DC}\u{05D5}\u{05B9}\u{05DD}";
        let pdf = render(&doc(&[], vec![para(word)]));
        check_formulas(&pdf, &Context::pure());
        assert!(text(&pdf).contains(" Ts "));
        if let Some(text) = poppler_text(&pdf) {
            let marks = ['\u{202A}', '\u{202B}', '\u{202C}'];
            assert_eq!(text.lines().next().unwrap().replace(marks, ""), word);
        }
    }

    #[test]
    fn justified_words_with_marks_keep_their_spaces() {
        let sentence = "x\u{302} ab e\u{323}\u{301} cd ".repeat(40);
        let meta = [("justify", MetaValue::MetaBool(true))];
        let pdf = render(&doc(&meta, vec![para(sentence.trim())]));
        assert_eq!(extracted_text(&pdf).split_whitespace().count(), 160);
        if let Some(text) = poppler_text(&pdf) {
            assert_eq!(text.split_whitespace().count(), 161, "{text}");
        }
    }
}

mod vertical_and_ruby {
    use super::*;

    const CJK: &[u8] = include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-cjk.otf");
    /// The size of the body text and of its annotations.
    const SIZE: f64 = 11.0;
    const RUBY_SIZE: f64 = 0.42 * SIZE;
    const UPRIGHT: [f64; 4] = [1.0, 0.0, 0.0, 1.0];
    const TURNED: [f64; 4] = [0.0, -1.0, 1.0, 0.0];

    /// A text on the page.
    #[derive(Debug)]
    struct Shown {
        text: String,
        /// The first four numbers of the text matrix.
        turn: [f64; 4],
        x: f64,
        y: f64,
    }

    fn pdf_of(font: &[u8], meta: &[(&str, MetaValue)], blocks: Vec<Block>) -> (Vec<u8>, Context) {
        let mut context = context_with_files(&[
            ("/fonts/main", font.to_vec()),
            ("/wide.jpg", RGB_JPEG.to_vec()),
        ]);
        let mut fields = vec![("mainfont", meta_text("/fonts/main"))];
        fields.extend(meta.iter().map(|(key, value)| (*key, value.clone())));
        let options = EmbeddedPdfOptions::default();
        let pdf = write_embedded_pdf(&doc(&fields, blocks), &options, &mut context).unwrap();
        (pdf, context)
    }

    fn vertical(font: &[u8], blocks: Vec<Block>) -> Vec<u8> {
        let meta = [("writing-mode", meta_text("vertical-rl"))];
        let (pdf, context) = pdf_of(font, &meta, blocks);
        check_formulas(&pdf, &context);
        pdf
    }

    /// Returns the texts of the first page that have a text matrix, without
    /// the spaces.
    fn shown(pdf: &[u8]) -> Vec<Shown> {
        let mut shown = shown_with_spaces(pdf);
        shown.retain(|shown| shown.text != " ");
        shown
    }

    fn shown_with_spaces(pdf: &[u8]) -> Vec<Shown> {
        let page = content_streams(pdf).remove(0);
        let parts: Vec<&str> = page.split(" Tm ").collect();
        let texts = parts.windows(2).map(|pair| {
            let numbers = pair[0].rsplit(char::is_whitespace).take(6);
            let mut numbers: Vec<f64> = numbers.map(|n| n.parse().unwrap()).collect();
            numbers.reverse();
            let object = pair[1].split(" ET\n").next().unwrap();
            let strings = object.split(") Tj").filter_map(|part| part.split_once('('));
            Shown {
                text: strings.map(|(_, text)| text).collect(),
                turn: numbers[..4].try_into().unwrap(),
                x: numbers[4],
                y: numbers[5],
            }
        });
        texts.collect()
    }

    fn find<'a>(shown: &'a [Shown], text: &str) -> &'a Shown {
        let found = shown.iter().find(|shown| shown.text == text);
        found.unwrap_or_else(|| panic!("no {text} in {shown:?}"))
    }

    fn check_order(pdf: &[u8], expected: &str) {
        assert_eq!(squeezed(&extracted_text(pdf)), expected);
        if let Some(text) = poppler_text(pdf) {
            assert_eq!(squeezed(&text), format!("{expected}1"));
        }
    }

    fn ruby(pairs: &[(&str, &str)]) -> Vec<Inline> {
        let mut inlines = vec![raw_html("<ruby>")];
        for (base, annotation) in pairs {
            inlines.push(Inline::Str((*base).into()));
            inlines.push(raw_html("<rt>"));
            inlines.push(Inline::Str((*annotation).into()));
            inlines.push(raw_html("</rt>"));
        }
        inlines.push(raw_html("</ruby>"));
        inlines
    }

    #[test]
    fn the_columns_go_from_right_to_left_with_upright_characters_and_turned_words() {
        let pdf = vertical(CJK, vec![para("日本ABC漢字"), para("世界")]);
        let shown = shown(&pdf);
        for (text, turn) in [
            ("日本", UPRIGHT),
            ("ABC", TURNED),
            ("漢字", UPRIGHT),
            ("世界", UPRIGHT),
        ] {
            assert_eq!(find(&shown, text).turn, turn, "{text}");
        }
        let [first, second] = [find(&shown, "日本"), find(&shown, "世界")];
        assert!(first.x > 500.0 && first.x < 540.0, "{first:?}");
        assert!(second.x < first.x - SIZE, "{second:?}");
        assert_eq!([first.y, second.y], [720.0; 2]);
        assert!(find(&shown, "ABC").y < first.y - 2.0 * SIZE);
        assert!(find(&shown, "漢字").y < find(&shown, "ABC").y - SIZE);
        assert_eq!(find(&shown, "漢字").x, first.x);
        check_order(&pdf, "日本ABC漢字世界");
    }

    #[test]
    fn a_long_paragraph_continues_at_the_top_of_the_next_column() {
        let text = "日本漢字".repeat(30);
        let pdf = vertical(CJK, vec![para(&text)]);
        let columns = shown(&pdf);
        let [first, second, third] = &columns[..] else {
            panic!("{columns:?}");
        };
        assert!(first.x > second.x && second.x > third.x);
        assert_eq!([first.y, second.y, third.y], [720.0; 3]);
        check_order(&pdf, &text);
    }

    #[test]
    fn a_number_of_one_or_two_digits_stands_in_one_cell() {
        let pdf = vertical(CJK, vec![para("日12日3日123日")]);
        let shown = shown(&pdf);
        let cell = find(&shown, "日");
        let two = find(&shown, "12");
        assert!(two.turn[0] > 0.5 && two.turn[0] <= 1.0, "{two:?}");
        assert_eq!(two.turn[1..], UPRIGHT[1..]);
        assert!((two.x - (cell.x - SIZE / 2.0)).abs() < 0.02, "{two:?}");
        assert!(two.y < cell.y - SIZE && two.y > cell.y - 2.0 * SIZE);
        assert_eq!(find(&shown, "3").turn, UPRIGHT);
        assert_eq!(find(&shown, "123").turn, TURNED);
        check_order(&pdf, "日12日3日123日");
    }

    /// Poppler takes the place of a span from its last glyph, and it puts an
    /// upright glyph and a turned glyph of one place at different heights.
    #[test]
    fn an_upright_space_ends_each_short_text_that_does_not_stand_in_the_column() {
        let pdf = vertical(CJK, vec![para("日ABC本12字")]);
        let shown = shown_with_spaces(&pdf);
        let column = find(&shown, "日").x;
        for text in ["ABC", "12"] {
            let at = shown.iter().position(|shown| shown.text == text).unwrap();
            let space = &shown[at + 1];
            assert_eq!((space.text.as_str(), space.turn), (" ", UPRIGHT), "{text}");
            assert_eq!(space.x, column, "{text}");
        }
        check_order(&pdf, "日ABC本12字");
    }

    #[test]
    fn a_ruby_annotation_is_centered_next_to_its_base_and_free_of_the_next_line() {
        let mut line = words(&"日".repeat(60));
        line.extend(ruby(&[("漢", "なひ"), ("字", "な")]));
        let blocks = || vec![Block::Para(line.clone())];
        let pdf = vertical(CJK, blocks());
        let text = shown(&pdf);
        let column = &text[0];
        for (base, annotation, count) in [("漢", "なひ", 2.0), ("字", "な", 1.0)] {
            let [base, annotation] = [find(&text, base), find(&text, annotation)];
            assert_eq!(annotation.turn, UPRIGHT);
            // The place of an upright glyph is the top center of its cell.
            let left = annotation.x - RUBY_SIZE / 2.0;
            let right = annotation.x + RUBY_SIZE / 2.0;
            assert!(left >= base.x + SIZE / 2.0, "{annotation:?}");
            assert!(right <= column.x - SIZE / 2.0, "{annotation:?}");
            let middle = annotation.y - count * RUBY_SIZE / 2.0;
            assert!((middle - (base.y - SIZE / 2.0)).abs() < 0.02, "{base:?}");
        }
        assert_eq!(
            squeezed(&extracted_text(&pdf)),
            format!("{}漢なひ字な", "日".repeat(60))
        );

        let (pdf, context) = pdf_of(CJK, &[], blocks());
        check_formulas(&pdf, &context);
        let page = content_streams(&pdf).remove(0);
        let place = |text: &str| text_xy(&page, &format!("({text}")).unwrap();
        for (base, annotation, count) in [("漢", "なひ", 2.0), ("字", "な", 1.0)] {
            let [(base_x, base_y), (x, y)] = [place(base), place(&format!("{annotation})"))];
            assert!(y - 0.12 * RUBY_SIZE >= base_y + 0.7 * SIZE, "{y}");
            let (_, line_above) = place("日");
            assert!(y + 0.88 * RUBY_SIZE <= line_above - 0.12 * SIZE, "{y}");
            let middle = x + count * RUBY_SIZE / 2.0;
            assert!((middle - (base_x + SIZE / 2.0)).abs() < 0.02, "{x}");
        }
    }

    #[test]
    fn an_emphasis_mark_points_up_at_the_right_of_its_character() {
        let style = ("style".into(), "text-emphasis: open triangle".into());
        let attr = Attr::new("", vec![], vec![style]);
        let marked = Inline::span(attr, vec![Inline::Str("日".into())]);
        let pdf = vertical(CJK, vec![Block::Para(vec![marked])]);
        let page = content_streams(&pdf).remove(0);
        let mark = page.lines().find(|line| line.contains(" m ")).unwrap();
        let mark = mark.split(" w ").last().unwrap();
        let mark: Vec<f64> = (mark.split(' ')).filter_map(|n| n.parse().ok()).collect();
        let [top_x, top_y, left, low, right, low_too] = mark[..] else {
            panic!("{mark:?}");
        };
        let shown = shown(&pdf);
        let Shown { x, y, .. } = find(&shown, "日");
        assert!(left < top_x && top_x < right && low == low_too, "{mark:?}");
        assert!(top_y > low && top_y < *y && low > y - SIZE, "{mark:?}");
        assert!(left > x + 0.4 * SIZE, "{mark:?}");
    }

    /// The CJK font with a `GSUB` or `GPOS` table of one feature. `subtable`
    /// holds the single adjustment or the single substitution of the feature.
    fn with_feature(table: [u8; 4], feature: &[u8; 4], subtable: &[u16]) -> Vec<u8> {
        let tag = |tag: &[u8; 4]| [0, 2].map(|at| u16::from_be_bytes([tag[at], tag[at + 1]]));
        let ([d, flt], [first, last]) = (tag(b"DFLT"), tag(feature));
        let layout = [
            &[1, 0, 10, 30, 44][..],
            &[1, d, flt, 8, 4, 0, 0, 0xFFFF, 1, 0],
            &[1, first, last, 8, 0, 1, 0],
            &[1, 4, 1, 0, 1, 8],
            subtable,
        ]
        .concat();
        let bytes: Vec<u8> = layout.iter().flat_map(|v| v.to_be_bytes()).collect();
        with_table(CJK, table, &bytes)
    }

    fn glyph_of(c: char) -> u16 {
        let face = Face::parse(CJK, &FontLimits::default()).unwrap();
        face.glyph(c).unwrap().0
    }

    /// The CJK font with a `vert` feature that gives `to` for `from`.
    fn with_vertical_form(from: char, to: char) -> Vec<u8> {
        let [from, to] = [from, to].map(glyph_of);
        with_feature(*b"GSUB", b"vert", &[2, 8, 1, to, 1, 1, from])
    }

    #[test]
    fn a_punctuation_mark_takes_the_vertical_form_or_moves_to_the_top_right() {
        let blocks = || vec![para("日。本")];
        let pdf = vertical(&with_vertical_form('。', 'ス'), blocks());
        let form = shown(&pdf);
        assert_eq!(form.len(), 1, "{form:?}");
        assert_eq!(form[0].text, "日。本");
        check_order(&pdf, "日。本");

        let pdf = vertical(CJK, blocks());
        let moved = shown(&pdf);
        assert!(find(&moved, "。").x > find(&moved, "日").x + 0.4 * SIZE);
        assert!(find(&moved, "。").y > find(&moved, "本").y + SIZE);
        assert_eq!(squeezed(&extracted_text(&pdf)), "日。本");
    }

    /// The `halt` feature takes a quarter of an em from each side of the marks,
    /// but the marks have no space above and below them.
    #[test]
    fn an_exclamation_mark_keeps_its_full_cell_in_a_vertical_line() {
        let [left, both] = [-250_i16, -500].map(i16::cast_unsigned);
        let [first, second] = ['！', '？'].map(glyph_of);
        let halt = [1, 10, 5, left, both, 1, 2, first, second];
        let font = with_feature(*b"GPOS", b"halt", &halt);
        let pdf = vertical(&font, vec![para("日！？A")]);
        let shown = shown(&pdf);
        let cells = (find(&shown, "日！？").y - find(&shown, "A").y) / SIZE;
        assert!((cells - 3.0).abs() < 0.01, "{cells}");
    }

    #[test]
    fn a_bopomofo_tone_mark_keeps_its_direction() {
        let shapes = [('1', '1'), ('B', 'B'), ('ˋ', 'c'), ('ㄨ', '文')];
        let font = with_characters(CJK, &shapes);
        let pdf = vertical(&font, vec![para("ㄨˋ"), para("Bˋ")]);
        let shown = shown(&pdf);
        assert_eq!(find(&shown, "ㄨˋ").turn, UPRIGHT);
        assert_eq!(find(&shown, "Bˋ").turn, TURNED);
    }

    #[test]
    fn a_font_that_forbids_embedding_becomes_upright_outlines() {
        let font = with_rights(CJK, 0x0002);
        let meta = [("writing-mode", meta_text("vertical-rl"))];
        let (pdf, context) = pdf_of(&font, &meta, vec![para("日本12漢字")]);
        check_structure(&pdf);
        assert_eq!(codes(&context), ["W_PDF_FONT_OUTLINED"]);
        assert!(!text(&pdf).contains("WeavonTestCJK"));
        check_order(&pdf, "日本12漢字");
    }

    #[test]
    fn a_style_sheet_selects_vertical_lines_and_the_reading_order_of_the_pages() {
        let marks = ["/Direction /R2L", "/WritingMode /TbRl"];
        let in_file = |pdf: &[u8]| marks.map(|mark| text(pdf).contains(mark));
        let meta = [("pdf-css", meta_text("body { writing-mode: vertical-rl }"))];
        let (pdf, context) = pdf_of(CJK, &meta, vec![para("日本")]);
        check_formulas(&pdf, &context);
        assert_eq!(find(&shown(&pdf), "日本").turn, UPRIGHT);
        assert_eq!(in_file(&pdf), [true; 2]);
        // The page number stays horizontal at the bottom of the page.
        let (x, y) = text_xy(&content_streams(&pdf)[0], "(1)").unwrap();
        assert!((x - 306.0).abs() < 4.0 && y < 72.0, "{x} {y}");

        let mode = ("writing-mode", meta_text("horizontal-tb"));
        let (pdf, _) = pdf_of(CJK, &[meta[0].clone(), mode], vec![para("日本")]);
        assert!(shown(&pdf).is_empty());
        assert_eq!(in_file(&pdf), [false; 2]);
    }

    #[test]
    fn an_image_keeps_its_sides_on_the_paper() {
        let size = [("width", "80pt"), ("height", "20pt")];
        let picture = Block::Para(vec![image("/wide.jpg", "wide", &size)]);
        let pdf = vertical(CJK, vec![para("日本"), picture]);
        let page = content_streams(&pdf).remove(0);
        assert!(page.contains("q 80 0 0 20 "), "{page}");
    }

    #[test]
    fn a_link_area_covers_its_text() {
        let pdf = vertical(
            CJK,
            vec![Block::Para(vec![link("https://a.b", "日本漢字")])],
        );
        let text = text(&pdf);
        let rect = text
            .split("/Rect [")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap();
        let rect: Vec<f64> = rect.split(' ').map(|n| n.parse().unwrap()).collect();
        let shown = shown(&pdf);
        let Shown { x, y, .. } = find(&shown, "日本漢字");
        assert!(
            rect[0] < x - 0.4 * SIZE && rect[2] > x + 0.4 * SIZE,
            "{rect:?}"
        );
        let [low, high] = [y - 4.0 * SIZE, *y];
        assert!(
            (rect[1] - low).abs() < 0.5 && (rect[3] - high).abs() < 0.5,
            "{rect:?}"
        );
    }
}
