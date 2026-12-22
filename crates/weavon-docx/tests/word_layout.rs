//! Content of a Word page that the reader gives to the document tree and to
//! the layout model. Each compat text is the output of
//! <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for the same document.

use std::sync::Arc;

use weavon_archive::zip::ArchiveWriter;
use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{CompatMode, Context, Reader, ReaderOptions};
use weavon_scene::{BreakKind, Content, ParaId, RunKind, SceneDoc, StoryId};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const NAMESPACES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// A package with a main part and the parts that it needs.
#[derive(Default)]
struct Docx {
    body: String,
    styles: String,
    numbering: String,
}

impl Docx {
    fn body(body: impl Into<String>) -> Self {
        Self {
            body: body.into(),
            ..Self::default()
        }
    }

    fn package(&self) -> TestResult<Vec<u8>> {
        let relationships =
            |items: &str| format!(r#"<Relationships xmlns="{PACKAGE}">{items}</Relationships>"#);
        let parts = [
            (
                "_rels/.rels",
                relationships(&format!(
                    r#"<Relationship Id="rId1" Type="{OFFICE}/officeDocument" Target="word/document.xml"/>"#
                )),
            ),
            (
                "word/_rels/document.xml.rels",
                relationships(&format!(
                    r#"<Relationship Id="rId1" Type="{OFFICE}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{OFFICE}/numbering" Target="numbering.xml"/>"#
                )),
            ),
            (
                "word/document.xml",
                format!(
                    "<w:document {NAMESPACES}><w:body>{}</w:body></w:document>",
                    self.body
                ),
            ),
            (
                "word/styles.xml",
                format!("<w:styles {NAMESPACES}>{}</w:styles>", self.styles),
            ),
            (
                "word/numbering.xml",
                format!("<w:numbering {NAMESPACES}>{}</w:numbering>", self.numbering),
            ),
        ];
        let mut archive = ArchiveWriter::new();
        for (name, data) in parts {
            archive.write_deflated(name, data.as_bytes())?;
        }
        Ok(archive.finish()?)
    }

    fn read(&self, mode: CompatMode) -> TestResult<(Pandoc, Option<Arc<SceneDoc>>)> {
        let Some(Reader::Binary(reader)) = weavon_docx::reader("docx") else {
            return Err("The DOCX reader reads bytes.".into());
        };
        let mut context = Context::pure();
        context.set_compat_mode(mode);
        context.set_capture_scene(true);
        let doc = reader.read(&self.package()?, &ReaderOptions::default(), &mut context)?;
        Ok((doc, context.scene.take()))
    }

    fn texts(&self, mode: CompatMode) -> TestResult<Vec<String>> {
        Ok(self.read(mode)?.0.blocks.iter().map(block_text).collect())
    }

    fn scene(&self) -> TestResult<Arc<SceneDoc>> {
        let scene = self.read(CompatMode::Native)?.1;
        Ok(scene.ok_or("Native mode fills the layout model.")?)
    }
}

/// The text of a block, with `/` for a line break.
fn block_text(block: &Block) -> String {
    match block {
        Block::Para(items) | Block::Plain(items) => inline_text(items),
        Block::Header(header) => inline_text(&header.2),
        Block::BulletList(items) => items.iter().flatten().map(block_text).collect(),
        other => format!("{other:?}"),
    }
}

fn inline_text(items: &[Inline]) -> String {
    items
        .iter()
        .map(|item| match item {
            Inline::Str(text) => text.to_string(),
            Inline::Space | Inline::SoftBreak => " ".to_owned(),
            Inline::LineBreak => "/".to_owned(),
            Inline::Link(link) => inline_text(&link.1),
            other => format!("{other:?}"),
        })
        .collect()
}

fn paras(scene: &SceneDoc, story: StoryId) -> Vec<ParaId> {
    let items = scene.story(story).items().iter();
    items
        .filter_map(|item| match item {
            Content::Para { para } => Some(*para),
            _ => None,
        })
        .collect()
}

/// The text of a paragraph on a page, with `/` for a line break, `^` for a
/// page break and `|` for a column break.
fn page_text(scene: &SceneDoc, para: ParaId) -> String {
    let runs = scene.para(para).runs.iter();
    runs.map(|run| match &run.kind {
        RunKind::Text { text } => text.to_string(),
        RunKind::Break { kind } => match kind {
            BreakKind::Page => "^",
            BreakKind::Column => "|",
            _ => "/",
        }
        .to_owned(),
        other => format!("{other:?}"),
    })
    .collect()
}

fn body_texts(scene: &SceneDoc) -> Vec<String> {
    let paras = paras(scene, scene.body());
    paras.iter().map(|para| page_text(scene, *para)).collect()
}

fn run(fonts: &str, text: &str) -> String {
    format!(r#"<w:r><w:rPr>{fonts}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn fonts(name: &str) -> String {
    format!(r#"<w:rFonts w:ascii="{name}" w:hAnsi="{name}"/>"#)
}

#[test]
fn a_break_outside_a_run_breaks_the_line_only_in_native_mode() -> TestResult {
    let docx = Docx::body(concat!(
        "<w:p><w:r><w:t>a</w:t></w:r><w:br/><w:r><w:t>b</w:t></w:r><w:cr/><w:r><w:t>c</w:t></w:r></w:p>",
        r#"<w:p><w:r><w:t>d</w:t></w:r><w:br w:type="page"/><w:r><w:t>e</w:t></w:r><w:br w:type="column"/><w:r><w:t>f</w:t></w:r></w:p>"#,
        r#"<w:p><w:hyperlink w:anchor="x"><w:r><w:t>g</w:t></w:r><w:br/><w:r><w:t>h</w:t></w:r></w:hyperlink></w:p>"#,
        "<w:p><w:br/><w:r><w:t>i</w:t></w:r><w:br/></w:p>",
    ));
    assert_eq!(
        docx.texts(CompatMode::Native)?,
        ["a/b/c", "d/e/f", "g/h", "i"]
    );
    assert_eq!(
        docx.texts(CompatMode::Pandoc3_14)?,
        ["abc", "def", "gh", "i"]
    );
    assert_eq!(
        body_texts(&*docx.scene()?),
        ["a/b/c", "d^e|f", "g/h", "/i/"]
    );
    Ok(())
}

#[test]
fn text_in_a_symbol_font_reads_as_the_symbols_that_word_shows() -> TestResult {
    let para = |runs: String| format!("<w:p>{runs}</w:p>");
    let mut docx = Docx::body(
        [
            run(&fonts("Wingdings"), "\u{F0D8}\u{F0A7}\u{F0FE}n"),
            run(&fonts("Wingdings 2"), "\u{F052}\u{F0A3}"),
            run(&fonts("Wingdings 3"), "\u{F07D}\u{F0CA}"),
            run(&fonts("Webdings"), "\u{F061}\u{F063}"),
            run(&fonts("Symbol"), "\u{F0B7}\u{F061}D\u{F0D3}"),
            run(&fonts("Arial"), "\u{F0B7}n"),
            run(&fonts("wingdings"), "\u{F0D8}n"),
            run(r#"<w:rStyle w:val="Marks"/>"#, "n\u{F0D8}"),
            r#"<w:r><w:t>&#xF0B7;n</w:t></w:r>"#.to_owned(),
            r#"<w:r><w:sym w:font="Wingdings" w:char="F0E0"/><w:sym w:font="Webdings" w:char="67"/><w:sym w:font="Arial" w:char="2022"/></w:r>"#.to_owned(),
        ]
        .map(para)
        .concat(),
    );
    docx.styles = format!(
        r#"<w:style w:type="character" w:styleId="Marks"><w:name w:val="Marks"/><w:rPr>{}</w:rPr></w:style>"#,
        fonts("Wingdings")
    );
    let native = [
        "➢▪☑■",
        "☑☐",
        "▸⮩",
        "✔□",
        "•αΔ©",
        "•n",
        "➢■",
        "■➢",
        "•n",
        "→■•",
    ];
    assert_eq!(docx.texts(CompatMode::Native)?, native);
    assert_eq!(body_texts(&*docx.scene()?), native);
    assert_eq!(
        docx.texts(CompatMode::Pandoc3_14)?,
        [
            "⮚▪🗹■",
            "☑⬜",
            "🞂⮩",
            "✔□",
            "•α∆\u{F6D9}",
            "\u{F0B7}n",
            "\u{F0D8}n",
            "n\u{F0D8}",
            "\u{F0B7}n",
            "🡪■",
        ]
    );
    Ok(())
}

#[test]
fn a_symbol_font_bullet_gives_the_label_that_word_shows() -> TestResult {
    let bullets = [
        ("Wingdings", "\u{F0A7}", "▪", false),
        ("Wingdings", "\u{F0D8}", "➢", false),
        ("Wingdings", "\u{F076}", "❖", false),
        ("Wingdings", "\u{F06E}", "■", false),
        ("Wingdings", "\u{F0A8}", "☐", true),
        ("Wingdings 3", "\u{F07D}", "▸", false),
        ("Symbol", "\u{F0B7}", "•", false),
        ("Courier New", "o", "o", false),
        ("Tahoma", "\u{F0B7}", "•", false),
    ];
    for (font, code, label, is_task) in bullets {
        let mut docx = Docx::body(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
        );
        docx.numbering = format!(
            r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="{code}"/><w:rPr>{}</w:rPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
            fonts(font)
        );
        let task = if is_task { "☐ a" } else { "a" };
        assert_eq!(docx.texts(CompatMode::Native)?, [task], "{font} {label}");
        assert_eq!(docx.texts(CompatMode::Pandoc3_14)?, ["a"], "{font} {label}");
        let scene = docx.scene()?;
        let list = scene.para(paras(&scene, scene.body())[0]).list.clone();
        assert_eq!(
            list.map(|mark| mark.text.to_string()).as_deref(),
            Some(label)
        );
    }
    Ok(())
}
