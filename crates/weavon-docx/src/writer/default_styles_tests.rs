use std::collections::BTreeSet;

use weavon_archive::xml::XmlElement;
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Meta, MetaValue, Pandoc, Row,
    Table, TableBody,
};
use weavon_core::{BinaryWriter, CompatMode, Context, WriterOptions};

struct Parts {
    document: String,
    footnotes: String,
    styles: String,
}

fn write(blocks: Vec<Block>, mode: CompatMode) -> Parts {
    let mut context = Context::pure();
    context.set_compat_mode(mode);
    let mut meta = Meta::default();
    meta.0.insert(
        "title".into(),
        MetaValue::MetaInlines(vec![Inline::Str("T".into())]),
    );
    let doc = Pandoc { meta, blocks };
    let bytes = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let mut part = |name| String::from_utf8(archive.read(name).unwrap().unwrap()).unwrap();
    Parts {
        document: part("word/document.xml"),
        footnotes: part("word/footnotes.xml"),
        styles: part("word/styles.xml"),
    }
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn sample() -> Vec<Block> {
    let entry = Block::div(
        Attr::new("ref-a", vec!["csl-entry".into()], Vec::new()),
        vec![para("Smith, J. 2020.")],
    );
    vec![
        Block::header(1, Attr::default(), vec![Inline::Str("H1".into())]),
        Block::header(2, Attr::default(), vec![Inline::Str("H2".into())]),
        Block::header(3, Attr::default(), vec![Inline::Str("H3".into())]),
        Block::Para(vec![
            Inline::Str("Body".into()),
            Inline::Note(vec![para("Note."), Block::BlockQuote(vec![para("Quote.")])]),
        ]),
        Block::Table(Box::new(Table {
            caption: Caption {
                short: None,
                long: vec![Block::Plain(vec![Inline::Str("Cap".into())])],
            },
            col_specs: vec![ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            }]
            .into(),
            bodies: vec![TableBody {
                body: vec![Row {
                    cells: vec![Cell {
                        content: vec![Block::Plain(vec![Inline::Str("1".into())])],
                        ..Cell::default()
                    }],
                    ..Row::default()
                }],
                ..TableBody::default()
            }],
            ..Table::default()
        })),
        Block::div(
            Attr::new("refs", vec!["references".into()], Vec::new()),
            vec![entry],
        ),
    ]
}

fn values(xml: &str, prefix: &str) -> BTreeSet<String> {
    xml.split(prefix)
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_owned)
        .collect()
}

