use super::*;

#[test]
fn native_docx_emits_rtl_bidi_table_and_complex_script_styles() {
    use weavon_ast::{
        Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Meta, MetaValue, Pandoc,
        Row, Table, TableBody, TableFoot, TableHead,
    };
    use weavon_core::CompatMode;

    let mut meta = Meta::default();
    meta.0.insert(
        "title".into(),
        MetaValue::MetaInlines(vec![Inline::Str("تقرير".into())]),
    );
    meta.0.insert(
        "author".into(),
        MetaValue::MetaInlines(vec![Inline::Str("أحمد".into())]),
    );
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ar".into()));
    meta.0
        .insert("dir".into(), MetaValue::MetaString("rtl".into()));

    let cell = |text: &str| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
    };
    let table = Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
        ]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![cell("أ"), cell("ب")],
            }],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: vec![],
            body: vec![Row {
                attr: Attr::default(),
                cells: vec![cell("1"), cell("2")],
            }],
        }],
        foot: TableFoot::default(),
    };
    let doc = Pandoc {
        meta,
        blocks: vec![
            Block::header(1, Attr::default(), vec![Inline::Str("مقدمة".into())]),
            Block::Para(vec![Inline::Str("مرحبا".into())]),
            Block::Table(Box::new(table)),
        ],
    };

    let bytes = super::super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Native),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    let styles = String::from_utf8(archive.read("word/styles.xml").unwrap().unwrap()).unwrap();

    assert!(
        xml.contains(r#"<w:pStyle w:val="Title" /><w:bidi />"#),
        "Title paragraph must carry w:bidi: {xml}"
    );
    assert!(
        xml.contains(r#"<w:pStyle w:val="Author" /><w:bidi />"#),
        "Author paragraph must carry w:bidi: {xml}"
    );
    assert!(
        xml.contains(r#"<w:pStyle w:val="Heading1" /><w:bidi />"#),
        "Heading1 paragraph must carry w:bidi: {xml}"
    );
    assert!(xml.contains("<w:rtl />"), "RTL runs must emit w:rtl: {xml}");
    assert!(
        xml.contains("<w:bidiVisual />"),
        "RTL table must emit w:bidiVisual: {xml}"
    );
    assert!(
        xml.contains(r#"<w:lang w:val="ar" w:bidi="ar" />"#),
        "Arabic runs must set w:bidi on w:lang: {xml}"
    );
    assert!(styles.contains("<w:szCs "), "{styles}");
    assert!(styles.contains("<w:bCs />"), "{styles}");
    assert!(styles.contains(r#"w:eastAsia="Calibri""#), "{styles}");
    assert!(styles.contains(r#"w:cs="Calibri""#), "{styles}");

    // Compat mode must remain unchanged for <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> parity.
    let compat_bytes = super::super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Pandoc),
        )
        .unwrap();
    let mut compat_archive = weavon_archive::zip::Archive::open(
        &compat_bytes,
        weavon_archive::zip::ArchiveLimits::default(),
    )
    .unwrap();
    let compat_xml =
        String::from_utf8(compat_archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(!compat_xml.contains("<w:bidiVisual />"), "{compat_xml}");
    assert!(!compat_xml.contains(r#"w:bidi="ar""#), "{compat_xml}");
}

#[test]
fn native_docx_handles_heading_rtl_attr_cjk_lang_and_hangul_jamo() {
    use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc};
    use weavon_core::CompatMode;

    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    let nfd_korean = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{116E}\u{11A8}\u{110B}\u{1165}";
    let doc = Pandoc {
        meta,
        blocks: vec![
            Block::header(
                1,
                Attr::new("", vec![], vec![("dir".into(), "rtl".into())]),
                vec![Inline::Str("عنوان".into())],
            ),
            Block::Para(vec![Inline::Str(nfd_korean.into())]),
        ],
    };

    let bytes = super::super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Native),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(
        xml.contains(r#"<w:pStyle w:val="Heading1" /><w:bidi />"#),
        "RTL heading attribute must emit w:bidi: {xml}"
    );
    assert!(
        xml.contains(r#"<w:lang w:val="zh-CN" w:eastAsia="zh-CN" />"#),
        "CJK lang must emit w:eastAsia: {xml}"
    );
    assert!(
        xml.contains(r#"<w:rFonts w:hint="eastAsia" />"#),
        "Hangul Jamo NFD text must emit eastAsia font hint: {xml}"
    );
}

#[test]
fn compat_docx_does_not_split_hangul_jamo_runs() {
    use weavon_ast::{Block, Inline, Meta, Pandoc};
    use weavon_core::CompatMode;

    let text = "abc \u{1112}\u{1161}\u{11AB} xyz";
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(vec![Inline::Str(text.into())])],
    };

    let bytes = super::super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Pandoc),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(
        !xml.contains(r#"w:hint="eastAsia""#),
        "compat mode must not split Hangul Jamo into eastAsia run: {xml}"
    );
    assert!(
        xml.contains(&format!(r#"<w:t xml:space="preserve">{text}</w:t>"#)),
        "compat mode must preserve single run for Hangul Jamo text: {xml}"
    );
}

#[test]
fn native_docx_rtl_does_not_mark_strongly_ltr_runs_rtl() {
    use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc};
    use weavon_core::CompatMode;

    let mut meta = Meta::default();
    meta.0
        .insert("dir".into(), MetaValue::MetaString("rtl".into()));
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ar".into()));
    let doc = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![
            Inline::Str("مرحبا".into()),
            Inline::Space,
            Inline::Str("hello".into()),
            Inline::Space,
            Inline::Str("عالم".into()),
            Inline::Space,
            Inline::span(
                Attr::new("", vec![], vec![("dir".into(), "rtl".into())]),
                vec![Inline::Str("123".into())],
            ),
        ])],
    };

    let bytes = super::super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Native),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();

    assert!(
        xml.contains("<w:bidi />"),
        "RTL paragraph must keep w:bidi: {xml}"
    );
    // Extract each `<w:r>...</w:r>` run and verify `<w:rtl />` compliance.
    let runs: Vec<&str> = xml.split("<w:r>").skip(1).collect();
    let arabic_run = runs
        .iter()
        .find(|r| r.contains("مرحبا"))
        .copied()
        .unwrap_or("");
    let english_run = runs
        .iter()
        .find(|r| r.contains("hello"))
        .copied()
        .unwrap_or("");
    let digits_span_run = runs
        .iter()
        .find(|r| r.contains("123"))
        .copied()
        .unwrap_or("");
    assert!(
        arabic_run.contains("<w:rtl />"),
        "Arabic run must carry w:rtl: {arabic_run}"
    );
    assert!(
        !english_run.contains("<w:rtl />"),
        "Strongly LTR English run must not carry w:rtl: {english_run}"
    );
    assert!(
        digits_span_run.contains("<w:rtl />"),
        "Neutral-only explicit dir=\"rtl\" span must carry w:rtl: {digits_span_run}"
    );
}

#[test]
fn native_docx_propagates_rtl_table_dir_to_above_and_below_captions() {
    use weavon_ast::{
        Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Meta, Pandoc, Row, Table,
        TableBody, TableFoot, TableHead,
    };
    use weavon_core::{CaptionPosition, CompatMode};

    let cell = |text: &str| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
    };
    let table = Table {
        attr: Attr::new("", vec![], vec![("dir".into(), "rtl".into())]),
        caption: Caption {
            short: None,
            long: vec![Block::Plain(vec![Inline::Str("عنوان الجدول".into())])],
        },
        col_specs: vec![ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        }]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![cell("عمود")],
            }],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: vec![],
            body: vec![Row {
                attr: Attr::default(),
                cells: vec![cell("قيمة")],
            }],
        }],
        foot: TableFoot::default(),
    };
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Table(Box::new(table))],
    };

    for position in [CaptionPosition::CaptionAbove, CaptionPosition::CaptionBelow] {
        let mut opts = WriterOptions::default();
        opts.table_caption_position = position;
        let bytes = super::super::DocxWriter
            .write(
                &doc,
                &opts,
                &mut Context::pure().with_compat(CompatMode::Native),
            )
            .unwrap();
        let mut archive = weavon_archive::zip::Archive::open(
            &bytes,
            weavon_archive::zip::ArchiveLimits::default(),
        )
        .unwrap();
        let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
        assert!(
            xml.contains(r#"<w:pStyle w:val="TableCaption" /><w:bidi />"#),
            "RTL table caption ({position:?}) must carry w:bidi: {xml}"
        );
        let cap_para = xml
            .split("<w:p>")
            .skip(1)
            .find(|p| p.contains("عنوان الجدول"))
            .unwrap_or("");
        assert!(
            cap_para.contains("<w:rtl />"),
            "RTL Arabic table caption ({position:?}) must carry w:rtl: {cap_para}"
        );
    }
}

