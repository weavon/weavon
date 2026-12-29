//! Reference files for the tests of `--like`.

use weavon_scene_docx::*;

use crate::common::*;

pub(crate) const NAMES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

pub(crate) const NORMAL: &str = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi" w:eastAsiaTheme="minorEastAsia" w:cstheme="minorBidi"/><w:sz w:val="22"/><w:lang w:val="fr-FR"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/></w:style>"#;

pub(crate) const THEME: &str = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Brand"><a:themeElements><a:fontScheme name="Brand"><a:majorFont><a:latin typeface="Georgia"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Verdana"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#;

/// The parts of a reference file, as text.
#[derive(Default)]
pub(crate) struct Reference {
    pub(crate) styles: String,
    pub(crate) body: String,
    pub(crate) numbering: Option<String>,
    pub(crate) settings: Option<String>,
    /// The default is [`THEME`].
    pub(crate) theme: Option<String>,
    pub(crate) headers: Vec<(&'static str, String)>,
}

impl Reference {
    pub(crate) fn read(&self) -> Result<StyleProfile, LikeError> {
        let wrap = |root: &str, xml: &str| format!("<w:{root} {NAMES}>{xml}</w:{root}>");
        let styles = wrap("styles", &format!("{NORMAL}{}", self.styles));
        let document = wrap("document", &format!("<w:body>{}</w:body>", self.body));
        let numbering = self.numbering.as_ref().map(|xml| wrap("numbering", xml));
        let settings = self.settings.as_ref().map(|xml| wrap("settings", xml));
        let headers: Vec<(&str, String)> = self
            .headers
            .iter()
            .map(|(id, xml)| {
                let footer = self.body.contains(&format!(
                    r#"<w:footerReference w:type="default" r:id="{id}""#
                ));
                (*id, wrap(if footer { "ftr" } else { "hdr" }, xml))
            })
            .collect();
        StyleProfile::read(&LikeSource {
            styles: &styles,
            document: &document,
            theme: Some(self.theme.as_deref().unwrap_or(THEME)),
            numbering: numbering.as_deref(),
            settings: settings.as_deref(),
            headers: headers
                .iter()
                .map(|(id, xml)| StoryPart {
                    relationship: id,
                    xml,
                    images: vec![("rId1", PNG)],
                })
                .collect(),
        })
    }

