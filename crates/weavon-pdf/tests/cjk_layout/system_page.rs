use super::*;

#[cfg(target_os = "macos")]
const SYSTEM_FACES: (&[&str], &[&str]) = (
    &["/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"],
    &["HiraKakuProN-W3", "HiraginoSans-W3"],
);
#[cfg(target_os = "windows")]
const SYSTEM_FACES: (&[&str], &[&str]) = (
    &[
        "C:/Windows/Fonts/meiryo.ttc",
        "C:/Windows/Fonts/YuGothR.ttc",
        "C:/Windows/Fonts/msgothic.ttc",
    ],
    &["Meiryo", "YuGothic", "MS-Gothic", "MSGothic"],
);
#[cfg(all(unix, not(target_os = "macos")))]
const SYSTEM_FACES: (&[&str], &[&str]) = (
    &[
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    ],
    &["NotoSansCJKjp-Regular"],
);
#[cfg(not(any(unix, target_os = "windows")))]
const SYSTEM_FACES: (&[&str], &[&str]) = (&[], &[]);

pub(super) fn system_fonts_enabled() -> bool {
    !std::env::var_os("WEAVON_NO_SYSTEM_FONTS")
        .is_some_and(|value| !value.is_empty() && value != "0")
}

pub(super) fn has_japanese_font() -> bool {
    system_fonts_enabled() && SYSTEM_FACES.0.iter().any(|file| Path::new(file).is_file())
}

const MAX_BYTES: usize = 200_000;

const BLOCKS: &[(Option<i64>, &str)] = &[
    (Some(1), "吾輩は猫である"),
    (
        None,
        "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。吾輩はここで始めて人間というものを見た。",
    ),
    (Some(2), "句読点と括弧"),
    (
        None,
        "「こんにちは」と彼は言った。（括弧の中の文章です。）『二重かぎ括弧』も使います。全角の感嘆符！と疑問符？、そして中黒・三点リーダー……も確認します。",
    ),
    (Some(2), "英数字の混在"),
    (
        None,
        "Weavon 0.3.0 は Rust で書かれた文書変換ツールです。PDF、HTML、DOCX などの形式に対応し、2026年12月11日に検証しました。価格は ¥1,200 です。",
    ),
];

fn base_fonts(pdf: &[u8]) -> Vec<String> {
    let file = String::from_utf8_lossy(pdf);
    let mut names: Vec<String> = file
        .split("/BaseFont /")
        .skip(1)
        .filter_map(|rest| rest.split([' ', '/', '>']).next())
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    names
}

fn has_subset_tag(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() > 7 && bytes[..6].iter().all(u8::is_ascii_uppercase) && bytes[6] == b'+'
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn a_japanese_page_with_the_system_font_is_one_small_subset_page() {
    let (files, faces) = SYSTEM_FACES;
    if !has_japanese_font() {
        eprintln!("skipped: no Japanese system font of {files:?}");
        return;
    }
    let mut meta = Meta::default();
    meta.0.insert(
        "pdf-standard".into(),
        MetaValue::MetaString("pdfa-2u".into()),
    );
    let mut blocks: Vec<Block> = BLOCKS
        .iter()
        .map(|(level, text)| match level {
            Some(level) => Block::header(*level, Attr::default(), words(text)),
            None => Block::Para(words(text)),
        })
        .collect();
    blocks.push(Block::BulletList(vec![
        vec![Block::Plain(words("箇条書きの一つ目"))],
        vec![Block::Plain(words(
            "三つ目は長い文章で、行末の禁則処理が正しく働くかを確認するために、句点や読点が行頭に来ないことを見ます。",
        ))],
    ]));
    blocks.push(Block::Para(vec![
        Inline::Strong(vec![Inline::Str("太字の日本語".into())]),
        Inline::Str("と".into()),
        Inline::Emph(vec![Inline::Str("斜体の日本語".into())]),
        Inline::Str("も含めます。".into()),
    ]));
    let doc = Pandoc { meta, blocks };
    let mut context = Context::new(Box::new(NativeHost)).with_compat(CompatMode::Native);
    context.set_source_date_epoch(Some(1_700_000_000));
    let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    maybe_dump_pdf("system-japanese-page.pdf", &pdf);

    let codes: Vec<&str> = context
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert!(codes.is_empty(), "{codes:?}");
    assert!(pdf.len() <= MAX_BYTES, "{} bytes", pdf.len());
    let fonts = base_fonts(&pdf);
    assert!(fonts.iter().all(|name| has_subset_tag(name)), "{fonts:?}");
    assert!(
        fonts
            .iter()
            .any(|name| faces.iter().any(|face| name[7..].starts_with(face))),
        "{fonts:?} has none of {faces:?}"
    );
    let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfA2u);
    assert!(report.passed, "{}", report.format_human());

    let pages = inspect_pdf_pages(&pdf);
    assert_eq!(pages.len(), 1);
    assert_no_kinsoku_violations(&pages, "system-japanese-page");
    let extracted = compact(&pages[0].0.iter().map(VisualLine::text).collect::<String>());
    for (_, text) in BLOCKS {
        assert!(extracted.contains(&compact(text)), "{text} in {extracted}");
    }
    assert!(
        !extracted.contains(['?', '\u{FFFD}', '\u{25A1}']),
        "{extracted}"
    );
}
