use weavon_archive::zip::ArchiveWriter;
use weavon_core::CompatMode;
use weavon_scene::{
    Align, BreakKind, Color, ColorRef, Content, Indent, LinkTarget, Orientation, RunKind,
    SectionKind, SignedLength, Space,
};

use super::*;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn two_section_docx() -> Vec<u8> {
    let root = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{REL}/footer" Target="footer1.xml"/><Relationship Id="rId3" Type="{REL}/theme" Target="theme/theme1.xml"/></Relationships>"#
    );
    let styles = format!(
        r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Arial" w:asciiTheme="minorHAnsi"/><w:sz w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:sz w:val="24"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Indented"><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="720"/></w:pPr><w:rPr><w:rFonts w:eastAsia="SimSun"/><w:color w:val="404040"/></w:rPr></w:style></w:styles>"#
    );
    let document = format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Indented"/><w:sectPr><w:footerReference w:type="default" r:id="rId2"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1417" w:right="1134" w:bottom="1134" w:left="1134" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:pPr><w:r><w:t>Quoted</w:t></w:r></w:p><w:p><w:r><w:br w:type="page"/></w:r><w:r><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsiTheme="majorHAnsi"/></w:rPr><w:t>Wide</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/></w:sectPr></w:body></w:document>"#
    );
    let footer = format!(
        r#"<w:ftr xmlns:w="{W}"><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:ftr>"#
    );
    let theme = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme name="Office"><a:majorFont><a:latin typeface="Calibri Light"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#.to_owned();
    let mut zip = ArchiveWriter::new();
    for (name, data) in [
        ("_rels/.rels", root),
        ("word/theme/theme1.xml", theme),
        ("word/_rels/document.xml.rels", rels),
        ("word/document.xml", document),
        ("word/styles.xml", styles),
        ("word/footer1.xml", footer),
    ] {
        zip.write_deflated(name, data.as_bytes()).unwrap();
    }
    zip.finish().unwrap()
}

fn read(mode: CompatMode, capture: bool) -> (Pandoc, Option<Arc<SceneDoc>>) {
    let mut context = Context::pure();
    context.set_compat_mode(mode);
    context.set_capture_scene(capture);
    let doc = read_docx(&two_section_docx(), &ReaderOptions::default(), &mut context).unwrap();
    (doc, context.take_scene())
}

fn word(scene: &SceneDoc, index: usize) -> &weavon_scene::WordSection {
    match &scene.sections()[index].kind {
        SectionKind::Word { section } => section,
        _ => panic!("not a Word section"),
    }
}

fn source(scene: &SceneDoc, block: usize) -> ParaId {
    let node = scene.node(scene.node_ix(block).unwrap());
    scene
        .attach_paras(node.attach.as_ref().unwrap())
        .next()
        .unwrap()
}

#[test]
fn a_page_writer_gets_the_sections_and_formats_of_the_source() {
    let (doc, scene) = read(CompatMode::Native, true);
    assert_eq!(doc.blocks.len(), 3);
    let scene = scene.unwrap();
    assert_eq!(scene.sections().len(), 2);
    let first = word(&scene, 0);
    assert_eq!(first.page.size().width.get(), Length::twips(11_906));
    assert_eq!(first.page.margins().top, SignedLength::twips(1417));
    assert_eq!(first.page.margins().left, Length::twips(1134));
    let footer = first.footers.default.unwrap();
    let page_field = scene.story(footer).items().iter().any(|item| match item {
        Content::Para { para } => scene.para(*para).runs.iter().any(|run| {
            matches!(
                run.kind,
                RunKind::FieldBegin {
                    kind: FieldKind::Page,
                    ..
                }
            )
        }),
        _ => false,
    });
    assert!(page_field);
    let second = word(&scene, 1);
    assert_eq!(second.page.orientation(), Orientation::Landscape);
    assert_eq!(second.footers, first.footers, "the footer carries on");

    let title = scene.para(source(&scene, 0));
    let format = scene.para_format(title.format);
    assert_eq!(format.align, Align::Center);
    assert_eq!(
        format.space_after,
        Space::Abs {
            length: Length::twips(160)
        }
    );
    let run = scene.run_format(title.runs[0].format);
    assert_eq!(run.size.get(), Length::half_points(24));

    let quote = scene.para(source(&scene, 1));
    assert_eq!(
        scene.para_format(quote.format).start,
        Indent::Abs {
            length: SignedLength::twips(720)
        }
    );
    let color = scene.run_format(quote.runs[0].format).color;
    assert_eq!(
        color,
        ColorRef::Rgb {
            color: Color::rgb(0x40, 0x40, 0x40)
        }
    );

    let wide = source(&scene, 2);
    assert!(matches!(
        scene.para(wide).runs[0].kind,
        RunKind::Break {
            kind: BreakKind::Page
        }
    ));
    assert_eq!(scene.para_section(wide), scene.section_id(1));
}