    pub(crate) fn profile(&self) -> StyleProfile {
        self.read().expect("the reference is a Word file")
    }
}

/// A paragraph of a reference with direct formats.
pub(crate) fn p(para: &str, run: &str, text: &str) -> String {
    format!("<w:p><w:pPr>{para}</w:pPr><w:r><w:rPr>{run}</w:rPr><w:t>{text}</w:t></w:r></w:p>")
}

pub(crate) fn style(id: &str, name: &str, rest: &str) -> String {
    format!(
        r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/>{rest}</w:style>"#
    )
}

/// A reference that has its look in its styles.
pub(crate) fn styled() -> Reference {
    Reference {
        styles: [
            style(
                "Titre1",
                "heading 1",
                r#"<w:next w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="480" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/><w:b/><w:color w:val="8A1538" w:themeColor="accent1"/><w:sz w:val="36"/></w:rPr>"#,
            ),
            style(
                "Titre2",
                "heading 2",
                r#"<w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:color w:val="8A1538"/><w:sz w:val="28"/></w:rPr>"#,
            ),
            style(
                "Corps",
                "Body Text",
                r#"<w:pPr><w:spacing w:after="200" w:line="320" w:lineRule="auto"/><w:jc w:val="both"/></w:pPr>"#,
            ),
        ]
        .concat(),
        body: [
            p(r#"<w:pStyle w:val="Titre1"/>"#, "", "SECRET heading"),
            p(r#"<w:pStyle w:val="Corps"/>"#, "", "SECRET body text of the reference."),
            r#"<w:sectPr><w:headerReference w:type="default" r:id="rId8"/><w:footerReference w:type="default" r:id="rId9"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1700" w:right="1000" w:bottom="1701" w:left="1002" w:header="700" w:footer="701" w:gutter="0"/></w:sectPr>"#.to_owned(),
        ]
        .concat(),
        headers: vec![
            ("rId8", p(r#"<w:jc w:val="right"/>"#, "<w:i/>", "Brand Ltd")),
            (
                "rId9",
                r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE \* MERGEFORMAT </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> of </w:t></w:r><w:fldSimple w:instr="NUMPAGES"><w:r><w:t>9</w:t></w:r></w:fldSimple></w:p>"#.to_owned(),
            ),
        ],
        ..Reference::default()
    }
}

pub(crate) fn all_text(scene: &SceneDoc) -> String {
    let files = package(scene).files();
    let files = files
        .iter()
        .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned());
    files.collect()
}

pub(crate) fn applied(profile: &StyleProfile, mut scene: SceneDoc) -> SceneDoc {
    profile.apply(&mut scene);
    scene
}

/// A reference with all formats by hand, in paragraphs of the default style.
pub(crate) fn by_hand() -> Reference {
    let text = r#"<w:rFonts w:ascii="Garamond" w:hAnsi="Garamond"/><w:sz w:val="24"/>"#;
    let head = r#"<w:rFonts w:ascii="Futura" w:hAnsi="Futura"/><w:b/><w:sz w:val="32"/>"#;
    let sub = r#"<w:rFonts w:ascii="Futura" w:hAnsi="Futura"/><w:b/><w:sz w:val="24"/>"#;
    let long = "A long paragraph of the reference that ends with a full stop, as text does.";
    let justified = r#"<w:jc w:val="both"/>"#;
    Reference {
        body: [
            p(
                r#"<w:jc w:val="center"/>"#,
                r#"<w:sz w:val="56"/>"#,
                "The title",
            ),
            p("", head, "Large one"),
            p(justified, text, long),
            p("", sub, "Small one"),
            p(justified, text, long),
            p("", head, "Large two"),
            p("", sub, "Small two"),
            p(justified, text, long),
            p("", &format!("{text}<w:i/>"), "One short line in italics"),
        ]
        .concat(),
        ..Reference::default()
    }
}

pub(crate) fn level(at: u8, format: &str, text: &str, rest: &str) -> String {
    format!(
        r#"<w:lvl w:ilvl="{at}"><w:start w:val="1"/><w:numFmt w:val="{format}"/>{rest}<w:lvlText w:val="{text}"/><w:pPr><w:ind w:left="{}" w:hanging="200"/></w:pPr></w:lvl>"#,
        300 * (u32::from(at) + 1)
    )
}

/// A reference with numbered headings and its own list marks.
pub(crate) fn with_lists() -> Reference {
    let item = |list: u8, level: u8| {
        p(
            &format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{list}"/></w:numPr>"#),
            "",
            "item of a list",
        )
    };
    let mut reference = styled();
    reference.styles = reference.styles.replace(
        r#"<w:outlineLvl w:val="0"/>"#,
        r#"<w:numPr><w:numId w:val="3"/></w:numPr><w:outlineLvl w:val="0"/>"#,
    );
    reference.styles = reference.styles.replace(
        r#"<w:outlineLvl w:val="1"/>"#,
        r#"<w:numPr><w:ilvl w:val="1"/></w:numPr><w:outlineLvl w:val="1"/>"#,
    );
    reference.numbering = Some(format!(
        r#"<w:abstractNum w:abstractNumId="0">{}{}</w:abstractNum><w:abstractNum w:abstractNumId="1">{}{}</w:abstractNum><w:abstractNum w:abstractNumId="2">{}{}{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num><w:num w:numId="3"><w:abstractNumId w:val="2"/></w:num>"#,
        level(0, "bullet", "\u{2013}", ""),
        level(1, "bullet", "\u{2192}", ""),
        level(0, "lowerLetter", "%1)", ""),
        level(1, "lowerRoman", "%2)", ""),
        level(0, "upperRoman", "%1", r#"<w:pStyle w:val="Titre1"/>"#),
        level(1, "decimal", "%1.%2", r#"<w:pStyle w:val="Titre2"/>"#),
        level(2, "decimal", "%1.%2.%3", ""),
    ));
    reference.body = [item(1, 0), item(1, 1), item(2, 0), reference.body].concat();
    reference
}

/// A reference with a dark header row, by hand.
pub(crate) fn with_table() -> Reference {
    let cell = |fill: &str, run: &str, text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{fill}"/></w:tcPr>{}</w:tc>"#,
            p("", run, text)
        )
    };
    let white = r#"<w:b/><w:color w:val="FFFFFF"/><w:sz w:val="18"/>"#;
    let small = r#"<w:color w:val="333333"/><w:sz w:val="18"/>"#;
    let row =
        |fill: &str, run: &str| format!("<w:tr>{0}{0}</w:tr>", cell(fill, run, "SECRET cell"));
    let mut reference = styled();
    reference.body = format!(
        r#"<w:tbl><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="12" w:space="0" w:color="8A1538"/></w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>{}{}{}{}</w:tbl>{}"#,
        row("8A1538", white),
        row("FFFFFF", small),
        row("F2F2F2", small),
        row("FFFFFF", small),
        reference.body
    );
    reference
}