fn style<'a>(styles: &'a str, id: &str) -> &'a str {
    let start = styles
        .find(&format!(r#"w:styleId="{id}""#))
        .unwrap_or_else(|| panic!("no style {id}"));
    let rest = &styles[start..];
    &rest[..rest.find("</w:style>").unwrap()]
}

#[test]
fn each_style_that_the_package_names_is_defined() {
    for mode in [CompatMode::Pandoc, CompatMode::Native] {
        let parts = write(sample(), mode);
        let defined = values(&parts.styles, r#"w:styleId=""#);
        let mut used = BTreeSet::new();
        for part in [&parts.document, &parts.footnotes] {
            for element in ["pStyle", "rStyle", "tblStyle"] {
                used.extend(values(part, &format!(r#"<w:{element} w:val=""#)));
            }
        }
        for element in ["basedOn", "link", "next"] {
            used.extend(values(&parts.styles, &format!(r#"<w:{element} w:val=""#)));
        }
        let missing: Vec<_> = used.difference(&defined).collect();
        assert!(missing.is_empty(), "{mode:?}: {missing:?}");
    }
}

#[test]
fn compat_headings_and_title_use_the_sizes_of_pandoc() {
    let styles = write(sample(), CompatMode::Pandoc).styles;
    for (id, half_points) in [
        ("Title", 56),
        ("Heading1", 40),
        ("Heading2", 32),
        ("Heading3", 28),
    ] {
        let element = style(&styles, id);
        assert!(
            element.contains(&format!(r#"<w:sz w:val="{half_points}" />"#)),
            "{element}"
        );
        assert!(!element.contains("<w:b />"), "{element}");
    }
}

#[test]
fn compat_defines_the_style_ids_of_the_pandoc_default() {
    let styles = write(Vec::new(), CompatMode::Pandoc).styles;
    let mut ids = vec![
        "Bibliography".to_owned(),
        "Caption".into(),
        "FootnoteBlockText".into(),
        "DefaultParagraphFont".into(),
        "TitleChar".into(),
        "SubtitleChar".into(),
    ];
    ids.extend((1..=9).map(|level| format!("Heading{level}Char")));
    for id in ids {
        style(&styles, &id);
    }
}

#[test]
fn a_block_quote_in_a_note_uses_the_footnote_block_style_in_compat_mode() {
    let note = vec![Block::Para(vec![Inline::Note(vec![
        para("Note."),
        Block::BlockQuote(vec![para("Quote.")]),
    ])])];
    let compat = write(note.clone(), CompatMode::Pandoc).footnotes;
    assert!(
        compat.contains(r#"<w:pStyle w:val="FootnoteBlockText" />"#),
        "{compat}"
    );
    assert!(
        !compat.contains(r#"<w:pStyle w:val="BlockText" />"#),
        "{compat}"
    );
    let native = write(note, CompatMode::Native).footnotes;
    assert!(
        native.contains(r#"<w:pStyle w:val="BlockText" />"#),
        "{native}"
    );
}

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const COLUMNS: [&str; 11] = [
    "type", "size", "font", "colour", "bold", "italic", "before", "after", "line", "jc", "ind",
];
/// The defaults of `WORD_DEFAULTS` in `tools/default_style_values.py`.
const WORD_DEFAULTS: [(&str, &str); 10] = [
    ("size", "20"),
    ("font", "-"),
    ("colour", "000000"),
    ("bold", "0"),
    ("italic", "0"),
    ("before", "0"),
    ("after", "0"),
    ("line", "240"),
    ("jc", "left"),
    ("ind", "-"),
];

type Values = std::collections::BTreeMap<&'static str, String>;

fn run_values(values: &mut Values, rpr: Option<&XmlElement>) {
    let Some(rpr) = rpr else { return };
    if let Some(size) = rpr.child(W, "sz").and_then(|e| e.attr(W, "val")) {
        values.insert("size", size.to_owned());
    }
    if let Some(fonts) = rpr.child(W, "rFonts") {
        if fonts.attr(W, "asciiTheme").is_some() {
            values.insert("font", "theme".into());
        } else if let Some(font) = fonts.attr(W, "ascii") {
            values.insert("font", font.to_owned());
        }
    }
    if let Some(colour) = rpr.child(W, "color") {
        let value = if colour.attr(W, "themeColor").is_some() {
            "theme".to_owned()
        } else {
            colour.attr(W, "val").unwrap_or("-").to_uppercase()
        };
        values.insert("colour", value);
    }
    for (key, tag) in [("bold", "b"), ("italic", "i")] {
        if let Some(element) = rpr.child(W, tag) {
            let off = matches!(element.attr(W, "val"), Some("0" | "false" | "off"));
            values.insert(key, if off { "0" } else { "1" }.into());
        }
    }
}

fn paragraph_values(values: &mut Values, ppr: Option<&XmlElement>) {
    let Some(ppr) = ppr else { return };
    if let Some(spacing) = ppr.child(W, "spacing") {
        for key in ["before", "after", "line"] {
            if let Some(value) = spacing.attr(W, key) {
                values.insert(key, value.to_owned());
            }
        }
    }
    if let Some(jc) = ppr.child(W, "jc").and_then(|e| e.attr(W, "val")) {
        values.insert("jc", jc.to_owned());
    }
    if let Some(ind) = ppr.child(W, "ind") {
        let parts: Vec<String> = ["left", "right", "firstLine", "hanging"]
            .into_iter()
            .filter_map(|key| ind.attr(W, key).map(|value| format!("{key}={value}")))
            .collect();
        values.insert("ind", parts.join(","));
    }
}

fn effective_values(styles_xml: &str) -> std::collections::BTreeMap<String, Values> {
    let doc = weavon_archive::xml::parse(
        styles_xml,
        &weavon_archive::xml::XmlLimits::default(),
        weavon_archive::xml::XmlOptions::default(),
    )
    .unwrap();
    let mut defaults: Values = WORD_DEFAULTS
        .iter()
        .map(|(key, value)| (*key, (*value).to_owned()))
        .collect();
    if let Some(doc_defaults) = doc.root.child(W, "docDefaults") {
        let rpr = doc_defaults
            .child(W, "rPrDefault")
            .and_then(|e| e.child(W, "rPr"));
        let ppr = doc_defaults
            .child(W, "pPrDefault")
            .and_then(|e| e.child(W, "pPr"));
        run_values(&mut defaults, rpr);
        paragraph_values(&mut defaults, ppr);
    }
    let styles: std::collections::HashMap<&str, &XmlElement> = doc
        .root
        .children_local("style")
        .filter_map(|style| Some((style.attr(W, "styleId")?, style)))
        .collect();
    fn resolve(
        id: &str,
        styles: &std::collections::HashMap<&str, &XmlElement>,
        defaults: &Values,
        depth: usize,
    ) -> Values {
        let style = styles[id];
        let parent = style.child(W, "basedOn").and_then(|e| e.attr(W, "val"));
        let mut values = match parent {
            Some(parent) if styles.contains_key(parent) && depth < 20 => {
                resolve(parent, styles, defaults, depth + 1)
            }
            _ => defaults.clone(),
        };
        run_values(&mut values, style.child(W, "rPr"));
        paragraph_values(&mut values, style.child(W, "pPr"));
        values.insert("type", style.attr(W, "type").unwrap_or("-").to_owned());
        values
    }
    styles
        .keys()
        .map(|id| (id.to_string(), resolve(id, &styles, &defaults, 0)))
        .collect()
}

#[test]
fn compat_default_style_values_match_pandoc() {
    let expected = include_str!("../../tests/data/pandoc-default-style-values.tsv");
    let actual = effective_values(&write(Vec::new(), CompatMode::Pandoc).styles);
    let mut lines = expected.lines().filter(|line| !line.starts_with('#'));
    assert_eq!(
        lines
            .next()
            .unwrap()
            .split('\t')
            .skip(1)
            .collect::<Vec<_>>(),
        COLUMNS
    );
    let mut differences = Vec::new();
    for line in lines {
        let mut cells = line.split('\t');
        let id = cells.next().unwrap();
        let Some(values) = actual.get(id) else {
            differences.push(format!("{id}: not defined"));
            continue;
        };
        for (column, expected) in COLUMNS.iter().zip(cells) {
            if values[column] != expected {
                differences.push(format!(
                    "{id} {column}: Pandoc {expected}, Weavon {}",
                    values[column]
                ));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

fn styles_with_lang(lang: &str, reference: Option<&[u8]>) -> String {
    let host = weavon_core::PureHost {
        files: reference
            .map(|bytes| ("ref.docx".into(), bytes.to_vec()))
            .into_iter()
            .collect(),
        ..weavon_core::PureHost::default()
    };
    let mut context = Context::new(Box::new(host));
    context.set_compat_mode(CompatMode::Pandoc);
    let mut options = WriterOptions::default();
    if reference.is_some() {
        options.reference_doc = Some("ref.docx".into());
    }
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString(lang.into()));
    let doc = Pandoc {
        meta,
        blocks: Vec::new(),
    };
    let bytes = super::DocxWriter
        .write(&doc, &options, &mut context)
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    String::from_utf8(archive.read("word/styles.xml").unwrap().unwrap()).unwrap()
}

fn default_language(styles: &str) -> &str {
    let defaults = &styles[..styles.find("</w:docDefaults>").unwrap()];
    let start = defaults.find("<w:lang ").unwrap();
    let rest = &defaults[start..];
    &rest[..rest.find("/>").unwrap() + 2]
}

#[test]
fn compat_default_language_follows_the_lang_field_as_pandoc_does() {
    let full = styles_with_lang("", None);
    let reference = super::DocxWriter
        .write(
            &Pandoc::default(),
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
    let only_val = super::tests::replace_entry(
        &reference,
        "word/styles.xml",
        &full.replace(r#" w:eastAsia="zh-CN" w:bidi="ar-SA""#, ""),
    );
    let cases = [
        (
            "",
            r#"w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "en-US",
        ),
        (
            "de-DE",
            r#"w:val="de-DE" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "de-DE",
        ),
        (
            "EN-gb",
            r#"w:val="en-GB" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "en-GB",
        ),
        (
            " en ",
            r#"w:val="en" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "en",
        ),
        (
            "fr_ca",
            r#"w:val="fr-CA" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "fr-CA",
        ),
        (
            "en-US-x-Twain",
            r#"w:val="en-US-x-twain" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "en-US-x-twain",
        ),
        (
            "en-x-a\"b",
            r#"w:val="en-x" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "en-x",
        ),
        (
            "fr-x-a&b",
            r#"w:val="fr-x" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "fr-x",
        ),
        (
            "fr-\u{e7}",
            r#"w:val="fr" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "fr",
        ),
        (
            "en-US-POSIX",
            r#"w:val="en-US-posix" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "en-US-posix",
        ),
        (
            "sgn-BE-FR",
            r#"w:val="sgn-BE" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "sgn-BE",
        ),
        (
            "zh-yue",
            r#"w:val="zh-yue" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "zh-yue",
        ),
        (
            "fa",
            r#"w:val="fa" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "fa",
        ),
        (
            "ar-EG",
            r#"w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-EG""#,
            "en-US",
        ),
        (
            "he",
            r#"w:val="en-US" w:eastAsia="zh-CN" w:bidi="he""#,
            "en-US",
        ),
        (
            "ja",
            r#"w:val="en-US" w:eastAsia="ja" w:bidi="ar-SA""#,
            "en-US",
        ),
        (
            "zh-Hant-TW-x-a-b",
            r#"w:val="en-US" w:eastAsia="zh-Hant-TW-x-a-b" w:bidi="ar-SA""#,
            "en-US",
        ),
        (
            "x-foo",
            r#"w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "en-US",
        ),
        (
            "de DE",
            r#"w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "en-US",
        ),
        (
            "fr--CA",
            r#"w:val="fr" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "fr",
        ),
        (
            "abcdefghi",
            r#"w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "en-US",
        ),
        (
            "a&b",
            r#"w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-SA""#,
            "en-US",
        ),
    ];
    for (lang, doc_defaults_attributes, only_val_tag) in cases {
        let expected = format!("<w:lang {doc_defaults_attributes} />");
        assert_eq!(
            default_language(&styles_with_lang(lang, None)),
            expected,
            "{lang}"
        );
        assert_eq!(
            default_language(&styles_with_lang(lang, Some(&reference))),
            expected,
            "{lang} with a reference document"
        );
        assert_eq!(
            default_language(&styles_with_lang(lang, Some(&only_val))),
            format!(r#"<w:lang w:val="{only_val_tag}" />"#),
            "{lang} with a reference document that has only w:val"
        );
    }
}
