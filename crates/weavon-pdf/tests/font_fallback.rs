//! Multi-script font fallback, style/weight/optical-size matching, subsetting,
//! `/ToUnicode` round-trip, and sandbox warning tests for the embedded PDF engine.

#![cfg(test)]

use std::collections::BTreeMap;
use std::io::Read as _;

use flate2::read::ZlibDecoder;
use weavon_ast::{Block, Inline, Meta, MetaValue, Pandoc};
use weavon_core::{CompatMode, Context, NativeHost, PureHost, ReaderOptions};
use weavon_pdf::{EmbeddedPdfOptions, read_pdf, write_embedded_pdf};

// ---------------------------------------------------------------------------
// Minimal synthetic TrueType font builder (ASCII-only mainfont & vector test fonts)
// ---------------------------------------------------------------------------

fn build_synthetic_ttf(
    chars: &[char],
    family: &str,
    ps_name: &str,
    weight: u16,
    serif: Option<bool>,
    x_height: i16,
    glyph_top: i16,
) -> Vec<u8> {
    let mut uniq = chars.to_vec();
    uniq.sort_unstable();
    uniq.dedup();
    let n = u16::try_from(1 + uniq.len()).unwrap_or(1);

    let make_rect = |x0: i16, y0: i16, x1: i16, y1: i16| -> Vec<u8> {
        let pts = [(x0, y0), (x0, y1), (x1, y1), (x1, y0)];
        let mut g = Vec::new();
        g.extend(1i16.to_be_bytes());
        for v in [x0, y0, x1, y1] {
            g.extend(v.to_be_bytes());
        }
        g.extend(3u16.to_be_bytes());
        g.extend(0u16.to_be_bytes());
        g.extend([1u8; 4]);
        let mut px = 0i16;
        for &(x, _) in &pts {
            g.extend((x - px).to_be_bytes());
            px = x;
        }
        let mut py = 0i16;
        for &(_, y) in &pts {
            g.extend((y - py).to_be_bytes());
            py = y;
        }
        g
    };

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    let mut hmtx = Vec::new();

    // GID 0 (.notdef)
    loca.extend(0u32.to_be_bytes());
    glyf.extend(make_rect(50, 0, 450, 700));
    while glyf.len() % 4 != 0 {
        glyf.push(0);
    }
    hmtx.extend(500u16.to_be_bytes());
    hmtx.extend(50i16.to_be_bytes());

    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for (idx, &c) in uniq.iter().enumerate() {
        let gid = (idx + 1) as u32;
        loca.extend((glyf.len() as u32).to_be_bytes());
        if c != ' ' {
            let top = if c == 'x' { x_height } else { glyph_top };
            glyf.extend(make_rect(50, 0, 550, top));
            while glyf.len() % 4 != 0 {
                glyf.push(0);
            }
        }
        hmtx.extend(600u16.to_be_bytes());
        hmtx.extend(50i16.to_be_bytes());
        let cp = u32::from(c);
        if let Some(last) = groups.last_mut()
            && cp == last.1 + 1
            && gid == last.2 + (cp - last.0)
        {
            last.1 = cp;
        } else {
            groups.push((cp, cp, gid));
        }
    }
    loca.extend((glyf.len() as u32).to_be_bytes());

    // Build cmap format 12 (supports both BMP and SMP emoji/math).
    let mut f12 = Vec::new();
    f12.extend(12u16.to_be_bytes());
    f12.extend(0u16.to_be_bytes());
    let f12_len = (16 + groups.len() * 12) as u32;
    f12.extend(f12_len.to_be_bytes());
    f12.extend(0u32.to_be_bytes());
    f12.extend((groups.len() as u32).to_be_bytes());
    for &(s, e, g) in &groups {
        f12.extend(s.to_be_bytes());
        f12.extend(e.to_be_bytes());
        f12.extend(g.to_be_bytes());
    }
    let mut cmap = Vec::new();
    cmap.extend(0u16.to_be_bytes());
    cmap.extend(2u16.to_be_bytes());
    for (p, e) in [(0u16, 4u16), (3u16, 10u16)] {
        cmap.extend(p.to_be_bytes());
        cmap.extend(e.to_be_bytes());
        cmap.extend((4u32 + 2 * 8).to_be_bytes());
    }
    cmap.extend(f12);

    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[36..38].copy_from_slice(&0i16.to_be_bytes());
    head[38..40].copy_from_slice(&(-200i16).to_be_bytes());
    head[40..42].copy_from_slice(&1000i16.to_be_bytes());
    head[42..44].copy_from_slice(&glyph_top.to_be_bytes());
    head[50..52].copy_from_slice(&1u16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&n.to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&n.to_be_bytes());

    // OS/2 v2 (96 bytes) with weight, sFamilyClass, PANOSE, sxHeight, sCapHeight.
    let mut os2 = vec![0u8; 96];
    os2[0..2].copy_from_slice(&2u16.to_be_bytes());
    os2[4..6].copy_from_slice(&weight.to_be_bytes());
    os2[6..8].copy_from_slice(&5u16.to_be_bytes());
    if let Some(is_serif) = serif {
        let sfc: u16 = if is_serif { 0x0100 } else { 0x0800 };
        os2[30..32].copy_from_slice(&sfc.to_be_bytes());
        os2[32] = 2;
        os2[33] = if is_serif { 2 } else { 11 };
    }
    let selection: u16 = if weight >= 600 { 0x0020 } else { 0x0040 };
    os2[62..64].copy_from_slice(&selection.to_be_bytes());
    os2[68..70].copy_from_slice(&800i16.to_be_bytes());
    os2[70..72].copy_from_slice(&(-200i16).to_be_bytes());
    os2[86..88].copy_from_slice(&x_height.to_be_bytes());
    os2[88..90].copy_from_slice(&700i16.to_be_bytes());

    let post = vec![0u8; 32];

    let encode_u16 = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_be_bytes).collect() };
    let records = [
        (1u16, encode_u16(family)),
        (4u16, encode_u16(ps_name)),
        (6u16, encode_u16(ps_name)),
        (16u16, encode_u16(family)),
    ];
    let mut name = Vec::new();
    name.extend(0u16.to_be_bytes());
    name.extend((records.len() as u16).to_be_bytes());
    name.extend((6u16 + 12 * records.len() as u16).to_be_bytes());
    let mut storage: Vec<u8> = Vec::new();
    for (nid, data) in &records {
        name.extend(3u16.to_be_bytes());
        name.extend(1u16.to_be_bytes());
        name.extend(0x0409u16.to_be_bytes());
        name.extend(nid.to_be_bytes());
        name.extend((data.len() as u16).to_be_bytes());
        name.extend((storage.len() as u16).to_be_bytes());
        storage.extend(data);
    }
    name.extend(storage);

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"OS/2", os2),
        (*b"cmap", cmap),
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (*b"maxp", maxp),
        (*b"name", name),
        (*b"post", post),
    ];
    tables.sort_by_key(|(tag, _)| *tag);

    let nt = tables.len() as u16;
    let entry_sel = u32::from(nt).ilog2() as u16;
    let search_range = 16u16 << entry_sel;
    let range_shift = nt * 16 - search_range;

    let mut out = Vec::new();
    out.extend(0x0001_0000u32.to_be_bytes());
    out.extend(nt.to_be_bytes());
    out.extend(search_range.to_be_bytes());
    out.extend(entry_sel.to_be_bytes());
    out.extend(range_shift.to_be_bytes());

    let mut offset = 12 + tables.len() * 16;
    let mut body = Vec::new();
    for (tag, data) in &tables {
        out.extend(tag);
        out.extend(0u32.to_be_bytes());
        out.extend((offset as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        body.extend(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        offset = 12 + tables.len() * 16 + body.len();
    }
    out.extend(body);
    out
}

fn ascii_only_chars() -> Vec<char> {
    (32u8..=126).map(char::from).collect()
}

/// Decompresses every FlateDecode stream in `pdf` and returns all content
/// streams containing `BT` text operators.
fn page_content_streams(pdf: &[u8]) -> Vec<String> {
    let mut streams = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = find_subslice(&pdf[pos..], b"stream\n") {
        let start = pos + rel + 7;
        let Some(end_rel) = find_subslice(&pdf[start..], b"\nendstream") else {
            break;
        };
        let raw = &pdf[start..start + end_rel];
        let mut decoder = ZlibDecoder::new(raw);
        let mut decoded = String::new();
        if decoder.read_to_string(&mut decoded).is_ok() && decoded.contains("BT ") {
            streams.push(decoded);
        }
        pos = start + end_rel + 10;
    }
    streams
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Checks that no text-showing hex string (`<...> Tj` or `[<...>] TJ`) outside
/// PDF dictionaries (`<< ... >>`) emits `.notdef` (`0000`).
fn assert_no_notdef_in_streams(pdf: &[u8], label: &str) {
    let streams = page_content_streams(pdf);
    assert!(!streams.is_empty(), "{label}: no text content stream found");
    for stream in &streams {
        let bytes = stream.as_bytes();
        let mut i = 0;
        let mut dict_depth = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'<' && bytes.get(i + 1) == Some(&b'<') {
                dict_depth += 1;
                i += 2;
            } else if bytes[i] == b'>' && bytes.get(i + 1) == Some(&b'>') {
                dict_depth = dict_depth.saturating_sub(1);
                i += 2;
            } else if bytes[i] == b'<' && dict_depth == 0 {
                if let Some(end_rel) = stream[i + 1..].find('>') {
                    let hex = &stream[i + 1..i + 1 + end_rel];
                    assert!(
                        hex.len() % 4 == 0,
                        "{label}: unexpected hex glyph string <{hex}>"
                    );
                    for chunk in hex.as_bytes().chunks(4) {
                        assert_ne!(
                            chunk, b"0000",
                            "{label}: found .notdef glyph <0000> in content stream: {stream}"
                        );
                    }
                    i = i + 1 + end_rel + 1;
                } else {
                    break;
                }
            } else {
                i += 1;
            }
        }
    }
}

/// Extracts all plain text from `pdf` via Weavon's built-in PDF reader.
fn extract_pdf_text(pdf: &[u8]) -> String {
    use weavon_ast::walk::{Visitor, query};
    struct TextExtractor(String);
    impl Visitor for TextExtractor {
        fn inline(&mut self, inline: &Inline) {
            match inline {
                Inline::Str(s) => self.0.push_str(s.as_str()),
                Inline::Code(c) => self.0.push_str(c.1.as_str()),
                Inline::Space | Inline::SoftBreak | Inline::LineBreak => self.0.push(' '),
                _ => {}
            }
        }
    }
    let parsed = read_pdf(pdf, &ReaderOptions::default(), &mut Context::pure()).unwrap();
    let mut ex = TextExtractor(String::new());
    query(&parsed, &mut ex);
    ex.0
}

fn make_doc(
    lang: Option<&str>,
    mainfont: Option<&str>,
    extra_font: Option<&str>,
    body: &str,
) -> Pandoc {
    let mut meta = BTreeMap::new();
    if let Some(lang) = lang {
        meta.insert("lang".into(), MetaValue::MetaString(lang.into()));
    }
    if let Some(mf) = mainfont {
        meta.insert("mainfont".into(), MetaValue::MetaString(mf.into()));
    }
    if let Some(ef) = extra_font {
        meta.insert("pdf-font".into(), MetaValue::MetaString(ef.into()));
    }
    Pandoc {
        meta: Meta(meta),
        blocks: vec![Block::Para(vec![Inline::Str(body.into())])],
    }
}

/// Verifies all 16 required script documents with a main font that lacks each
/// script:
/// - When the host has a vector system font (or shipped font) for the script:
///   no `?`, no `.notdef` in content streams, `/ToUnicode` map present, and
///   extracted text preserves every non-whitespace source character.
/// - When the host lacks a vector font for that script (for example emoji on
///   macOS where Apple Color Emoji is bitmap-only): emits `W_PDF_GLYPH_MISSING`
///   naming the character (`U+...`), its script, and `missing font:`.
#[test]
fn all_sixteen_scripts_fallback_or_warn_cleanly_with_ascii_mainfont() {
    let tmp = std::env::temp_dir().join(format!("weavon-font-fallback-16-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let main_path = tmp.join("AsciiOnlySans.ttf");
    std::fs::write(
        &main_path,
        build_synthetic_ttf(
            &ascii_only_chars(),
            "AsciiOnlySans",
            "AsciiOnlySans-Regular",
            400,
            Some(false),
            500,
            700,
        ),
    )
    .unwrap();
    let main_str = main_path.to_string_lossy().into_owned();

    let cases: &[(&str, Option<&str>, &str)] = &[
        ("hangul_in_chinese", Some("zh-CN"), "中文文本 안녕하세요"),
        ("chinese_in_korean", Some("ko"), "한국어 텍스트 中文漢字"),
        (
            "kana_in_chinese",
            Some("zh-CN"),
            "中文文本 ひらがな カタカナ",
        ),
        ("fullwidth_punct", Some("ko"), "한국어 10～20，테스트！"),
        ("arabic", Some("ar"), "مرحبا بالعالم"),
        ("hebrew", Some("he"), "שלום עולם"),
        ("devanagari", Some("hi"), "नमस्ते दुनिया"),
        ("thai", Some("th"), "สวัสดีชาวโลก"),
        ("greek", Some("el"), "Καλημέρα κόσμε"),
        ("cyrillic", Some("ru"), "Привет мир"),
        ("armenian", Some("hy"), "Բարև աշխարհ"),
        ("georgian", Some("ka"), "გამარჯობა სამყარო"),
        ("math_alphanumeric", None, "Math 𝐀𝐁𝐂 𝒜ℬ𝒞 𝔽"),
        ("arrows_box_drawing", None, "→ ⇒ ↔ ┌──┐ │ok│ └──┘"),
        ("emoji_skin_zwj", None, "Emoji 👍🏽 👩‍💻"),
        ("combining_latin", None, "Mark q\u{0307} x\u{0323}"),
    ];

    let mut covered_count = 0usize;
    let mut warned_count = 0usize;

    for &(name, lang, sample) in cases {
        let doc = make_doc(lang, Some(&main_str), None, sample);
        let mut ctx = Context::new(Box::new(NativeHost)).with_compat(CompatMode::Native);
        ctx.state.user_data_dir =
            Some(tmp.join("empty_data").to_string_lossy().into_owned().into());
        let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.7"), "{name}");

        let missing_diags: Vec<_> = ctx
            .diagnostics()
            .iter()
            .filter(|d| d.code == "W_PDF_GLYPH_MISSING")
            .collect();

        if missing_diags.is_empty() {
            covered_count += 1;
            assert_no_notdef_in_streams(&pdf, name);
            let pdf_lossy = String::from_utf8_lossy(&pdf);
            assert!(
                pdf_lossy.contains("/ToUnicode"),
                "{name}: missing /ToUnicode map"
            );
            let extracted = extract_pdf_text(&pdf);
            assert!(
                !extracted.contains('?'),
                "{name}: extracted text contains '?': {extracted:?}"
            );
            // Every visible non-whitespace character from the source must
            // round-trip through /ToUnicode into extracted text.
            for ch in sample.chars().filter(|c| !c.is_whitespace()) {
                assert!(
                    extracted.contains(ch),
                    "{name}: extracted text {extracted:?} missing U+{:04X} ({ch}) from {sample:?}",
                    u32::from(ch)
                );
            }
        } else {
            warned_count += 1;
            for diag in &missing_diags {
                assert!(
                    diag.message.contains("U+"),
                    "{name}: warning must name character code point: {}",
                    diag.message
                );
                assert!(
                    diag.message.contains("missing font:"),
                    "{name}: warning must name missing font: {}",
                    diag.message
                );
            }
        }
    }

    assert!(
        covered_count + warned_count == cases.len(),
        "every case must be verified"
    );
    // On macOS/Linux/Windows desktop hosts, at least Greek, Cyrillic, Hebrew,
    // and combining Latin (covered by shipped Arimo or system fonts) always pass.
    assert!(covered_count >= 4, "covered={covered_count}");
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Proves that emoji skin-tone modifier (`👍🏽`), emoji ZWJ sequence (`👩‍💻`),
/// and variation sequences (`☺\u{FE0E}`) render with zero `?`, zero `.notdef`,
/// subsetted TrueType font, and exact `/ToUnicode` text extraction when a vector
/// emoji font is present, AND emit a detailed warning when no vector font exists.
#[test]
fn emoji_skin_tone_zwj_and_variation_round_trip_with_vector_font_and_warn_without() {
    let sample = "Hi 👍🏽 👩‍💻 ☺\u{FE0E}";
    let ascii_main = build_synthetic_ttf(
        &ascii_only_chars(),
        "AsciiMain",
        "AsciiMain-Regular",
        400,
        Some(false),
        500,
        700,
    );
    let emoji_ttf = build_synthetic_ttf(
        &['👍', '🏽', '👩', '💻', '☺'],
        "VectorEmoji",
        "VectorEmoji-Regular",
        400,
        Some(false),
        500,
        800,
    );

    // 1. With vector emoji font present: no `?`, no `.notdef`, exact extracted text.
    let mut host = PureHost::default();
    host.files
        .insert("/fonts/main.ttf".into(), ascii_main.clone());
    host.files.insert("/fonts/emoji.ttf".into(), emoji_ttf);
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    let doc = make_doc(
        None,
        Some("/fonts/main.ttf"),
        Some("/fonts/emoji.ttf"),
        sample,
    );
    let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    assert!(
        !ctx.diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_GLYPH_MISSING"),
        "unexpected missing glyph diagnostic: {:?}",
        ctx.diagnostics()
    );
    assert_no_notdef_in_streams(&pdf, "emoji_vector");
    let extracted = extract_pdf_text(&pdf);
    assert!(!extracted.contains('?'), "{extracted:?}");
    assert!(
        extracted.contains("👍🏽"),
        "expected skin-tone emoji in {extracted:?}"
    );
    assert!(
        extracted.contains("👩‍💻"),
        "expected ZWJ emoji sequence in {extracted:?}"
    );
    assert!(
        extracted.contains("☺\u{FE0E}"),
        "expected variation sequence in {extracted:?}"
    );

    // 2. Under --sandbox with no emoji font: warns with char, script, and missing font.
    let mut sb_host = PureHost {
        sandboxed: true,
        ..PureHost::default()
    };
    sb_host.files.insert("/fonts/main.ttf".into(), ascii_main);
    let mut sb_ctx = Context::new(Box::new(sb_host)).with_compat(CompatMode::Native);
    let doc_no_emoji = make_doc(None, Some("/fonts/main.ttf"), None, "Hi 👍🏽 👩‍💻");
    let _pdf2 =
        write_embedded_pdf(&doc_no_emoji, &EmbeddedPdfOptions::default(), &mut sb_ctx).unwrap();
    let diag = sb_ctx
        .diagnostics()
        .iter()
        .find(|d| d.code == "W_PDF_GLYPH_MISSING")
        .expect("missing emoji warning under --sandbox");
    assert!(diag.message.contains("U+1F44D"), "{}", diag.message);
    assert!(
        diag.message.contains("emoji or pictograph"),
        "{}",
        diag.message
    );
    assert!(diag.message.contains("missing font:"), "{}", diag.message);
}

/// Verifies style matching (serif fallback for serif mainfont, sans fallback for
/// sans mainfont), bold weight companion selection (no synthetic `2 Tr`), and
/// optical x-height size correction (`Tf` size adjustment) using deterministic
/// synthetic fonts in a platform font directory.
#[test]
fn matches_serif_sans_style_bold_weight_and_optical_x_height_scale() {
    let dir = if cfg!(target_os = "macos") {
        "/Library/Fonts"
    } else if cfg!(target_os = "windows") {
        "C:/Windows/Fonts"
    } else {
        "/usr/share/fonts"
    };

    // Main fonts: ASCII-only with large x-height (560/1000).
    let serif_main = build_synthetic_ttf(
        &ascii_only_chars(),
        "TestBodySerif",
        "TestBodySerif-Regular",
        400,
        Some(true),
        560,
        750,
    );
    let sans_main = build_synthetic_ttf(
        &ascii_only_chars(),
        "TestBodySans",
        "TestBodySans-Regular",
        400,
        Some(false),
        560,
        750,
    );

    // System fallbacks for Armenian (not in bundled Arimo): one Serif family
    // (regular + bold) with smaller x-height (420/1000 so optical scale > 1.15),
    // and one Sans family (regular + bold).
    let arm_chars: Vec<char> = "Բարև աշխարհ".chars().collect();
    let arm_serif_reg = build_synthetic_ttf(
        &arm_chars,
        "ArmenianSerifTest",
        "ArmenianSerifTest-Regular",
        400,
        Some(true),
        420,
        700,
    );
    let arm_serif_bold = build_synthetic_ttf(
        &arm_chars,
        "ArmenianSerifTest",
        "ArmenianSerifTest-Bold",
        700,
        Some(true),
        420,
        700,
    );
    let arm_sans_reg = build_synthetic_ttf(
        &arm_chars,
        "ArmenianSansTest",
        "ArmenianSansTest-Regular",
        400,
        Some(false),
        560,
        700,
    );

    let make_host = || {
        let mut host = PureHost::default();
        if cfg!(target_os = "windows") {
            host.environment
                .insert("WINDIR".into(), "C:/Windows".into());
        }
        host.files
            .insert("/doc/serif.ttf".into(), serif_main.clone());
        host.files.insert("/doc/sans.ttf".into(), sans_main.clone());
        host.files.insert(
            format!("{dir}/ArmenianSerifTest-Regular.ttf").into(),
            arm_serif_reg.clone(),
        );
        host.files.insert(
            format!("{dir}/ArmenianSerifTest-Bold.ttf").into(),
            arm_serif_bold.clone(),
        );
        host.files.insert(
            format!("{dir}/ArmenianSansTest-Regular.ttf").into(),
            arm_sans_reg.clone(),
        );
        host
    };

    // 1. Serif mainfont selects ArmenianSerifTest (and its real Bold companion)
    //    and applies optical x-height scaling (560 / 420 = 1.333 -> clamped 1.25 -> 11 * 1.25 = 13.75).
    let mut serif_ctx = Context::new(Box::new(make_host())).with_compat(CompatMode::Native);
    let serif_doc = Pandoc {
        meta: Meta(BTreeMap::from([(
            "mainfont".into(),
            MetaValue::MetaString("/doc/serif.ttf".into()),
        )])),
        blocks: vec![Block::Para(vec![
            Inline::Str("Hello ".into()),
            Inline::Str("Բարև".into()),
            Inline::Space,
            Inline::Strong(vec![Inline::Str("աշխարհ".into())]),
        ])],
    };
    let serif_pdf =
        write_embedded_pdf(&serif_doc, &EmbeddedPdfOptions::default(), &mut serif_ctx).unwrap();
    let serif_str = String::from_utf8_lossy(&serif_pdf);
    assert!(
        serif_str.contains("ArmenianSerifTest-Regular"),
        "serif body must pick serif Armenian fallback"
    );
    assert!(
        serif_str.contains("ArmenianSerifTest-Bold"),
        "bold Armenian text must pick real bold companion from same family"
    );
    assert!(
        !serif_str.contains("ArmenianSansTest"),
        "serif body should not embed sans fallback when serif exists"
    );
    assert_no_notdef_in_streams(&serif_pdf, "serif_armenian");
    let streams = page_content_streams(&serif_pdf);
    assert!(
        streams.iter().any(|s| s.contains("13.75 Tf")),
        "expected optical x-height scaled font size 13.75 Tf in {streams:?}"
    );
    assert!(
        !streams.iter().any(|s| s.contains("2 Tr")),
        "real bold companion must not use synthetic bold stroke 2 Tr"
    );
    let extracted = extract_pdf_text(&serif_pdf);
    assert!(
        extracted.contains("Բարև") && extracted.contains("աշխարհ"),
        "{extracted:?}"
    );

    // 2. Sans mainfont selects ArmenianSansTest.
    let mut sans_ctx = Context::new(Box::new(make_host())).with_compat(CompatMode::Native);
    let sans_doc = make_doc(None, Some("/doc/sans.ttf"), None, "Hello Բարև");
    let sans_pdf =
        write_embedded_pdf(&sans_doc, &EmbeddedPdfOptions::default(), &mut sans_ctx).unwrap();
    let sans_str = String::from_utf8_lossy(&sans_pdf);
    assert!(
        sans_str.contains("ArmenianSansTest-Regular"),
        "sans body must pick sans Armenian fallback"
    );
    assert!(
        !sans_str.contains("ArmenianSerifTest"),
        "sans body should not embed serif fallback when sans exists"
    );
}

/// Verifies `--sandbox` and `WEAVON_NO_SYSTEM_FONTS=1` never read system fonts
/// and always emit `W_PDF_GLYPH_MISSING` naming character, script, and missing font.
#[test]
fn sandbox_and_no_system_fonts_never_read_system_fonts_and_always_warn() {
    for mode in ["sandbox", "env_disabled"] {
        let mut host = PureHost {
            sandboxed: mode == "sandbox",
            ..PureHost::default()
        };
        if mode == "env_disabled" {
            host.environment
                .insert("WEAVON_NO_SYSTEM_FONTS".into(), "1".into());
        }
        let dir = if cfg!(target_os = "macos") {
            "/Library/Fonts"
        } else if cfg!(target_os = "windows") {
            "C:/Windows/Fonts"
        } else {
            "/usr/share/fonts"
        };
        let arm_ttf = build_synthetic_ttf(
            &['Բ', 'ա', 'ր', 'և'],
            "ArmenianHidden",
            "ArmenianHidden-Regular",
            400,
            Some(false),
            500,
            700,
        );
        host.files
            .insert(format!("{dir}/ArmenianHidden.ttf").into(), arm_ttf);

        let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
        let doc = make_doc(Some("hy"), None, None, "Բարև");
        let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
        let pdf_str = String::from_utf8_lossy(&pdf);
        assert!(
            !pdf_str.contains("ArmenianHidden"),
            "{mode}: system font must not be read"
        );
        let diag = ctx
            .diagnostics()
            .iter()
            .find(|d| d.code == "W_PDF_GLYPH_MISSING")
            .unwrap_or_else(|| panic!("{mode}: expected W_PDF_GLYPH_MISSING"));
        assert!(diag.message.contains("U+0532"), "{mode}: {}", diag.message);
        assert!(
            diag.message.contains("Armenian"),
            "{mode}: {}",
            diag.message
        );
        assert!(
            diag.message.contains("missing font:"),
            "{mode}: {}",
            diag.message
        );
    }
}

/// Decompresses every FlateDecode stream in `pdf` that is a `/ToUnicode`
/// CMap.
fn to_unicode_cmaps(pdf: &[u8]) -> Vec<String> {
    let mut cmaps = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = find_subslice(&pdf[pos..], b"stream\n") {
        let start = pos + rel + 7;
        let Some(end_rel) = find_subslice(&pdf[start..], b"\nendstream") else {
            break;
        };
        let mut decoded = String::new();
        if ZlibDecoder::new(&pdf[start..start + end_rel])
            .read_to_string(&mut decoded)
            .is_ok()
            && decoded.contains("begincmap")
        {
            cmaps.push(decoded.to_ascii_uppercase());
        }
        pos = start + end_rel + 10;
    }
    cmaps
}

/// A document without `lang` has a Japanese paragraph and a Chinese
/// paragraph. The Japanese system face comes first in the chain and has all
/// characters of the Chinese paragraph except `这`. The Chinese paragraph
/// must take the Chinese face for each character, not the Japanese face for
/// most characters and the Chinese face for `这`.
#[test]
fn a_cjk_run_without_lang_keeps_one_face() {
    let dir = if cfg!(target_os = "macos") {
        "/Library/Fonts"
    } else if cfg!(target_os = "windows") {
        "C:/Windows/Fonts"
    } else {
        "/usr/share/fonts"
    };
    let japanese: Vec<char> = "日本語の文章です。是一段文本".chars().collect();
    let chinese: Vec<char> = "日本語文章这是一段文本。".chars().collect();
    let mut host = PureHost::default();
    host.files.insert(
        format!("{dir}/a-jp.ttf").into(),
        build_synthetic_ttf(
            &japanese,
            "AJapaneseTest",
            "AJapaneseTest-Regular",
            400,
            Some(false),
            500,
            800,
        ),
    );
    host.files.insert(
        format!("{dir}/b-zh.ttf").into(),
        build_synthetic_ttf(
            &chinese,
            "BChineseTest",
            "BChineseTest-Regular",
            400,
            Some(false),
            500,
            800,
        ),
    );
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    let doc = Pandoc {
        meta: Meta(BTreeMap::new()),
        blocks: vec![
            Block::Para(vec![Inline::Str("日本語の文章です。".into())]),
            Block::Para(vec![Inline::Str("这是一段文本。".into())]),
        ],
    };
    let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("AJapaneseTest") && text.contains("BChineseTest"));
    assert!(
        !ctx.diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_GLYPH_MISSING"),
        "{:?}",
        ctx.diagnostics()
    );
    // `这` (U+8FD9) and `是` (U+662F) are in the `/ToUnicode` CMap of one font.
    let cmaps = to_unicode_cmaps(&pdf);
    let with_zhe: Vec<&String> = cmaps.iter().filter(|c| c.contains("8FD9")).collect();
    assert_eq!(with_zhe.len(), 1, "{cmaps:?}");
    assert!(with_zhe[0].contains("662F"), "{cmaps:?}");
    assert!(
        !cmaps
            .iter()
            .any(|c| c.contains("662F") && !c.contains("8FD9")),
        "{cmaps:?}"
    );
}

/// A CSS `font-family` list falls back through its names per glyph: a symbol
/// that the first family lacks comes from the second family instead of
/// warning `W_PDF_GLYPH_MISSING`.
#[test]
fn a_font_family_list_falls_back_through_its_names_per_glyph() {
    let cjk: Vec<char> = " 测试".chars().collect();
    let symbols: Vec<char> = "⇌⁞⁶⁺⁻".chars().collect();
    let mut host = PureHost {
        sandboxed: true,
        ..PureHost::default()
    };
    host.files.insert(
        "/fonts/cjk.ttf".into(),
        build_synthetic_ttf(
            &cjk,
            "TestCjkFamily",
            "TestCjkFamily-Regular",
            400,
            Some(false),
            500,
            800,
        ),
    );
    host.files.insert(
        "/fonts/symbols.ttf".into(),
        build_synthetic_ttf(
            &symbols,
            "TestSymbolFamily",
            "TestSymbolFamily-Regular",
            400,
            Some(false),
            500,
            800,
        ),
    );
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    let doc = Pandoc {
        meta: Meta(BTreeMap::from([
            (
                "mainfont".into(),
                MetaValue::MetaString("/fonts/cjk.ttf".into()),
            ),
            (
                "pdf-font".into(),
                MetaValue::MetaString("/fonts/symbols.ttf".into()),
            ),
            (
                "pdf-css".into(),
                MetaValue::MetaString(
                    "body, p { font-family: \"TestCjkFamily\", \"TestSymbolFamily\", sans-serif; }"
                        .into(),
                ),
            ),
        ])),
        blocks: vec![Block::Para(vec![Inline::Str("⇌ ⁞ ⁶ ⁺ ⁻ 测试".into())])],
    };
    let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let missing: Vec<_> = ctx
        .diagnostics()
        .iter()
        .filter(|d| d.code == "W_PDF_GLYPH_MISSING")
        .collect();
    assert!(missing.is_empty(), "{:?}", ctx.diagnostics());
    assert_no_notdef_in_streams(&pdf, "family_fallback");
    let file = String::from_utf8_lossy(&pdf);
    assert!(
        file.contains("TestSymbolFamily"),
        "the second family must render the symbols"
    );
    let extracted = extract_pdf_text(&pdf);
    assert!(!extracted.contains('?'), "{extracted:?}");
}

/// After every name of a CSS `font-family` list misses a glyph, the platform
/// fallback renders it instead of warning `W_PDF_GLYPH_MISSING`.
#[test]
fn a_font_family_list_falls_back_to_the_platform_after_its_names() {
    let cjk: Vec<char> = "测试".chars().collect();
    let symbols: Vec<char> = "⇌⁞⁶⁺⁻".chars().collect();
    let mut host = PureHost {
        sandboxed: true,
        ..PureHost::default()
    };
    host.files.insert(
        "/fonts/cjk.ttf".into(),
        build_synthetic_ttf(
            &cjk,
            "OnlyCjkFamily",
            "OnlyCjkFamily-Regular",
            400,
            Some(false),
            500,
            800,
        ),
    );
    host.files.insert(
        "/fonts/symbols.ttf".into(),
        build_synthetic_ttf(
            &symbols,
            "SymbolMain",
            "SymbolMain-Regular",
            400,
            Some(false),
            500,
            800,
        ),
    );
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    let doc = Pandoc {
        meta: Meta(BTreeMap::from([
            (
                "mainfont".into(),
                MetaValue::MetaString("/fonts/symbols.ttf".into()),
            ),
            (
                "pdf-font".into(),
                MetaValue::MetaString("/fonts/cjk.ttf".into()),
            ),
            (
                "pdf-css".into(),
                MetaValue::MetaString("body, p { font-family: \"OnlyCjkFamily\"; }".into()),
            ),
        ])),
        blocks: vec![Block::Para(vec![Inline::Str("⇌ ⁞ ⁶ ⁺ ⁻".into())])],
    };
    let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    assert!(
        !ctx.diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_GLYPH_MISSING"),
        "{:?}",
        ctx.diagnostics()
    );
    assert_no_notdef_in_streams(&pdf, "platform_fallback");
    let file = String::from_utf8_lossy(&pdf);
    assert!(
        file.contains("SymbolMain"),
        "the platform fallback must render the symbols"
    );
    let extracted = extract_pdf_text(&pdf);
    assert!(!extracted.contains('?'), "{extracted:?}");
}
