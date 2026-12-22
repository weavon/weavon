use std::collections::BTreeSet;

use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_ast::{
    Attr, Block, Caption, Cell, Inline, ListAttributes, MetaValue, Pandoc, Row, Target,
};
use weavon_core::{CompatMode, Context, Error, Result, WriterOptions};

use super::package::{write_odt, zip_error};
use super::resources::DEFAULT_TEXT_WIDTH;

fn part(bytes: &[u8], name: &str) -> Result<String> {
    let mut zip = Archive::open(bytes, ArchiveLimits::default()).map_err(zip_error)?;
    let part = zip
        .read(name)
        .map_err(zip_error)?
        .ok_or_else(|| Error::App(format!("Missing {name}").into()))?;
    String::from_utf8(part).map_err(|error| Error::App(error.to_string().into()))
}

fn values<'a>(xml: &'a str, attribute: &str) -> BTreeSet<&'a str> {
    xml.split(attribute)
        .skip(1)
        .filter_map(|rest| rest.strip_prefix("=\"")?.split('"').next())
        .filter(|value| !value.is_empty())
        .collect()
}

fn style<'a>(styles: &'a str, name: &str) -> &'a str {
    styles
        .split("<style:style ")
        .find(|style| style.starts_with(&format!("style:name=\"{name}\"")))
        .unwrap_or_default()
}

fn inches(value: &str) -> f64 {
    value
        .strip_suffix("cm")
        .and_then(|number| number.parse::<f64>().ok())
        .unwrap_or_default()
        / 2.54
}

fn each_block() -> Pandoc {
    let text = |text: &str| vec![Inline::Str(text.into())];
    let para = |words: &str| Block::Para(text(words));
    let row = |label: &str| Row {
        cells: vec![Cell {
            content: vec![Block::Plain(text(label))],
            ..Cell::default()
        }],
        ..Row::default()
    };
    let mut blocks: Vec<Block> = (1..=6)
        .map(|level| Block::header(level, Attr::default(), text("Heading")))
        .collect();
    blocks.extend([
        para("First"),
        Block::Para(vec![
            Inline::Strong(text("strong")),
            Inline::Emph(text("emphasis")),
            Inline::Strikeout(text("struck")),
            Inline::Superscript(text("up")),
            Inline::Subscript(text("down")),
            Inline::code(Attr::default(), "code".into()),
            Inline::link(
                Attr::default(),
                text("link"),
                Target::new("https://a.org", ""),
            ),
            Inline::Note(vec![para("note")]),
        ]),
        Block::BlockQuote(vec![para("quote")]),
        Block::code_block(Attr::default(), "code".into()),
        Block::BulletList(vec![vec![Block::Plain(text("tight"))]]),
        Block::BulletList(vec![vec![para("loose"), para("loose")]]),
        Block::ordered_list(
            ListAttributes::default(),
            vec![vec![Block::Plain(text("tight"))]],
        ),
        Block::DefinitionList(vec![(text("term"), vec![vec![para("definition")]])]),
        Block::HorizontalRule,
        Block::Table(Box::new(weavon_ast::Table {
            caption: Caption {
                long: vec![Block::Plain(text("caption"))],
                ..Caption::default()
            },
            col_specs: vec![weavon_ast::ColSpec::default()],
            head: weavon_ast::TableHead {
                rows: vec![row("head")],
                ..weavon_ast::TableHead::default()
            },
            bodies: vec![weavon_ast::TableBody {
                body: vec![row("body")],
                ..weavon_ast::TableBody::default()
            }],
            ..weavon_ast::Table::default()
        })),
    ]);
    Pandoc {
        blocks,
        ..Pandoc::default()
    }
}

#[test]
fn default_styles_define_each_style_that_the_writer_uses() -> Result<()> {
    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        let mut context = Context::pure();
        context.set_compat_mode(mode);
        let odt = write_odt(&each_block(), &WriterOptions::default(), &mut context)?;
        let content = part(&odt, "content.xml")?;
        let styles = part(&odt, "styles.xml")?;
        assert!(!styles.contains("{{"), "{mode:?}");
        let both = content + &styles;
        let defined = values(&both, "style:name");
        for reference in [
            "text:style-name",
            "table:style-name",
            "style:parent-style-name",
            "style:next-style-name",
            "style:list-style-name",
            "style:page-layout-name",
        ] {
            let used = values(&both, reference);
            let missing: Vec<_> = used.difference(&defined).collect();
            assert!(missing.is_empty(), "{mode:?} {reference}: {missing:?}");
        }
    }
    Ok(())
}

#[test]
fn default_headings_get_smaller_with_each_level() -> Result<()> {
    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        let mut context = Context::pure();
        context.set_compat_mode(mode);
        let odt = write_odt(&Pandoc::default(), &WriterOptions::default(), &mut context)?;
        let styles = part(&odt, "styles.xml")?;
        let mut larger = f64::INFINITY;
        for name in ["Title", "Heading_20_1", "Heading_20_2", "Heading_20_3"] {
            let size = values(style(&styles, name), "fo:font-size")
                .first()
                .and_then(|size| size.strip_suffix("pt")?.parse::<f64>().ok())
                .unwrap_or_default();
            assert!(size > 11.0 && size < larger, "{mode:?} {name}: {size}");
            larger = size;
        }
    }
    Ok(())
}

#[test]
fn default_page_has_the_text_width_of_percentage_sizes() -> Result<()> {
    let odt = write_odt(
        &Pandoc::default(),
        &WriterOptions::default(),
        &mut Context::pure(),
    )?;
    let styles = part(&odt, "styles.xml")?;
    let page = styles
        .split("<style:page-layout-properties ")
        .nth(1)
        .unwrap_or_default();
    let length = |name: &str| inches(values(page, name).first().copied().unwrap_or_default());
    let width = length("fo:page-width") - length("fo:margin-left") - length("fo:margin-right");
    assert!((width - DEFAULT_TEXT_WIDTH).abs() < 0.01, "{width}");
    Ok(())
}

#[test]
fn native_mode_omits_the_country_of_a_language_without_a_region() -> Result<()> {
    let mut doc = Pandoc::default();
    let lang = MetaValue::MetaString("ja".into());
    doc.meta.0.insert("lang".into(), lang);
    let mut context = Context::pure();
    context.set_compat_mode(CompatMode::Native);
    let odt = write_odt(&doc, &WriterOptions::default(), &mut context)?;
    let styles = part(&odt, "styles.xml")?;
    assert!(styles.contains(r#"fo:language="ja""#), "{styles}");
    assert!(!styles.contains("fo:country"), "{styles}");
    Ok(())
}