#[test]
fn compat_docx_japanese_kana_run_splitting_matches_pandoc() {
    use weavon_ast::{Block, Inline, Meta, Pandoc};
    use weavon_core::CompatMode;

    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> only emits `w:hint="eastAsia"` for CJK Unified Ideographs /
    // Fullwidth / Compatibility ranges, not Hiragana, Katakana, or CJK punctuation.
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(vec![
            Inline::Str("これはテストです。This".into()),
            Inline::Space,
            Inline::Str("is".into()),
            Inline::Space,
            Inline::Str("a".into()),
            Inline::Space,
            Inline::Str("test.".into()),
            Inline::Space,
            Inline::Str("日本語".into()),
        ])],
    };

    let bytes = super::super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Pandoc),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(
        xml.contains(r#"<w:t xml:space="preserve">これはテストです。This is a test. </w:t>"#),
        "compat mode must keep Hiragana/Katakana + Latin in one run like Pandoc: {xml}"
    );
    assert!(
        xml.contains(
            r#"<w:rPr><w:rFonts w:hint="eastAsia" /></w:rPr><w:t xml:space="preserve">日本語</w:t>"#
        ),
        "compat mode must emit eastAsia hint for Kanji run: {xml}"
    );

    // `split_equation_number` handles both `\tag{1}` (with parens) and `\tag*{1}` (without).
    use super::super::inlines::split_equation_number;
    assert_eq!(
        split_equation_number(r"a = b \tag{1}"),
        Some(("a = b", std::borrow::Cow::Owned("(1)".into())))
    );
    assert_eq!(
        split_equation_number(r"a = b \tag*{*}"),
        Some(("a = b", std::borrow::Cow::Borrowed("*")))
    );
}

#[test]
fn compat_docx_dir_rtl_emits_rtl_on_body_and_footnote_runs() {
    use weavon_ast::{Block, Inline, Meta, MetaValue, Pandoc};
    use weavon_core::CompatMode;

    let mut meta = Meta::default();
    meta.0
        .insert("dir".into(), MetaValue::MetaString("rtl".into()));
    let doc = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![
            Inline::Str("x".into()),
            Inline::Note(vec![Block::Para(vec![Inline::Str("n".into())])]),
        ])],
    };

    let bytes = super::super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Pandoc),
        )
        .unwrap();
    let doc_xml = document_xml(&bytes, "word/document.xml");
    let fn_xml = document_xml(&bytes, "word/footnotes.xml");
    let rtl_count = doc_xml.matches("<w:rtl />").count() + fn_xml.matches("<w:rtl />").count();
    assert_eq!(rtl_count, 3, "doc={doc_xml}\nfn={fn_xml}");
}
