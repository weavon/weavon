//! Content of a Word page that the reader gives to the document tree and to
//! the layout model. Each compat text is the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> for the same document.

use std::sync::Arc;
use weavon_scene::SceneContext as _;

use weavon_archive::zip::ArchiveWriter;
use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{CompatMode, Context, Reader, ReaderOptions};
use weavon_scene::{
    Align, Attach, BreakKind, ColorRef, Content, DrawingContent, DrawingPlacement, FieldKind, Fill,
    HAlign, HPos, HRef, Insets, Length, ParaFormat, ParaId, PtabAlign, RowHeight, RunFormat,
    RunKind, SceneDoc, SectionKind, SignedLength, Space, StoryId, TabAlign, TabLeader, TableId,
    VPos, VRef, WordSection,
};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const NAMESPACES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:v="urn:schemas-microsoft-com:vml""#;
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

const PNG: &[u8] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\x0d\x49\x44\x41\x54\x78\xda\x63\xfc\xcf\xc0\x50\x0f\x00\x04\x85\x01\x80\x84\xa9\x8c\x21\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

#[derive(Default)]
struct Docx {
    body: String,
    styles: String,
    settings: String,
    numbering: String,
    /// The type and the content of each header or footer part. The body
    /// names the first one with `rId10`.
    pages: Vec<(&'static str, String)>,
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
        let mut rels = format!(
            r#"<Relationship Id="rId1" Type="{OFFICE}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{OFFICE}/numbering" Target="numbering.xml"/><Relationship Id="rId3" Type="{OFFICE}/image" Target="media/logo.png"/><Relationship Id="rId4" Type="{OFFICE}/settings" Target="settings.xml"/>"#
        );
        let mut parts = Vec::new();
        for (at, (kind, content)) in self.pages.iter().enumerate() {
            let id = at + 10;
            rels += &format!(
                r#"<Relationship Id="rId{id}" Type="{OFFICE}/{kind}" Target="{kind}{at}.xml"/>"#
            );
            let root = if *kind == "header" { "hdr" } else { "ftr" };
            parts.push((
                format!("word/{kind}{at}.xml"),
                format!("<w:{root} {NAMESPACES}>{content}</w:{root}>"),
            ));
            parts.push((
                format!("word/_rels/{kind}{at}.xml.rels"),
                relationships(&format!(
                    r#"<Relationship Id="rId1" Type="{OFFICE}/image" Target="media/logo.png"/><Relationship Id="rId2" Type="{OFFICE}/image" Target="media/none.png"/>"#
                )),
            ));
        }
        parts.extend([
            (
                "_rels/.rels",
                relationships(&format!(
                    r#"<Relationship Id="rId1" Type="{OFFICE}/officeDocument" Target="word/document.xml"/>"#
                )),
            ),
            (
                "word/_rels/document.xml.rels",
                relationships(&rels),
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
                "word/settings.xml",
                format!("<w:settings {NAMESPACES}>{}</w:settings>", self.settings),
            ),
            (
                "word/numbering.xml",
                format!("<w:numbering {NAMESPACES}>{}</w:numbering>", self.numbering),
            ),
        ]
        .map(|(name, data)| (name.to_owned(), data)));
        let mut archive = ArchiveWriter::new();
        archive.write_deflated("word/media/logo.png", PNG)?;
        for (name, data) in parts {
            archive.write_deflated(&name, data.as_bytes())?;
        }
        Ok(archive.finish()?)
    }

    fn read(&self, mode: CompatMode) -> TestResult<(Pandoc, Context)> {
        let Some(Reader::Binary(reader)) = weavon_docx::reader("docx") else {
            return Err("The DOCX reader reads bytes.".into());
        };
        let mut context = Context::pure();
        context.set_compat_mode(mode);
        context.set_capture_scene(true);
        let doc = reader.read(&self.package()?, &ReaderOptions::default(), &mut context)?;
        Ok((doc, context))
    }

    fn texts(&self, mode: CompatMode) -> TestResult<Vec<String>> {
        Ok(self.read(mode)?.0.blocks.iter().map(block_text).collect())
    }