#[test]
fn a_run_gets_the_latin_font_of_its_theme_style_or_rfonts() {
    let (_, scene) = read(CompatMode::Native, true);
    let scene = scene.unwrap();
    let font = |block: usize, run: usize| {
        let para = scene.para(source(&scene, block));
        let ascii = scene.run_format(para.runs[run].format).fonts.ascii;
        scene.font(ascii.unwrap()).name.to_string()
    };
    assert_eq!(
        font(0, 0),
        "Calibri",
        "the minor theme font of the defaults"
    );
    assert_eq!(
        font(1, 0),
        "Calibri",
        "an rFonts with no Latin font keeps it"
    );
    assert_eq!(font(2, 1), "Georgia", "w:ascii comes before w:hAnsiTheme");
}

#[test]
fn the_tree_does_not_change_with_the_layout_model() {
    let (with, _) = read(CompatMode::Native, true);
    let (without, none) = read(CompatMode::Native, false);
    assert_eq!(with, without);
    assert!(none.is_none());
    let (compat, scene) = read(CompatMode::Pandoc, true);
    assert!(scene.is_none(), "compat mode makes no layout model");
    assert_eq!(compat.blocks.len(), 3);
}

fn word_docx(body: &str, styles: &str, numbering: &str) -> Vec<u8> {
    let rels = |parts: &[(&str, &str)]| {
        let rels: String = parts
            .iter()
            .map(|(kind, target)| {
                format!(r#"<Relationship Id="{kind}" Type="{REL}/{kind}" Target="{target}"/>"#)
            })
            .collect();
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#
        )
    };
    let mut zip = ArchiveWriter::new();
    for (name, data) in [
        (
            "_rels/.rels",
            rels(&[("officeDocument", "word/document.xml")]),
        ),
        (
            "word/_rels/document.xml.rels",
            rels(&[("styles", "styles.xml"), ("numbering", "numbering.xml")]),
        ),
        (
            "word/document.xml",
            format!(r#"<w:document xmlns:w="{W}"><w:body>{body}<w:sectPr/></w:body></w:document>"#),
        ),
        (
            "word/styles.xml",
            format!(r#"<w:styles xmlns:w="{W}">{styles}</w:styles>"#),
        ),
        (
            "word/numbering.xml",
            format!(r#"<w:numbering xmlns:w="{W}">{numbering}</w:numbering>"#),
        ),
    ] {
        zip.write_deflated(name, data.as_bytes()).unwrap();
    }
    zip.finish().unwrap()
}

fn read_word(docx: &[u8]) -> (Pandoc, Arc<SceneDoc>) {
    let mut context = Context::pure();
    context.set_compat_mode(CompatMode::Native);
    context.set_capture_scene(true);
    let doc = read_docx(docx, &ReaderOptions::default(), &mut context).unwrap();
    (doc, context.take_scene().unwrap())
}

fn rgb(r: u8, g: u8, b: u8) -> ColorRef {
    ColorRef::Rgb {
        color: Color::rgb(r, g, b),
    }
}

#[test]
fn a_paragraph_gets_its_borders_and_shading() {
    let line = |side: &str, color: &str| {
        format!(r#"<w:{side} w:val="single" w:sz="8" w:space="4" w:color="{color}"/>"#)
    };
    let styles = format!(
        r#"<w:style w:type="paragraph" w:styleId="Boxed"><w:pPr><w:pBdr>{}{}</w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/></w:pPr></w:style>"#,
        line("top", "00FF00"),
        line("left", "0000FF"),
    );
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Boxed"/><w:pBdr>{}<w:left w:val="nil"/>{}</w:pBdr></w:pPr><w:r><w:t>Boxed</w:t></w:r></w:p>"#,
        line("bottom", "FF0000"),
        line("right", "FF0000"),
    );
    let (_, scene) = read_word(&word_docx(&body, &styles, ""));
    let format = scene.para_format(scene.para(source(&scene, 0)).format);
    let line = |border: Option<weavon_scene::Border>| {
        border.map(|border| (border.width, border.space, border.color))
    };
    let red = Some((Length::eighth_points(8), Length::points(4), rgb(255, 0, 0)));
    let green = Some((Length::eighth_points(8), Length::points(4), rgb(0, 255, 0)));
    let borders = format.borders;
    assert_eq!(line(borders.top), green, "the top border of the style");
    assert_eq!(line(borders.bottom), red);
    assert_eq!(line(borders.end), red);
    assert_eq!(
        borders.start, None,
        "a nil side removes the side of the style"
    );
    let fill = format.shading.map(|shading| shading.fill);
    assert_eq!(fill, Some(rgb(255, 255, 0)));
}

#[test]
fn a_list_paragraph_gets_its_label_and_the_indent_of_its_level() {
    let level = |ilvl: u8, format: &str, text: &str, extra: &str| {
        let left = 720 * (u32::from(ilvl) + 1);
        format!(
            r#"<w:lvl w:ilvl="{ilvl}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{text}"/>{extra}<w:pPr><w:ind w:left="{left}" w:hanging="360"/></w:pPr></w:lvl>"#
        )
    };
    let numbering = [
        r#"<w:abstractNum w:abstractNumId="1">"#.to_owned(),
        level(0, "decimal", "%1.", ""),
        level(1, "lowerRoman", "%1.%2)", r#"<w:suff w:val="space"/>"#),
        level(2, "upperLetter", "%3", ""),
        r#"</w:abstractNum><w:abstractNum w:abstractNumId="2">"#.to_owned(),
        level(
            0,
            "bullet",
            "\u{F0B7}",
            r#"<w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr>"#,
        ),
        level(1, "bullet", "o", ""),
        r#"</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num><w:num w:numId="3"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride></w:num>"#.to_owned(),
    ]
    .concat();
    let item = |num: u8, ilvl: u8, text: &str, ind: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{ilvl}"/><w:numId w:val="{num}"/></w:numPr>{ind}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let body = [
        item(1, 0, "One", ""),
        item(1, 1, "Inner", ""),
        item(1, 1, "Inner two", ""),
        item(1, 2, "Deep", ""),
        item(1, 0, "Two", r#"<w:ind w:left="1080"/>"#),
        item(1, 1, "Inner again", ""),
        item(2, 0, "Dot", ""),
        item(2, 1, "Circle", ""),
        item(3, 0, "Five", ""),
        item(0, 0, "Plain", ""),
    ]
    .concat();
    let (_, scene) = read_word(&word_docx(&body, "", &numbering));
    let paras: Vec<&Paragraph> = scene
        .story(scene.body())
        .items()
        .iter()
        .filter_map(|item| match item {
            Content::Para { para } => Some(scene.para(*para)),
            _ => None,
        })
        .collect();
    let labels: Vec<Option<&str>> = paras
        .iter()
        .map(|para| para.list.as_ref().map(|mark| &*mark.text))
        .collect();
    let expected = [
        "1.", "1.i)", "1.ii)", "A", "2.", "2.i)", "\u{2022}", "o", "5.",
    ];
    let expected: Vec<Option<&str>> = expected.into_iter().map(Some).chain([None]).collect();
    assert_eq!(labels, expected);
    let indents: Vec<(Indent, Indent)> = paras
        .iter()
        .map(|para| {
            let format = scene.para_format(para.format);
            (format.start, format.first_line)
        })
        .collect();
    let abs = |twips| Indent::Abs {
        length: SignedLength::twips(twips),
    };
    assert_eq!(indents[1], (abs(1440), abs(-360)), "the indent of level 1");
    assert_eq!(indents[4], (abs(1080), abs(-360)), "a direct indent wins");
    let mark = paras[1].list.as_ref().unwrap();
    let def = scene.list_def(scene.list(mark.list.list).def);
    let suffix = def.levels[usize::from(mark.list.level.get())].suffix;
    assert_eq!(suffix, weavon_scene::LabelSuffix::Space);
}

fn list_paras(scene: &SceneDoc) -> Vec<(Option<&str>, Indent, Indent)> {
    scene
        .story(scene.body())
        .items()
        .iter()
        .filter_map(|item| match item {
            Content::Para { para } => Some(scene.para(*para)),
            _ => None,
        })
        .map(|para| {
            let format = scene.para_format(para.format);
            let label = para.list.as_ref().map(|mark| &*mark.text);
            (label, format.start, format.first_line)
        })
        .collect()
}

fn abs(twips: i32) -> Indent {
    Indent::Abs {
        length: SignedLength::twips(twips),
    }
}

#[test]
fn numbering_of_a_style_comes_before_the_style_and_direct_numbering_after_it() {
    let numbering = r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>"#;
    let styles = r#"<w:style w:type="paragraph" w:styleId="Numbered"><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr><w:ind w:left="1440"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Indented"><w:pPr><w:ind w:left="1440"/></w:pPr></w:style>"#;
    let para = |style: &str, ppr: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>{ppr}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let direct = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#;
    let body = [
        para("Numbered", "", "Style"),
        para("Indented", direct, "Direct"),
        para("Numbered", r#"<w:ind w:left="2160"/>"#, "Own indent"),
    ]
    .concat();
    let (_, scene) = read_word(&word_docx(&body, styles, numbering));
    assert_eq!(
        list_paras(&scene),
        [
            (Some("1."), abs(1440), abs(-360)),
            (Some("2."), abs(720), abs(-360)),
            (Some("3."), abs(2160), abs(-360)),
        ],
        "the style indent wins over its own numbering, a direct numbering wins over the style"
    );
}

#[test]
fn a_legal_level_writes_each_number_of_its_label_in_decimal() {
    let level = |ilvl: u8, format: &str, text: &str, legal: &str| {
        format!(
            r#"<w:lvl w:ilvl="{ilvl}"><w:start w:val="1"/><w:numFmt w:val="{format}"/>{legal}<w:lvlText w:val="{text}"/></w:lvl>"#
        )
    };
    let numbering = [
        r#"<w:abstractNum w:abstractNumId="1">"#.to_owned(),
        level(0, "upperRoman", "Article %1", ""),
        level(1, "lowerRoman", "%1.%2", "<w:isLgl/>"),
        level(2, "none", "%1.%2.%3", "<w:isLgl/>"),
        level(3, "lowerLetter", "(%4)", ""),
        r#"</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>"#.to_owned(),
    ]
    .concat();
    let item = |ilvl: u8| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{ilvl}"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Text</w:t></w:r></w:p>"#
        )
    };
    let body = [0, 0, 1, 2, 3].map(item).concat();
    let (_, scene) = read_word(&word_docx(&body, "", &numbering));
    let labels: Vec<Option<&str>> = list_paras(&scene)
        .into_iter()
        .map(|(label, ..)| label)
        .collect();
    assert_eq!(
        labels,
        [
            Some("Article I"),
            Some("Article II"),
            Some("2.1"),
            Some("2.1."),
            Some("(a)")
        ],
        "a legal level writes the higher levels and its own level in decimal, and a level of the format none stays empty"
    );
}

#[test]
fn a_document_with_no_default_tab_stop_gets_one_every_half_inch() {
    let (_, scene) = read_word(&word_docx("<w:p/>", "", ""));
    assert_eq!(scene.settings().default_tab, Length::twips(720));
}

#[test]
fn each_block_of_a_table_cell_gets_the_format_of_its_word_paragraph() {
    let para = |ppr: &str, text: &str| {
        format!(r#"<w:p><w:pPr>{ppr}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
    };
    let first = para(
        r#"<w:jc w:val="center"/><w:spacing w:after="240"/>"#,
        "First",
    );
    let second = para(
        r#"<w:jc w:val="right"/><w:spacing w:before="120"/>"#,
        "Second",
    );
    let only = para("", "Only");
    let body = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="1800"/><w:gridCol w:w="1800"/></w:tblGrid><w:tr><w:tc>{first}{second}</w:tc><w:tc><w:p/>{only}</w:tc></w:tr></w:tbl>"#
    );
    let (_, scene) = read_word(&word_docx(&body, "", ""));
    let abs = |twips| Space::Abs {
        length: Length::twips(twips),
    };
    let blocks: Vec<_> = scene
        .mirror()
        .iter()
        .filter_map(|node| {
            let Slot::Cell { row, col } = node.slot else {
                return None;
            };
            let para = scene.para(scene.attach_paras(node.attach.as_ref()?).next()?);
            let RunKind::Text { text } = &para.runs.first()?.kind else {
                return None;
            };
            let format = scene.para_format(para.format);
            let place = (row, col, node.index, text.to_string());
            Some((place, format.align, format.space_before, format.space_after))
        })
        .collect();
    let place = |col, index, text: &str| (0, col, index, text.to_owned());
    assert_eq!(
        blocks,
        [
            (place(0, 0, "First"), Align::Center, abs(0), abs(240)),
            (place(0, 1, "Second"), Align::End, abs(120), abs(0)),
            (place(1, 0, "Only"), Align::Start, abs(0), abs(0)),
        ],
        "each block of a cell has its paragraph, and the empty paragraph is left out"
    );
}

#[test]
fn a_paragraph_with_a_bottom_border_is_the_source_of_its_text() {
    let ruled = |run: &str| {
        format!(
            r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="8"/></w:pBdr></w:pPr>{run}</w:p>"#
        )
    };
    let text = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let plain = format!("<w:p>{}</w:p>", text("Plain"));
    let body = format!(
        r#"{}{}{plain}<w:tbl><w:tblGrid><w:gridCol w:w="1800"/></w:tblGrid><w:tr><w:tc>{}{plain}</w:tc></w:tr></w:tbl>"#,
        ruled(&text("Ruled")),
        ruled(""),
        ruled(&text("Cell")),
    );
    let (doc, scene) = read_word(&word_docx(&body, "", ""));
    let rule = Block::HorizontalRule;
    assert_eq!((&doc.blocks[1], &doc.blocks[2]), (&rule, &rule));
    let source_text = |node: &weavon_scene::SourceNode| {
        let paras = scene.attach_paras(node.attach.as_ref()?);
        let texts = paras.flat_map(|para| &scene.para(para).runs);
        let texts = texts.filter_map(|run| match &run.kind {
            RunKind::Text { text } => Some(text.as_str()),
            _ => None,
        });
        Some(texts.collect::<String>())
    };
    let sources: Vec<_> = scene
        .mirror()
        .iter()
        .filter(|node| !matches!(node.attach, Some(Attach::Table { .. })))
        .filter_map(source_text)
        .collect();
    assert_eq!(sources, ["Ruled", "", "Plain", "Cell", "Plain"]);
}

#[test]
fn a_paragraph_gets_the_keep_rules_of_its_style_and_its_own() {
    let styles =
        r#"<w:style w:type="paragraph" w:styleId="Kept"><w:pPr><w:keepNext/></w:pPr></w:style>"#;
    let para = |ppr: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Kept"/>{ppr}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let body = [
        para("", "Style"),
        para(r#"<w:keepLines/>"#, "Both"),
        para(r#"<w:keepNext w:val="0"/>"#, "Neither"),
    ]
    .concat();
    let (_, scene) = read_word(&word_docx(&body, styles, ""));
    let keeps: Vec<(bool, bool)> = (0..3)
        .map(|block| {
            let format = scene.para_format(scene.para(source(&scene, block)).format);
            (format.keep_next, format.keep_lines)
        })
        .collect();
    assert_eq!(keeps, [(true, false), (true, true), (false, false)]);
}

#[test]
fn a_run_inherits_the_last_definition_of_a_style_through_its_parents() {
    let styles = concat!(
        r#"<w:style w:styleId="Base"><w:rPr><w:rFonts w:ascii="OldFont"/></w:rPr></w:style>"#,
        r#"<w:style w:styleId="Base"><w:rPr><w:rFonts w:ascii="NewFont"/></w:rPr></w:style>"#,
        r#"<w:style w:styleId="Mid"><w:basedOn w:val="Base"/></w:style>"#,
        r#"<w:style w:styleId="Leaf"><w:basedOn w:val="Mid"/></w:style>"#,
    );
    let body = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Leaf"/></w:pPr><w:r><w:t>x</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:rFonts w:hAnsi="Georgia" w:eastAsia="MS Mincho"/></w:rPr><w:t>y</w:t></w:r></w:p>"#,
    );
    let (_, scene) = read_word(&word_docx(body, styles, ""));
    let runs = &scene.para(source(&scene, 0)).runs;
    let name = |id: Option<weavon_scene::FontId>| id.map(|id| scene.font(id).name.as_str());
    let f0 = scene.run_format(runs[0].format).fonts;
    let f1 = scene.run_format(runs[1].format).fonts;
    assert_eq!(name(f0.ascii), Some("NewFont"));
    assert_eq!(name(f1.ascii), Some("NewFont"));
    assert_eq!(name(f1.h_ansi), Some("Georgia"));
    assert_eq!(name(f1.east_asia), Some("MS Mincho"));
}

#[test]
fn an_empty_paragraph_has_no_run_or_explicit_font() {
    let (_, scene) = read_word(&word_docx("<w:p/>", "", ""));
    let story = scene.story(scene.story_ids().next().unwrap());
    let Content::Para { para } = story.items()[0] else {
        panic!("expected a paragraph");
    };
    let para = scene.para(para);
    assert!(para.runs.is_empty());
    assert!(scene.run_format(para.mark).fonts.ascii.is_none());
}

#[test]
fn direct_mark_size_and_grid_survive_capture() {
    let body = r#"<w:p><w:pPr><w:snapToGrid w:val="0"/><w:rPr><w:sz w:val="36"/></w:rPr></w:pPr><w:r><w:t>Small</w:t></w:r></w:p><w:p><w:r><w:t>Next</w:t></w:r></w:p><w:sectPr><w:docGrid w:type="lines" w:linePitch="360"/></w:sectPr>"#;
    let (_, scene) = read_word(&word_docx(body, "", ""));
    let first = scene.para(source(&scene, 0));
    let second = scene.para(source(&scene, 1));
    assert!(first.explicit_mark_size && !second.explicit_mark_size);
    assert!(scene.para_format(first.format).ignore_grid);
    assert!(scene.para_format(second.format).widow_control);
    assert_eq!(
        word(&scene, 0).line_grid.unwrap().line_pitch,
        Length::twips(360)
    );
}

#[test]
fn requested_reconstruction_preserves_sections_links_and_refuses_changed_text() {
    use crate::writer::DocxWriter;
    use weavon_core::{BinaryWriter, WriterOptions};
    let (mut doc, scene) = read(CompatMode::Native, true);
    let mut context = Context::pure().with_compat(CompatMode::Native);
    context.set_scene(scene);
    let mut options = WriterOptions::default();
    options
        .variables
        .0
        .insert("docx-reconstruct".into(), weavon_templates::Val::Bool(true));
    let bytes = DocxWriter.write(&doc, &options, &mut context).unwrap();
    let (again, reopened) = read_word(&bytes);
    assert_eq!(again.blocks.len(), doc.blocks.len());
    assert_eq!(reopened.sections().len(), 2);
    assert!(word(&reopened, 0).footers.default.is_some());
    assert!(word(&reopened, 1).page.size().width > word(&reopened, 1).page.size().height);
    assert_eq!(
        reopened.para(source(&reopened, 0)).runs[0].kind,
        RunKind::Text {
            text: "Title".into()
        }
    );
    doc.blocks.pop();
    assert!(DocxWriter.write(&doc, &options, &mut context).is_err());
    context.set_compat_mode(CompatMode::Pandoc);
    let with = DocxWriter.write(&doc, &options, &mut context).unwrap();
    let without = DocxWriter
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap();
    assert_eq!(with, without);
}

#[test]
fn docx_reconstruct_false_never_triggers_scene_reconstruction() {
    use crate::writer::DocxWriter;
    use weavon_core::{BinaryReader, BinaryWriter, WriterOptions};
    let body = r#"<w:p><w:r><w:rPr><w:u w:val="single"/><w:strike/><w:highlight w:val="yellow"/><w:vertAlign w:val="superscript"/></w:rPr><w:t>Styled</w:t></w:r></w:p>"#;
    let source_bytes = word_docx(body, "", "");
    let mut read_ctx = Context::pure().with_compat(CompatMode::Native);
    read_ctx.set_preserve_office_shadow(true);
    read_ctx.set_capture_scene(true);
    let doc = crate::DocxReader
        .read(
            &source_bytes,
            &weavon_core::ReaderOptions::default(),
            &mut read_ctx,
        )
        .unwrap();
    let shadow = read_ctx.office_shadow().cloned();
    let scene = read_ctx.scene().cloned().map(std::sync::Arc::new);
    for val in [
        weavon_templates::Val::Bool(false),
        weavon_templates::Val::Null,
        weavon_templates::Val::text("false"),
        weavon_templates::Val::text("0"),
        weavon_templates::Val::text(""),
    ] {
        let mut ctx = Context::pure().with_compat(CompatMode::Native);
        ctx.set_office_shadow(shadow.clone());
        ctx.set_scene(scene.clone());
        let mut options = WriterOptions::default();
        options.variables.0.insert("docx-reconstruct".into(), val);
        let written = DocxWriter.write(&doc, &options, &mut ctx).unwrap();
        let mut zip = weavon_archive::zip::Archive::open(&written, Default::default()).unwrap();
        let xml = String::from_utf8(zip.read("word/document.xml").unwrap().unwrap()).unwrap();
        assert!(xml.contains(r#"w:u w:val="single""#), "{xml}");
        assert!(xml.contains("<w:strike"), "{xml}");
        assert!(xml.contains(r#"w:highlight w:val="yellow""#), "{xml}");
        assert!(xml.contains(r#"w:vertAlign w:val="superscript""#), "{xml}");
        assert!(ctx.diagnostics().is_empty(), "{:?}", ctx.diagnostics());
    }
}

#[test]
fn reconstruction_preserves_formatting_and_emits_style_loss_for_dropped_props() {
    use crate::writer::DocxWriter;
    use weavon_core::{BinaryWriter, WriterOptions};
    let body = concat!(
        r#"<w:p><w:pPr><w:bidi/><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="7200"/></w:tabs><w:outlineLvl w:val="1"/></w:pPr>"#,
        r#"<w:r><w:rPr><w:sz w:val="24"/><w:szCs w:val="28"/><w:u w:val="single"/><w:strike/><w:highlight w:val="yellow"/>"#,
        r#"<w:vertAlign w:val="superscript"/><w:rtl/><w:kern w:val="24"/><w:lang w:val="en-US" w:bidi="ar-SA"/></w:rPr>"#,
        r#"<w:t>Keep</w:t></w:r></w:p>"#,
    );
    let source_bytes = word_docx(body, "", "");
    let (doc, scene) = read_word(&source_bytes);
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    ctx.set_scene(Some(scene));
    let mut options = WriterOptions::default();
    options
        .variables
        .0
        .insert("docx-reconstruct".into(), weavon_templates::Val::Bool(true));
    let written = DocxWriter.write(&doc, &options, &mut ctx).unwrap();
    let mut zip = weavon_archive::zip::Archive::open(&written, Default::default()).unwrap();
    let xml = String::from_utf8(zip.read("word/document.xml").unwrap().unwrap()).unwrap();
    for needle in [
        "<w:bidi/>",
        r#"<w:tab w:val="right" w:leader="dot" w:pos="7200"/>"#,
        r#"<w:outlineLvl w:val="1"/>"#,
        r#"<w:szCs w:val="28"/>"#,
        r#"<w:u w:val="single""#,
        "<w:strike/>",
        r#"<w:highlight w:val="yellow"/>"#,
        r#"<w:vertAlign w:val="superscript"/>"#,
        "<w:rtl/>",
        r#"<w:kern w:val="24"/>"#,
        r#"w:val="en-US""#,
        r#"w:bidi="ar-SA""#,
    ] {
        assert!(xml.contains(needle), "missing {needle} in {xml}");
    }
    assert!(ctx.diagnostics().is_empty(), "{:?}", ctx.diagnostics());

    for lossy_body in [
        r#"<w:p><w:r><w:rPr><w:position w:val="6"/></w:rPr><w:t>Raised</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:rPr><w:color w:themeColor="accent1"/></w:rPr><w:t>Themed</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:rPr><w:shadow/></w:rPr><w:t>Shadow</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:snapToGrid w:val="0"/></w:pPr><w:r><w:t>NoGrid</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:ind w:leftChars="100"/></w:pPr><w:r><w:t>Chars</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:mirrorIndents/></w:pPr><w:r><w:t>Mirror</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Border</w:t></w:r></w:p><w:sectPr><w:pgBorders><w:top w:val="single" w:sz="4" w:color="000000"/></w:pgBorders></w:sectPr>"#,
    ] {
        let (doc, scene) = read_word(&word_docx(lossy_body, "", ""));
        let mut ctx = Context::pure().with_compat(CompatMode::Native);
        ctx.set_scene(Some(scene));
        let _ = DocxWriter.write(&doc, &options, &mut ctx).unwrap();
        assert!(
            ctx.diagnostics()
                .iter()
                .any(|d| d.code == "docx-reconstructed-style"),
            "expected docx-reconstructed-style for {lossy_body}, got {:?}",
            ctx.diagnostics()
        );
    }
}

#[test]
fn reconstruction_preserves_schema_order_grid_before_links_and_rich_formatting() {
    use crate::writer::DocxWriter;
    use weavon_core::{BinaryWriter, WriterOptions};
    use weavon_scene::{Columns, ThemeColor, VerticalAlign};

    let root = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let rels = format!(
        concat!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
            r#"<Relationship Id="rId1" Type="{REL}/settings" Target="settings.xml"/>"#,
            r#"<Relationship Id="rId2" Type="{REL}/hyperlink" Target="https://example.com/spec" TargetMode="External"/>"#,
            r#"</Relationships>"#,
        ),
        REL = REL,
    );
    let settings = format!(
        r#"<w:settings xmlns:w="{W}"><w:mirrorMargins/><w:defaultTabStop w:val="360"/><w:evenAndOddHeaders/></w:settings>"#
    );
    let document = format!(
        concat!(
            r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>"#,
            r#"<w:p><w:pPr><w:ind w:left="720" w:hanging="360"/><w:contextualSpacing/></w:pPr>"#,
            r#"<w:hyperlink r:id="rId2"><w:r><w:t>Spec</w:t></w:r></w:hyperlink>"#,
            r#"<w:r><w:rPr><w:u w:val="single" w:color="FF0000"/></w:rPr><w:tab/></w:r>"#,
            r#"<w:hyperlink w:anchor="dest"><w:r><w:t>Section</w:t></w:r></w:hyperlink></w:p>"#,
            r#"<w:p><w:r><w:rPr>"#,
            r#"<w:rFonts w:ascii="Calibri" w:hAnsi="Cambria" w:eastAsia="MS Mincho" w:cs="Arial"/>"#,
            r#"<w:emboss/><w:color w:val="2F5496" w:themeColor="accent1" w:themeShade="BF"/>"#,
            r#"<w:w w:val="120"/><w:bdr w:val="single" w:sz="6" w:space="1" w:color="0000FF"/>"#,
            r#"<w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/>"#,
            r#"</w:rPr><w:t>Styled</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:rPr><w:sz w:val="36"/></w:rPr></w:pPr></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:bookmarkStart w:id="15" w:name="dest"/><w:r><w:t>Target</w:t></w:r><w:bookmarkEnd w:id="15"/></w:p>"#,
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="2400"/><w:gridCol w:w="2400"/></w:tblGrid>"#,
            r#"<w:tr><w:tc><w:p><w:r><w:t>A1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B1</w:t></w:r></w:p></w:tc></w:tr>"#,
            r#"<w:tr><w:trPr><w:gridBefore w:val="1"/></w:trPr><w:tc><w:p><w:r><w:t>B2</w:t></w:r></w:p></w:tc></w:tr>"#,
            r#"</w:tbl>"#,
            r#"<w:sectPr><w:pgNumType w:fmt="lowerRoman" w:start="3"/><w:cols w:num="2" w:space="720" w:sep="1"/><w:vAlign w:val="center"/></w:sectPr>"#,
            r#"</w:body></w:document>"#,
        ),
        W = W,
        R = R,
    );
    let mut zip = ArchiveWriter::new();
    for (name, data) in [
        ("_rels/.rels", root),
        ("word/_rels/document.xml.rels", rels),
        ("word/settings.xml", settings),
        ("word/document.xml", document),
    ] {
        zip.write_deflated(name, data.as_bytes()).unwrap();
    }
    let source_bytes = zip.finish().unwrap();

    let (doc, scene) = read_word(&source_bytes);
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    ctx.set_scene(Some(scene));
    let mut options = WriterOptions::default();
    options
        .variables
        .0
        .insert("docx-reconstruct".into(), weavon_templates::Val::Bool(true));
    let written = DocxWriter.write(&doc, &options, &mut ctx).unwrap();
    let mut archive = weavon_archive::zip::Archive::open(&written, Default::default()).unwrap();
    let doc_xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    let settings_xml =
        String::from_utf8(archive.read("word/settings.xml").unwrap().unwrap()).unwrap();

    assert!(
        doc_xml.find("<w:ind").unwrap() < doc_xml.find("<w:contextualSpacing/>").unwrap(),
        "w:ind must precede w:contextualSpacing: {doc_xml}"
    );
    assert!(
        settings_xml.find("<w:defaultTabStop").unwrap()
            < settings_xml.find("<w:evenAndOddHeaders/>").unwrap(),
        "w:defaultTabStop must precede w:evenAndOddHeaders: {settings_xml}"
    );
    assert!(
        doc_xml.contains(r#"<w:gridBefore w:val="1"/>"#),
        "{doc_xml}"
    );

    let (_, reopened) = read_word(&written);
    let story = reopened.story(reopened.body());
    let mut paras = story.items().iter().filter_map(|item| match item {
        Content::Para { para } => Some(reopened.para(*para)),
        _ => None,
    });
    let p0 = paras.next().unwrap();
    assert!(
        p0.runs.iter().any(|r| matches!(
            &r.kind,
            RunKind::HyperlinkStart {
                target: LinkTarget::External { url }
            } if url.as_str() == "https://example.com/spec"
        )),
        "external link target lost: {:?}",
        p0.runs
    );
    assert!(
        p0.runs.iter().any(|r| matches!(
            &r.kind,
            RunKind::HyperlinkStart {
                target: LinkTarget::Bookmark { name }
            } if name.as_str() == "dest"
        )),
        "bookmark link target lost: {:?}",
        p0.runs
    );
    let tab_run = p0
        .runs
        .iter()
        .find(|r| matches!(r.kind, RunKind::Tab))
        .unwrap();
    assert!(
        reopened.run_format(tab_run.format).underline.is_some(),
        "tab underline lost"
    );

    let p1 = paras.next().unwrap();
    let r1 = reopened.run_format(p1.runs[0].format);
    let font_name = |id: Option<weavon_scene::FontId>| id.map(|id| reopened.font(id).name.as_str());
    assert_eq!(font_name(r1.fonts.ascii), Some("Calibri"));
    assert_eq!(font_name(r1.fonts.h_ansi), Some("Cambria"));
    assert_eq!(font_name(r1.fonts.east_asia), Some("MS Mincho"));
    assert_eq!(font_name(r1.fonts.cs), Some("Arial"));
    assert!(r1.emboss);
    assert_eq!(r1.scale, Some(120));
    assert!(r1.border.is_some());
    assert!(r1.shading.is_some());
    assert_eq!(
        r1.color,
        ColorRef::ThemedRgb {
            color: Color::rgb(0x2F, 0x54, 0x96),
            theme: ThemeColor::Accent1,
            tint: u8::MAX,
            shade: 0xBF,
        }
    );

    let p2 = paras.next().unwrap();
    assert!(p2.runs.is_empty());
    assert_eq!(
        reopened.run_format(p2.mark).size.get(),
        Length::half_points(36)
    );

    let target = paras.next().unwrap();
    assert!(
        matches!(&target.runs[..], [start, text, end]
            if matches!(&start.kind, RunKind::BookmarkStart { name } if name.as_str() == "dest")
            && matches!(&text.kind, RunKind::Text { text } if text.as_str() == "Target")
            && matches!(&end.kind, RunKind::BookmarkEnd { name } if name.as_str() == "dest")
        ),
        "{doc_xml}"
    );
    let table_id = story
        .items()
        .iter()
        .find_map(|item| match item {
            Content::Table { table } => Some(*table),
            _ => None,
        })
        .unwrap();
    let table = reopened.table(table_id);
    let b2 = table
        .cells()
        .iter()
        .find(|c| c.row == 1)
        .expect("row 1 cell");
    assert_eq!(b2.col, 1, "gridBefore must keep B2 in column B");

    let sect = word(&reopened, 0);
    assert_eq!(sect.numbering.format.as_deref(), Some("lowerRoman"));
    assert_eq!(sect.numbering.start, Some(3));
    assert_eq!(sect.vertical_align, VerticalAlign::Center);
    assert!(sect.columns.separator);
    assert!(matches!(
        sect.columns.columns,
        Columns::Equal { count, gap } if count.get() == 2 && gap == Length::twips(720)
    ));

    let path = std::env::temp_dir().join(format!(
        "weavon-reconstruct-check-{}.docx",
        std::process::id()
    ));
    std::fs::write(&path, &written).unwrap();
    let checker =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/check_ooxml_package.py");
    let result = std::process::Command::new("python3")
        .arg("-I")
        .arg(&checker)
        .arg(&path)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&path);
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