    fn scene(&self) -> TestResult<Arc<SceneDoc>> {
        let scene = self.read(CompatMode::Native)?.1.take_scene();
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
/// page break, `|` for a column break, `#` for a page number, `<`, `=` or `>`
/// for a positional tab, and `[` and `]` around a picture or a text box.
fn page_text(scene: &SceneDoc, para: ParaId) -> String {
    let mut out = String::new();
    for run in &scene.para(para).runs {
        match &run.kind {
            RunKind::Text { text } => out += text,
            RunKind::Break { kind } => {
                out += match kind {
                    BreakKind::Page => "^",
                    BreakKind::Column => "|",
                    _ => "/",
                };
            }
            RunKind::PositionalTab { align, .. } => {
                out += match align {
                    PtabAlign::Center => "=",
                    PtabAlign::Right => ">",
                    _ => "<",
                };
            }
            RunKind::FieldBegin {
                kind: FieldKind::Page,
                ..
            } => out += "#",
            RunKind::Drawing { drawing } => {
                out += "[";
                if let DrawingContent::Picture { src } = &scene.drawing(*drawing).content {
                    out += src;
                }
                if let Some(story) = scene.text_box_story(*drawing) {
                    out += &story_text(scene, story);
                }
                out += "]";
            }
            _ => {}
        }
    }
    out
}

/// The text of each paragraph and table of a story, with `;` after each one.
/// A table has `{` and `}` around its cells.
fn story_text(scene: &SceneDoc, story: StoryId) -> String {
    let items = scene.story(story).items().iter();
    items
        .map(|item| match *item {
            Content::Para { para } => page_text(scene, para) + ";",
            Content::Table { table } => {
                let cells: String = (0..)
                    .map_while(|cell| scene.cell_story(table, cell))
                    .map(|cell| story_text(scene, cell))
                    .collect();
                format!("{{{cells}}};")
            }
            _ => String::new(),
        })
        .collect()
}

fn first_section(scene: &SceneDoc) -> TestResult<&WordSection> {
    match &scene.sections()[0].kind {
        SectionKind::Word { section } => Ok(section),
        other => Err(format!("not a Word section: {other:?}").into()),
    }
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
    assert_eq!(docx.texts(CompatMode::Pandoc)?, ["abc", "def", "gh", "i"]);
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
        docx.texts(CompatMode::Pandoc)?,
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
        ("Wingdings", "\u{F075}", "◆", false),
        ("Wingdings 2", "\u{F097}", "⚫", false),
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
        assert_eq!(docx.texts(CompatMode::Pandoc)?, ["a"], "{font} {label}");
        let scene = docx.scene()?;
        let list = scene.para(paras(&scene, scene.body())[0]).list.clone();
        assert_eq!(
            list.map(|mark| mark.text.to_string()).as_deref(),
            Some(label)
        );
    }
    Ok(())
}

const FOOTER: &str = r#"<w:p><w:r><w:t>Printed</w:t></w:r><w:r><w:ptab w:relativeTo="margin" w:alignment="center" w:leader="none"/></w:r><w:r><w:t>Draft</w:t></w:r><w:r><w:ptab w:relativeTo="margin" w:alignment="right" w:leader="none"/></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>"#;

fn picture(rid: &str) -> String {
    format!(
        r#"<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="{rid}"/></pic:blipFill></pic:pic></a:graphicData></a:graphic>"#
    )
}

fn anchor(attrs: &str, content: &str) -> String {
    format!(
        r#"<w:drawing><wp:anchor {attrs}><wp:positionH relativeFrom="page"><wp:align>right</wp:align></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>-135255</wp:posOffset></wp:positionV><wp:extent cx="2190750" cy="523875"/><wp:wrapNone/>{content}</wp:anchor></w:drawing>"#
    )
}

fn letterhead() -> Docx {
    let text_box = |text: &str| {
        format!("<w:txbxContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:txbxContent>")
    };
    let header = [
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>Acme</w:t></w:r></w:p></w:tc><w:tc><w:p><w:fldSimple w:instr="PAGE"/></w:p></w:tc></w:tr></w:tbl>"#.to_owned(),
        format!("<w:p><w:r><w:t>Logo</w:t></w:r><w:r>{}</w:r></w:p>", anchor(r#"behindDoc="1" relativeHeight="7""#, &picture("rId1"))),
        format!(r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="457200"/>{}</wp:inline></w:drawing></w:r></w:p>"#, picture("rId2")),
        format!(
            r#"<w:p><w:r><mc:AlternateContent><mc:Choice Requires="wps">{}</mc:Choice><mc:Fallback><w:pict><v:shape><v:textbox>{}</v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>"#,
            anchor("", &format!("<a:graphic><a:graphicData><wps:wsp><wps:txbx>{}</wps:txbx></wps:wsp></a:graphicData></a:graphic>", text_box("Confidential"))),
            text_box("Confidential"),
        ),
        r#"<w:p><w:r><w:pict><v:shape style="width:72pt;height:0.5in"><v:imagedata r:id="rId1"/></v:shape></w:pict></w:r></w:p>"#.to_owned(),
    ];
    let mut docx = Docx::body(
        r#"<w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rId10"/><w:footerReference w:type="default" r:id="rId11"/></w:sectPr>"#,
    );
    docx.pages = vec![("header", header.concat()), ("footer", FOOTER.to_owned())];
    docx
}

/// Google Docs writes a tab as a character of the text.
#[test]
fn a_tab_character_in_the_text_is_a_tab() -> TestResult {
    let text = "<w:p><w:r><w:t>Left\tPage </w:t><w:t>\t</w:t><w:t/></w:r></w:p>";
    let mut docx = letterhead();
    docx.pages[0].1 = text.to_owned();
    let scene = docx.scene()?;
    let header = first_section(&scene)?.headers.default.ok_or("no header")?;
    let runs = &scene.para(paras(&scene, header)[0]).runs;
    let kinds: Vec<_> = runs.iter().map(|run| run.kind.clone()).collect();
    let text = |text: &str| RunKind::Text { text: text.into() };
    let tab = || RunKind::Tab;
    let expected = [
        text("Left"),
        tab(),
        text("Page "),
        text(""),
        tab(),
        text(""),
        text(""),
    ];
    assert_eq!(kinds, expected);
    Ok(())
}

#[test]
fn a_header_keeps_its_tables_pictures_and_text_boxes() -> TestResult {
    let (doc, mut context) = letterhead().read(CompatMode::Native)?;
    let texts: Vec<String> = doc.blocks.iter().map(block_text).collect();
    assert_eq!(texts, ["Body"], "the header is not body text");
    let logo = context.media.get("media/logo.png").ok_or("no logo")?;
    assert_eq!(logo.contents, PNG);
    let scene = context.take_scene().ok_or("no scene")?;
    let header = first_section(&scene)?.headers.default.ok_or("no header")?;
    assert_eq!(
        story_text(&scene, header),
        "{Acme;#;};Logo[media/logo.png];;[Confidential;];[media/logo.png];"
    );

    let drawings: Vec<_> = scene.drawing_ids().map(|id| scene.drawing(id)).collect();
    let [logo, _, vml] = drawings.as_slice() else {
        return Err(format!("{drawings:?}").into());
    };
    assert_eq!(logo.extent.width.half_emu(), 2 * 2_190_750);
    assert_eq!(logo.extent.height.half_emu(), 2 * 523_875);
    let DrawingPlacement::Floating { floating } = &logo.placement else {
        return Err(format!("{logo:?}").into());
    };
    let (from, align) = (HRef::Page, HAlign::Right);
    assert_eq!(floating.position.h, HPos::Align { from, align });
    let by = SignedLength::emu(-135_255).ok_or("too far")?;
    let from = VRef::Paragraph;
    assert_eq!(floating.position.v, VPos::Offset { from, by });
    assert_eq!(floating.wrap, weavon_scene::Wrap::None { behind: true });
    assert_eq!(floating.z.relative_height, 7);
    assert_eq!(vml.placement, DrawingPlacement::Inline);
    assert_eq!(vml.extent.width, Length::points(72));
    assert_eq!(vml.extent.height, Length::points(36));
    Ok(())
}

/// The crop of a side is in thousandths of a percent, or a number with `%`. A
/// crop that leaves nothing is not correct, so Word shows the full picture.
#[test]
fn a_picture_keeps_its_crop_in_the_body_and_in_a_header() -> TestResult {
    let inline = |rid: &str, crop: &str| {
        let fill = format!("<a:blip r:embed=\"{rid}\"/><a:srcRect {crop}/>");
        let fill = picture(rid).replace(&format!("<a:blip r:embed=\"{rid}\"/>"), &fill);
        format!("<w:r><w:drawing><wp:inline>{fill}</wp:inline></w:drawing></w:r>")
    };
    let mut docx = letterhead();
    docx.pages[0].1 = format!("<w:p>{}</w:p>", inline("rId1", r#"b="25%""#));
    let body = [
        inline("rId3", ""),
        inline("rId3", r#"l="10000" t="-5000" r="20000""#),
        inline("rId3", r#"l="60000" r="40000""#),
    ];
    docx.body = format!("<w:p>{}</w:p>{}", body.concat(), docx.body);
    let scene = docx.scene()?;
    let crops: Vec<_> = scene
        .drawing_ids()
        .map(|id| {
            let content = &scene.drawing(id).content;
            assert_eq!(content.image_src(), Some(&"media/logo.png".into()));
            let DrawingContent::Shape { format } = content else {
                return None;
            };
            let Some(Fill::Image { image }) = &format.fill else {
                return None;
            };
            let crop = image.crop;
            Some([crop.left(), crop.top(), crop.right(), crop.bottom()].map(|side| side.get()))
        })
        .collect();
    let body = [None, Some([10_000, -5_000, 20_000, 0]), None];
    assert_eq!(crops[..3], body);
    assert_eq!(crops[3..], [Some([0, 0, 0, 25_000])]);
    Ok(())
}

/// The inner group starts at 100, 0 in the outer group and shows its content
/// at half of its size.
#[test]
fn a_header_keeps_each_part_of_a_group() -> TestResult {
    let frame = |x: u32, y: u32, width: u32, height: u32, children: &str| {
        format!(
            r#"<a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{width}" cy="{height}"/>{children}</a:xfrm>"#
        )
    };
    let picture = |id: &str, frame: String| {
        format!(
            r#"<pic:pic><pic:blipFill><a:blip r:embed="{id}"/></pic:blipFill><pic:spPr>{frame}</pic:spPr></pic:pic>"#
        )
    };
    let text_box = |text: &str, frame: String| {
        format!(
            "<wps:wsp><wps:spPr>{frame}</wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:txbxContent></wps:txbx></wps:wsp>"
        )
    };
    let group = |kind: &str, frame: String, content: String| {
        format!("<wpg:{kind}><wpg:grpSpPr>{frame}</wpg:grpSpPr>{content}</wpg:{kind}>")
    };
    let inner = group(
        "grpSp",
        frame(
            100,
            0,
            200,
            100,
            r#"<a:chOff x="1000" y="0"/><a:chExt cx="400" cy="200"/>"#,
        ),
        text_box("Fax", frame(1040, 20, 80, 60, "")) + &picture("rId1", frame(1200, 0, 40, 40, "")),
    );
    let outer = group(
        "wgp",
        frame(
            7,
            7,
            400,
            100,
            r#"<a:chOff x="0" y="0"/><a:chExt cx="400" cy="100"/>"#,
        ),
        text_box("Tel", frame(10, 5, 50, 30, "")) + "<wps:wsp><wps:spPr/></wps:wsp>" + &inner,
    );
    let content = format!("<a:graphic><a:graphicData>{outer}</a:graphicData></a:graphic>");
    let mut docx = letterhead();
    docx.pages[0].1 = format!("<w:p><w:r>{}</w:r></w:p>", anchor("", &content));
    let scene = docx.scene()?;
    let header = first_section(&scene)?.headers.default.ok_or("no header")?;
    assert_eq!(
        story_text(&scene, header),
        "[][Tel;][Fax;][media/logo.png];"
    );

    let mut drawings = scene.drawing_ids();
    let group = drawings.next().ok_or("no group")?;
    assert_eq!(scene.drawing(group).content, DrawingContent::Group);
    let places: Vec<_> = drawings
        .map(|id| scene.drawing(id))
        .map(|part| match part.placement {
            DrawingPlacement::InGroup { group: of, offset } if of == group => [
                offset.width,
                offset.height,
                part.extent.width,
                part.extent.height,
            ]
            .map(|length| length.half_emu() / 2),
            _ => [u64::MAX; 4],
        })
        .collect();
    assert_eq!(
        places,
        [[10, 5, 50, 30], [120, 10, 40, 30], [200, 0, 20, 20]]
    );
    Ok(())
}

#[test]
fn a_footer_keeps_its_positional_tabs() -> TestResult {
    let scene = letterhead().scene()?;
    let footer = first_section(&scene)?.footers.default.ok_or("no footer")?;
    assert_eq!(story_text(&scene, footer), "Printed=Draft>#1;");
    Ok(())
}

/// `TightChild` sets no format. It inherits the formats of `Tight`.
const TABLE_STYLES: &str = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:before="40" w:after="160"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"/><w:style w:type="paragraph" w:styleId="Loose"><w:pPr><w:spacing w:after="300"/></w:pPr></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"/><w:style w:type="table" w:styleId="Tight"><w:basedOn w:val="TableNormal"/><w:pPr><w:spacing w:after="0"/></w:pPr><w:rPr><w:sz w:val="16"/></w:rPr></w:style><w:style w:type="table" w:styleId="TightChild"><w:basedOn w:val="Tight"/></w:style>"#;

fn table_docx(table: &str) -> Docx {
    let mut docx = Docx::body(format!("{table}<w:p><w:r><w:t>after</w:t></w:r></w:p>"));
    docx.styles = TABLE_STYLES.to_owned();
    docx
}

fn first_table(scene: &SceneDoc) -> TestResult<TableId> {
    match scene.node(scene.node_ix(0).ok_or("no block")?).attach {
        Some(Attach::Table { table }) => Ok(table),
        ref other => Err(format!("{other:?}").into()),
    }
}

fn formats(scene: &SceneDoc, para: ParaId) -> (&ParaFormat, &RunFormat) {
    let para = scene.para(para);
    (
        scene.para_format(para.format),
        scene.run_format(para.runs[0].format),
    )
}

#[test]
fn a_cell_paragraph_takes_the_properties_of_the_table_style() -> TestResult {
    let scene = table_docx(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="TightChild"/></w:tblPr><w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:pPr><w:pStyle w:val="Loose"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    )
    .scene()?;
    let body = scene.story(scene.body()).items();
    let [Content::Table { table }, Content::Para { para: after }] = *body else {
        return Err(format!("{body:?}").into());
    };
    let cell = |at| -> TestResult<ParaId> {
        let story = scene.cell_story(table, at).ok_or("no cell")?;
        Ok(paras(&scene, story)[0])
    };
    let after_and_size = |para| {
        let (para, run) = formats(&scene, para);
        (para.space_before, para.space_after, run.size.get())
    };
    let space = |twips| Space::Abs {
        length: Length::twips(twips),
    };
    let size = Length::half_points;
    assert_eq!(after_and_size(cell(0)?), (space(40), space(0), size(16)));
    assert_eq!(
        after_and_size(cell(1)?),
        (space(40), space(300), size(16)),
        "the paragraph style comes after the table style"
    );
    assert_eq!(after_and_size(after), (space(40), space(160), size(22)));
    Ok(())
}

#[test]
fn a_table_keeps_its_row_rules_indent_and_cell_margins() -> TestResult {
    let cell = |props: &str| {
        format!("<w:tc><w:tcPr>{props}</w:tcPr><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc>")
    };
    let row = |props: &str, cells: &str| format!("<w:tr><w:trPr>{props}</w:trPr>{cells}</w:tr>");
    let table = [
        r#"<w:tbl><w:tblPr><w:tblInd w:w="-108" w:type="dxa"/><w:tblCellMar><w:top w:w="20" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="4500"/></w:tblGrid>"#.to_owned(),
        row(
            r#"<w:cantSplit/><w:trHeight w:val="400"/><w:tblHeader/>"#,
            &cell(r#"<w:tcMar><w:left w:w="0" w:type="dxa"/></w:tcMar>"#),
        ),
        row(r#"<w:cantSplit w:val="0"/><w:trHeight w:val="500" w:hRule="exact"/><w:hidden/>"#, &cell("")),
        row(r#"<w:trHeight w:val="500" w:hRule="auto"/>"#, &cell("")),
        "</w:tbl>".to_owned(),
    ]
    .concat();
    let scene = table_docx(&table).scene()?;
    let table = scene.table(first_table(&scene)?);
    assert_eq!(table.format().indent, SignedLength::twips(-216));
    let rows = table.rows().iter();
    let rows: Vec<_> = rows
        .map(|row| (row.height, row.header, row.cant_split, row.hidden))
        .collect();
    let length = Length::twips;
    let at_least = RowHeight::AtLeast {
        length: length(400),
    };
    let exact = RowHeight::Exact {
        length: length(500),
    };
    assert_eq!(
        rows,
        [
            (at_least, true, true, false),
            (exact, false, false, true),
            (RowHeight::Auto, false, false, false),
        ]
    );
    let mut margins = Insets::default();
    margins.top = Length::twips(20);
    margins.end = Length::twips(108);
    assert_eq!(table.cells()[0].format.margins, Some(margins));
    assert_eq!(table.cells()[1].format.margins, None);
    Ok(())
}

/// Word 2010 puts the text of the first cell at the indent, and Word 2013 puts
/// the edge of the table there.
#[test]
fn a_table_keeps_its_alignment_and_the_place_of_its_edge() -> TestResult {
    let place = |props: &str, mode: &str| -> TestResult<(Align, SignedLength)> {
        let table = format!(
            r#"<w:tbl><w:tblPr>{props}<w:tblCellMar><w:left w:w="100" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="4500"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#
        );
        let mut docx = table_docx(&table);
        docx.settings = mode.to_owned();
        let scene = docx.scene()?;
        let format = scene.table(first_table(&scene)?).format();
        Ok((format.align, format.indent))
    };
    let mode = |value: u32| {
        format!(
            r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{value}"/></w:compat>"#
        )
    };
    let indent = r#"<w:tblInd w:w="300" w:type="dxa"/>"#;
    let twips = SignedLength::twips;
    assert_eq!(place(indent, &mode(15))?, (Align::Start, twips(300)));
    assert_eq!(place(indent, &mode(14))?, (Align::Start, twips(200)));
    assert_eq!(place("", "")?, (Align::Start, twips(-100)));
    let aligned = |value| format!(r#"<w:jc w:val="{value}"/>"#);
    for (value, align) in [
        ("left", Align::Start),
        ("center", Align::Center),
        ("right", Align::End),
        ("end", Align::End),
    ] {
        assert_eq!(place(&aligned(value), &mode(15))?.0, align, "{value}");
    }
    Ok(())
}

#[test]
fn a_paragraph_adds_and_removes_the_tab_stops_of_its_style() -> TestResult {
    let mut docx = Docx::body(
        r#"<w:p><w:pPr><w:pStyle w:val="Header"/><w:tabs><w:tab w:val="clear" w:pos="4680"/><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
    );
    docx.styles = r#"<w:style w:type="paragraph" w:styleId="Header"><w:pPr><w:tabs><w:tab w:val="center" w:pos="4680"/><w:tab w:val="right" w:leader="dot" w:pos="9360"/></w:tabs></w:pPr></w:style>"#.to_owned();
    let scene = docx.scene()?;
    let (format, _) = formats(&scene, paras(&scene, scene.body())[0]);
    let stops: Vec<_> = format
        .tabs
        .get()
        .iter()
        .map(|stop| (stop.pos, stop.align, stop.leader))
        .collect();
    assert_eq!(
        stops,
        [
            (SignedLength::twips(720), TabAlign::Start, TabLeader::None),
            (SignedLength::twips(9360), TabAlign::End, TabLeader::Dot),
        ]
    );
    Ok(())
}

#[test]
fn a_cell_takes_the_conditional_format_of_its_place_in_the_table() -> TestResult {
    let region = |kind: &str, fill: &str, props: &str| {
        format!(
            r#"<w:tblStylePr w:type="{kind}">{props}<w:tcPr><w:tcBorders><w:bottom w:val="single" w:sz="8" w:color="{fill}"/></w:tcBorders><w:shd w:val="clear" w:color="auto" w:fill="{fill}"/></w:tcPr></w:tblStylePr>"#
        )
    };
    let styles = [
        r#"<w:style w:type="table" w:styleId="Bands"><w:pPr><w:spacing w:after="0"/></w:pPr>"#
            .to_owned(),
        region("band1Horz", "0000AA", ""),
        region("band2Horz", "0000BB", ""),
        region("firstCol", "0000CC", ""),
        region(
            "firstRow",
            "0000DD",
            r#"<w:pPr><w:jc w:val="center"/></w:pPr><w:rPr><w:b/></w:rPr>"#,
        ),
        region("lastRow", "0000EE", ""),
        "</w:style>".to_owned(),
    ]
    .concat();
    let cell = |props: &str| {
        format!("<w:tc><w:tcPr>{props}</w:tcPr><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc>")
    };
    let row = |last: &str| format!("<w:tr>{}{}</w:tr>", cell(""), cell(last));
    let plain = r#"<w:shd w:val="clear" w:color="auto" w:fill="auto"/><w:tcBorders><w:bottom w:val="nil"/></w:tcBorders>"#;
    let table = |look: &str| {
        let rows = [row(""), row(""), row(""), row(plain)].concat();
        let mut docx = Docx::body(format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="Bands"/>{look}</w:tblPr><w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>{rows}</w:tbl>"#
        ));
        docx.styles = styles.clone();
        docx
    };
    let blue = |fill: Option<ColorRef>| match fill {
        Some(ColorRef::Rgb { color }) => format!("{:X}", color.b),
        _ => "-".to_owned(),
    };
    let fills_and_lines = |scene: &SceneDoc| -> TestResult<(Vec<String>, Vec<String>)> {
        let cells = scene.table(first_table(scene)?).cells().iter();
        Ok(cells
            .map(|cell| {
                let format = &cell.format;
                (
                    blue(format.shading.map(|shading| shading.fill)),
                    blue(format.borders.bottom.map(|line| line.color)),
                )
            })
            .unzip())
    };

    let look = r#"<w:tblLook w:firstRow="1" w:lastRow="0" w:firstColumn="1" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/>"#;
    let scene = table(look).scene()?;
    let (fills, lines) = fills_and_lines(&scene)?;
    assert_eq!(fills, ["CC", "DD", "CC", "AA", "CC", "BB", "CC", "-"]);
    // The bottom line of the first column is only below its last cell.
    assert_eq!(lines, ["DD", "DD", "AA", "AA", "BB", "BB", "CC", "-"]);
    let head = scene.cell_story(first_table(&scene)?, 1).ok_or("no cell")?;
    let (para, run) = formats(&scene, paras(&scene, head)[0]);
    assert!(run.bold && para.align == Align::Center, "{para:?} {run:?}");
    let body = scene.cell_story(first_table(&scene)?, 3).ok_or("no cell")?;
    let (para, run) = formats(&scene, paras(&scene, body)[0]);
    assert!(!run.bold && para.align == Align::Start, "{para:?} {run:?}");

    let no_bands = table(r#"<w:tblLook w:val="0240"/>"#).scene()?;
    let last_row = ["-", "-", "-", "-", "-", "-", "EE", "-"];
    let (fills, lines) = fills_and_lines(&no_bands)?;
    assert_eq!(fills, last_row);
    assert_eq!(lines, last_row);
    Ok(())
}

/// The tree has no block for a paragraph with no text and no picture.
#[test]
fn a_paragraph_with_no_text_does_not_hide_the_format_of_the_others() -> TestResult {
    let content = |numbered: &str| {
        let para = |content: &str| format!("<w:p>{numbered}{content}</w:p>");
        [
            para("<w:r><w:t>one</w:t></w:r>"),
            para(""),
            para(r#"<w:r><w:br/><w:t xml:space="preserve"> </w:t></w:r>"#),
            para(&format!(
                r#"<w:r><w:drawing><wp:inline><wp:extent cx="9" cy="9"/>{}</wp:inline></w:drawing></w:r>"#,
                picture("rId3")
            )),
            para("<w:r><w:t>\u{a0}</w:t></w:r>"),
            para("<w:r><w:t>two</w:t></w:r>"),
        ]
        .concat()
    };
    let numbered = r#"<w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>"#;
    let mut docx = Docx::body(format!(
        r#"{}<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4500"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>"#,
        content(numbered),
        content("")
    ));
    docx.numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#.to_owned();
    let scene = docx.scene()?;
    let sources: Vec<String> = scene
        .mirror()
        .iter()
        .filter_map(|node| node.attach.as_ref())
        .flat_map(|attach| scene.attach_paras(attach))
        .map(|para| page_text(&scene, para))
        .collect();
    assert_eq!(
        sources,
        [["one", "[media/logo.png]", "\u{a0}", "two"]; 2].concat()
    );
    Ok(())
}

#[test]
fn a_list_uses_the_levels_that_replace_the_levels_of_its_definition() -> TestResult {
    let para = |num: u32| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num}"/></w:numPr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#
        )
    };
    let mut docx = Docx::body([1, 2, 2, 1].map(para).concat());
    docx.numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:lvl w:ilvl="0"><w:start w:val="3"/><w:numFmt w:val="upperLetter"/><w:lvlText w:val="%1)"/></w:lvl></w:lvlOverride></w:num>"#.to_owned();
    let scene = docx.scene()?;
    let labels: Vec<_> = paras(&scene, scene.body())
        .into_iter()
        .filter_map(|para| scene.para(para).list.as_ref())
        .map(|mark| mark.text.to_string())
        .collect();
    assert_eq!(labels, ["1.", "C)", "D)", "2."]);
    Ok(())
}

#[test]
fn a_drop_cap_frame_does_not_give_its_font_size_to_the_merged_body_paragraph() -> TestResult {
    let direct = concat!(
        r#"<w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="3"/></w:pPr>"#,
        r#"<w:r><w:rPr><w:sz w:val="116"/></w:rPr><w:t>O</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>nce upon a time.</w:t></w:r></w:p>"#,
    );
    let styled = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="DropCap"/></w:pPr>"#,
        r#"<w:r><w:rPr><w:sz w:val="116"/></w:rPr><w:t>T</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>his styled drop cap merges too.</w:t></w:r></w:p>"#,
    );
    let canceled = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="DropCap"/><w:framePr w:dropCap="none"/></w:pPr>"#,
        r#"<w:r><w:rPr><w:sz w:val="116"/></w:rPr><w:t>C</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>anceled drop cap stays separate.</w:t></w:r></w:p>"#,
    );
    let mut docx = Docx::body(format!("{direct}{styled}{canceled}"));
    docx.styles = concat!(
        r#"<w:style w:type="paragraph" w:styleId="DropCap">"#,
        r#"<w:pPr><w:framePr w:dropCap="margin" w:lines="2"/></w:pPr>"#,
        r#"</w:style>"#,
    )
    .to_owned();
    let scene = docx.scene()?;
    for (block_idx, expected_text, expected_hp) in [
        (0, "nce upon a time.", 22),
        (1, "his styled drop cap merges too.", 22),
        (2, "C", 116),
        (3, "anceled drop cap stays separate.", 22),
    ] {
        let node = scene.node(scene.node_ix(block_idx).ok_or("missing block")?);
        let attach = node.attach.as_ref().ok_or("missing attach")?;
        let para_id = scene.attach_paras(attach).next().ok_or("missing para")?;
        let para = scene.para(para_id);
        let text = page_text(&scene, para_id);
        assert_eq!(
            text, expected_text,
            "block {block_idx} attached wrong paragraph"
        );
        let first_run = para.runs.first().ok_or("missing run")?;
        assert_eq!(
            scene.run_format(first_run.format).size.get(),
            Length::half_points(expected_hp),
            "block {block_idx} got unexpected run size"
        );
    }
    Ok(())
}

#[test]
fn a_word_table_applies_default_cell_margins_nil_clear_and_row_exceptions() -> TestResult {
    let bare = concat!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Bare</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let scene = table_docx(bare).scene()?;
    let margins = scene.table(first_table(&scene)?).format().cell_margins;
    assert_eq!(
        [margins.top, margins.start, margins.bottom, margins.end],
        [0, 108, 0, 108].map(Length::twips),
        "omitted tblCellMar must inherit Word TableNormal 108 dxa start/end"
    );

    let cleared = concat!(
        r#"<w:tbl><w:tblPr><w:tblCellMar>"#,
        r#"<w:left w:w="200" w:type="dxa"/><w:right w:w="200" w:type="dxa"/>"#,
        r#"</w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid>"#,
        r#"<w:tr><w:tblPrEx><w:tblCellMar><w:top w:w="120" w:type="dxa"/></w:tblCellMar></w:tblPrEx>"#,
        r#"<w:tc><w:tcPr><w:tcMar><w:left w:type="nil"/></w:tcMar></w:tcPr>"#,
        r#"<w:p><w:r><w:t>Cleared</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let scene = table_docx(cleared).scene()?;
    let cell_mar = scene.table(first_table(&scene)?).cells()[0]
        .format
        .margins
        .ok_or("missing cell margins")?;
    assert_eq!(
        [cell_mar.top, cell_mar.start, cell_mar.bottom, cell_mar.end],
        [120, 0, 0, 200].map(Length::twips),
        "tcMar nil must clear inherited left margin and inherit tblPrEx top"
    );
    Ok(())
}
