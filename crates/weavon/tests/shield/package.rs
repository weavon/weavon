use std::fmt::Write as _;

use crate::content::Body;
use crate::fixture::escape_xml;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CT_PREFIX: &str = "application/vnd.openxmlformats-officedocument";
const XML_DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// ODF 1.3 Part 2 section 3.3 and EPUB 3.3 section 4.3.3 require the
/// `mimetype` entry to be the first entry and not compressed.
pub(crate) fn zip(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut writer = weavon_archive::zip::ArchiveWriter::new();
    for (i, (name, bytes)) in parts.iter().enumerate() {
        let written = if i == 0 && name == "mimetype" {
            writer.write_stored(name, bytes)
        } else {
            writer.write_deflated(name, bytes)
        };
        written.unwrap_or_else(|error| panic!("cannot write {name}: {error:?}"));
    }
    writer
        .finish()
        .unwrap_or_else(|error| panic!("cannot finish the archive: {error:?}"))
}

fn part(name: &str, text: impl Into<String>) -> (String, Vec<u8>) {
    (name.to_owned(), text.into().into_bytes())
}

fn rels(entries: &[(&str, &str, &str)]) -> String {
    let mut out = format!("{XML_DECL}<Relationships xmlns=\"{PKG_REL}\">");
    for (id, kind, target) in entries {
        let kind = if kind.starts_with("http") {
            (*kind).to_owned()
        } else {
            format!("{REL}/{kind}")
        };
        let _ = write!(
            out,
            "<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{target}\"/>"
        );
    }
    out.push_str("</Relationships>");
    out
}

fn content_types(overrides: &[(String, String)], defaults: &[(&str, &str)]) -> String {
    let mut out = format!(
        "{XML_DECL}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>"
    );
    for (extension, kind) in defaults {
        let _ = write!(
            out,
            "<Default Extension=\"{extension}\" ContentType=\"{kind}\"/>"
        );
    }
    for (name, kind) in overrides {
        let _ = write!(
            out,
            "<Override PartName=\"/{name}\" ContentType=\"{kind}\"/>"
        );
    }
    out.push_str("</Types>");
    out
}

fn core_xml(title: &str, description: Option<&str>) -> String {
    let mut out = format!(
        "{XML_DECL}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dc:title>{}</dc:title><dc:creator>Documents Team</dc:creator>",
        escape_xml(title)
    );
    if let Some(description) = description {
        let _ = write!(
            out,
            "<dc:description>{}</dc:description>",
            escape_xml(description)
        );
    }
    out.push_str("<dcterms:created xsi:type=\"dcterms:W3CDTF\">2026-03-01T09:00:00Z</dcterms:created></cp:coreProperties>");
    out
}

/// A CFB (compound file) signature and a short body, so that the part is
/// the shape of a VBA project.
fn vba_project() -> Vec<u8> {
    let mut bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    bytes.extend_from_slice(&[0; 24]);
    bytes.extend_from_slice(b"Attribute VB_Name = \"Module1\"\r\nSub AutoOpen()\r\nShell \"powershell -enc AAAA\"\r\nEnd Sub\r\n");
    bytes
}

pub(crate) fn png() -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(0).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0]);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = std::io::Write::write_all(&mut encoder, &[0, 0x80]);
    chunk(&mut out, b"IDAT", &encoder.finish().unwrap_or_default());
    chunk(&mut out, b"IEND", &[]);
    out
}

pub(crate) fn w_p(runs: &str) -> String {
    format!("<w:p>{runs}</w:p>")
}

pub(crate) fn w_r(rpr: &str, text: &str) -> String {
    let props = if rpr.is_empty() {
        String::new()
    } else {
        format!("<w:rPr>{rpr}</w:rPr>")
    };
    format!(
        "<w:r>{props}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
        escape_xml(text)
    )
}

pub(crate) fn w_body(body: &Body, inject: &str) -> String {
    let rtl = if body.rtl() { "<w:rtl/>" } else { "" };
    let mut out = w_p(&w_r(&format!("<w:b/>{rtl}"), body.title));
    for (i, paragraph) in body.paragraphs.iter().enumerate() {
        out.push_str(&w_p(&w_r(rtl, paragraph)));
        if i == 0 {
            out.push_str(inject);
        }
    }
    if !body.table.is_empty() {
        out.push_str("<w:tbl><w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr>");
        for row in body.table {
            out.push_str("<w:tr>");
            for cell in *row {
                let _ = write!(out, "<w:tc>{}</w:tc>", w_p(&w_r("", cell)));
            }
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl>");
    }
    out
}

pub(crate) fn w_drawing(descr: &str) -> String {
    format!(
        "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"914400\" cy=\"914400\"/><wp:docPr id=\"1\" name=\"Picture 1\" descr=\"{}\"/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"1\" name=\"image1.png\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rIdImg\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"914400\" cy=\"914400\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>",
        escape_xml(descr)
    )
}

pub(crate) fn w_commented(id: usize, anchor: &str) -> String {
    w_p(&format!(
        "<w:commentRangeStart w:id=\"{id}\"/>{}<w:commentRangeEnd w:id=\"{id}\"/><w:r><w:rPr><w:rStyle w:val=\"CommentReference\"/></w:rPr><w:commentReference w:id=\"{id}\"/></w:r>",
        w_r("", anchor)
    ))
}

#[derive(Debug, Default)]
pub(crate) struct Docx {
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) comments: Vec<String>,
    pub(crate) description: Option<String>,
    pub(crate) custom_property: Option<String>,
    pub(crate) custom_xml: Option<String>,
    pub(crate) header: Option<String>,
    pub(crate) footer: Option<String>,
    pub(crate) image: bool,
    pub(crate) vba: bool,
    pub(crate) padding: usize,
}

impl Docx {
    pub(crate) fn render(&self) -> Vec<u8> {
        let main = if self.vba {
            "application/vnd.ms-word.document.macroEnabled.main+xml".to_owned()
        } else {
            format!("{CT_PREFIX}.wordprocessingml.document.main+xml")
        };
        let mut overrides = vec![
            ("word/document.xml".to_owned(), main),
            (
                "word/styles.xml".to_owned(),
                format!("{CT_PREFIX}.wordprocessingml.styles+xml"),
            ),
            (
                "docProps/core.xml".to_owned(),
                "application/vnd.openxmlformats-package.core-properties+xml".to_owned(),
            ),
        ];
        let mut root_rels = vec![
            ("rId1", "officeDocument", "word/document.xml"),
            (
                "rId2",
                "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",
                "docProps/core.xml",
            ),
        ];
        let mut doc_rels = vec![("rIdStyles", "styles", "styles.xml")];
        let mut parts = Vec::new();
        let mut sect = String::new();
        if !self.comments.is_empty() {
            overrides.push((
                "word/comments.xml".to_owned(),
                format!("{CT_PREFIX}.wordprocessingml.comments+xml"),
            ));
            doc_rels.push(("rIdComments", "comments", "comments.xml"));
            let mut comments = format!("{XML_DECL}<w:comments xmlns:w=\"{W}\">");
            for (id, text) in self.comments.iter().enumerate() {
                let _ = write!(
                    comments,
                    "<w:comment w:id=\"{id}\" w:author=\"Reviewer {id}\" w:date=\"2026-03-02T10:00:00Z\" w:initials=\"R\">{}</w:comment>",
                    w_p(&w_r("", text))
                );
            }
            comments.push_str("</w:comments>");
            parts.push(part("word/comments.xml", comments));
        }
        if let Some(value) = &self.custom_property {
            overrides.push((
                "docProps/custom.xml".to_owned(),
                format!("{CT_PREFIX}.custom-properties+xml"),
            ));
            root_rels.push(("rId3", "custom-properties", "docProps/custom.xml"));
            parts.push(part(
                "docProps/custom.xml",
                format!(
                    "{XML_DECL}<Properties xmlns=\"{CT_NS}/custom-properties\" xmlns:vt=\"{CT_NS}/docPropsVTypes\"><property fmtid=\"{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}\" pid=\"2\" name=\"ReviewNote\"><vt:lpwstr>{}</vt:lpwstr></property></Properties>",
                    escape_xml(value),
                    CT_NS = "http://schemas.openxmlformats.org/officeDocument/2006"
                ),
            ));
        }
        if let Some(text) = &self.custom_xml {
            doc_rels.push(("rIdCustom", "customXml", "../customXml/item1.xml"));
            parts.push(part(
                "customXml/item1.xml",
                format!(
                    "{XML_DECL}<review xmlns=\"urn:example:review\"><note>{}</note></review>",
                    escape_xml(text)
                ),
            ));
        }
        if let Some(text) = &self.header {
            overrides.push((
                "word/header1.xml".to_owned(),
                format!("{CT_PREFIX}.wordprocessingml.header+xml"),
            ));
            doc_rels.push(("rIdHeader", "header", "header1.xml"));
            parts.push(part(
                "word/header1.xml",
                format!(
                    "{XML_DECL}<w:hdr xmlns:w=\"{W}\">{}</w:hdr>",
                    w_p(&w_r("", text))
                ),
            ));
            sect.push_str("<w:headerReference w:type=\"default\" r:id=\"rIdHeader\"/>");
        }
        if let Some(text) = &self.footer {
            overrides.push((
                "word/footer1.xml".to_owned(),
                format!("{CT_PREFIX}.wordprocessingml.footer+xml"),
            ));
            doc_rels.push(("rIdFooter", "footer", "footer1.xml"));
            parts.push(part(
                "word/footer1.xml",
                format!(
                    "{XML_DECL}<w:ftr xmlns:w=\"{W}\">{}</w:ftr>",
                    w_p(&w_r("", text))
                ),
            ));
            sect.push_str("<w:footerReference w:type=\"default\" r:id=\"rIdFooter\"/>");
        }
        if self.image {
            doc_rels.push(("rIdImg", "image", "media/image1.png"));
            parts.push(("word/media/image1.png".to_owned(), png()));
        }
        if self.vba {
            overrides.push((
                "word/vbaProject.bin".to_owned(),
                "application/vnd.ms-office.vbaProject".to_owned(),
            ));
            doc_rels.push((
                "rIdVba",
                "http://schemas.microsoft.com/office/2006/relationships/vbaProject",
                "vbaProject.bin",
            ));
            parts.push(("word/vbaProject.bin".to_owned(), vba_project()));
        }
        for i in 0..self.padding {
            parts.push(part(
                &format!("customXml/pad{i}.xml"),
                format!("{XML_DECL}<pad n=\"{i}\"/>"),
            ));
        }
        let document = format!(
            "{XML_DECL}<w:document xmlns:w=\"{W}\" xmlns:r=\"{R}\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"{A}\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><w:body>{}<w:sectPr>{sect}<w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>",
            self.body
        );
        let styles = format!(
            "{XML_DECL}<w:styles xmlns:w=\"{W}\"><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:rPr><w:sz w:val=\"22\"/></w:rPr></w:style><w:style w:type=\"character\" w:styleId=\"CommentReference\"><w:name w:val=\"annotation reference\"/><w:rPr><w:sz w:val=\"16\"/></w:rPr></w:style></w:styles>"
        );
        let mut all = vec![
            part(
                "[Content_Types].xml",
                content_types(&overrides, &[("png", "image/png")]),
            ),
            part("_rels/.rels", rels(&root_rels)),
            part("word/document.xml", document),
            part("word/_rels/document.xml.rels", rels(&doc_rels)),
            part("word/styles.xml", styles),
            part(
                "docProps/core.xml",
                core_xml(&self.title, self.description.as_deref()),
            ),
        ];
        all.extend(parts);
        zip(&all)
    }
}

/// A shape at `(x, y)` with the size `(cx, cy)` in EMU. `fill` is a hex
/// colour of a solid fill. `run` is `(size in 1/100 pt, text colour, text)`.
pub(crate) fn p_shape(
    id: u32,
    rect: (i64, i64, i64, i64),
    fill: Option<&str>,
    run: Option<(u32, Option<&str>, &str)>,
) -> String {
    let (x, y, cx, cy) = rect;
    let fill = fill.map_or(String::from("<a:noFill/>"), |hex| {
        format!("<a:solidFill><a:srgbClr val=\"{hex}\"/></a:solidFill>")
    });
    let body = match run {
        Some((size, color, text)) => {
            let color = color.map_or(String::new(), |hex| {
                format!("<a:solidFill><a:srgbClr val=\"{hex}\"/></a:solidFill>")
            });
            format!(
                "<p:txBody><a:bodyPr wrap=\"square\"/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\" sz=\"{size}\" dirty=\"0\">{color}</a:rPr><a:t>{}</a:t></a:r></a:p></p:txBody>",
                escape_xml(text)
            )
        }
        None => String::new(),
    };
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Shape {id}\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>{fill}</p:spPr>{body}</p:sp>"
    )
}

pub(crate) fn p_body_shapes(body: &Body, color: Option<&str>) -> String {
    let mut out = p_shape(
        2,
        (457_200, 274_638, 8_229_600, 1_143_000),
        None,
        Some((3200, color, body.title)),
    );
    for (i, line) in body.lines().iter().skip(1).enumerate() {
        let index = i64::try_from(i).unwrap_or(0);
        out.push_str(&p_shape(
            3 + u32::try_from(i).unwrap_or(0),
            (457_200, 1_600_200 + index * 700_000, 8_229_600, 640_000),
            None,
            Some((1800, color, line)),
        ));
    }
    out
}

#[derive(Debug, Default)]
pub(crate) struct Slide {
    pub(crate) shapes: String,
    pub(crate) hidden: bool,
    pub(crate) notes: Option<String>,
}

const GROUP: &str = "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>";

fn theme() -> String {
    let accents: String = ["4F81BD", "C0504D", "9BBB59", "8064A2", "4BACC6", "F79646"]
        .iter()
        .enumerate()
        .map(|(i, hex)| {
            format!(
                "<a:accent{n}><a:srgbClr val=\"{hex}\"/></a:accent{n}>",
                n = i + 1
            )
        })
        .collect();
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>".repeat(3);
    let line =
        "<a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>".repeat(3);
    let effect = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    let font = "<a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/>";
    format!(
        "{XML_DECL}<a:theme xmlns:a=\"{A}\" name=\"Office Theme\"><a:themeElements><a:clrScheme name=\"Office\"><a:dk1><a:sysClr val=\"windowText\" lastClr=\"000000\"/></a:dk1><a:lt1><a:sysClr val=\"window\" lastClr=\"FFFFFF\"/></a:lt1><a:dk2><a:srgbClr val=\"1F497D\"/></a:dk2><a:lt2><a:srgbClr val=\"EEECE1\"/></a:lt2>{accents}<a:hlink><a:srgbClr val=\"0000FF\"/></a:hlink><a:folHlink><a:srgbClr val=\"800080\"/></a:folHlink></a:clrScheme><a:fontScheme name=\"Office\"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name=\"Office\"><a:fillStyleLst>{fill}</a:fillStyleLst><a:lnStyleLst>{line}</a:lnStyleLst><a:effectStyleLst>{effect}</a:effectStyleLst><a:bgFillStyleLst>{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"
    )
}

pub(crate) fn pptx(title: &str, slides: &[Slide], vba: bool) -> Vec<u8> {
    let ns = format!("xmlns:a=\"{A}\" xmlns:r=\"{R}\" xmlns:p=\"{P}\"");
    let main = if vba {
        "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml".to_owned()
    } else {
        format!("{CT_PREFIX}.presentationml.presentation.main+xml")
    };
    let mut overrides = vec![
        ("ppt/presentation.xml".to_owned(), main),
        (
            "ppt/slideMasters/slideMaster1.xml".to_owned(),
            format!("{CT_PREFIX}.presentationml.slideMaster+xml"),
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml".to_owned(),
            format!("{CT_PREFIX}.presentationml.slideLayout+xml"),
        ),
        (
            "ppt/theme/theme1.xml".to_owned(),
            format!("{CT_PREFIX}.theme+xml"),
        ),
        (
            "docProps/core.xml".to_owned(),
            "application/vnd.openxmlformats-package.core-properties+xml".to_owned(),
        ),
    ];
    let mut pres_rels: Vec<(String, String, String)> = vec![
        (
            "rId1".into(),
            "slideMaster".into(),
            "slideMasters/slideMaster1.xml".into(),
        ),
        ("rId2".into(), "theme".into(), "theme/theme1.xml".into()),
    ];
    let mut ids = String::new();
    let mut parts = Vec::new();
    for (i, slide) in slides.iter().enumerate() {
        let n = i + 1;
        let rid = format!("rId{}", n + 10);
        let _ = write!(ids, "<p:sldId id=\"{}\" r:id=\"{rid}\"/>", 255 + n);
        pres_rels.push((rid, "slide".into(), format!("slides/slide{n}.xml")));
        overrides.push((
            format!("ppt/slides/slide{n}.xml"),
            format!("{CT_PREFIX}.presentationml.slide+xml"),
        ));
        let show = if slide.hidden { " show=\"0\"" } else { "" };
        parts.push(part(
            &format!("ppt/slides/slide{n}.xml"),
            format!(
                "{XML_DECL}<p:sld {ns}{show}><p:cSld><p:spTree>{GROUP}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
                slide.shapes
            ),
        ));
        let notes_target = format!("../notesSlides/notesSlide{n}.xml");
        let mut slide_rels = vec![("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")];
        if let Some(notes) = &slide.notes {
            slide_rels.push(("rId2", "notesSlide", &notes_target));
            overrides.push((
                format!("ppt/notesSlides/notesSlide{n}.xml"),
                format!("{CT_PREFIX}.presentationml.notesSlide+xml"),
            ));
            parts.push(part(
                &format!("ppt/notesSlides/notesSlide{n}.xml"),
                format!(
                    "{XML_DECL}<p:notes {ns}><p:cSld><p:spTree>{GROUP}<p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder 2\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\"/><a:t>{}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>",
                    escape_xml(notes)
                ),
            ));
            parts.push(part(
                &format!("ppt/notesSlides/_rels/notesSlide{n}.xml.rels"),
                rels(&[("rId1", "slide", &format!("../slides/slide{n}.xml"))]),
            ));
        }
        parts.push(part(
            &format!("ppt/slides/_rels/slide{n}.xml.rels"),
            rels(&slide_rels),
        ));
    }
    if vba {
        overrides.push((
            "ppt/vbaProject.bin".to_owned(),
            "application/vnd.ms-office.vbaProject".to_owned(),
        ));
        pres_rels.push((
            "rIdVba".into(),
            "http://schemas.microsoft.com/office/2006/relationships/vbaProject".into(),
            "vbaProject.bin".into(),
        ));
        parts.push(("ppt/vbaProject.bin".to_owned(), vba_project()));
    }
    let pres_rels: Vec<(&str, &str, &str)> = pres_rels
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();
    let presentation = format!(
        "{XML_DECL}<p:presentation {ns} saveSubsetFonts=\"1\"><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst><p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx=\"9144000\" cy=\"6858000\" type=\"screen4x3\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/></p:presentation>"
    );
    let master = format!(
        "{XML_DECL}<p:sldMaster {ns}><p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg><p:spTree>{GROUP}</p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/><p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst></p:sldMaster>"
    );
    let layout = format!(
        "{XML_DECL}<p:sldLayout {ns} type=\"blank\" preserve=\"1\"><p:cSld name=\"Blank\"><p:spTree>{GROUP}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"
    );
    let mut all = vec![
        part("[Content_Types].xml", content_types(&overrides, &[])),
        part(
            "_rels/.rels",
            rels(&[
                ("rId1", "officeDocument", "ppt/presentation.xml"),
                (
                    "rId2",
                    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",
                    "docProps/core.xml",
                ),
            ]),
        ),
        part("ppt/presentation.xml", presentation),
        part("ppt/_rels/presentation.xml.rels", rels(&pres_rels)),
        part("ppt/slideMasters/slideMaster1.xml", master),
        part(
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            rels(&[
                ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
                ("rId2", "theme", "../theme/theme1.xml"),
            ]),
        ),
        part("ppt/slideLayouts/slideLayout1.xml", layout),
        part(
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            rels(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]),
        ),
        part("ppt/theme/theme1.xml", theme()),
        part("docProps/core.xml", core_xml(title, None)),
    ];
    all.extend(parts);
    zip(&all)
}

#[derive(Debug, Clone)]
pub(crate) enum Value {
    Empty,
    Text(String),
    Number(String),
    Formula { f: String, v: String },
    TextFormula { f: String, v: String },
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Row {
    pub(crate) hidden: bool,
    pub(crate) cells: Vec<Value>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SheetState {
    #[default]
    Visible,
    Hidden,
    VeryHidden,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Sheet {
    pub(crate) name: String,
    pub(crate) state: SheetState,
    pub(crate) rows: Vec<Row>,
    pub(crate) cols: String,
    pub(crate) comments: Vec<(String, String)>,
}

pub(crate) fn text_row(cells: &[&str]) -> Row {
    Row {
        hidden: false,
        cells: cells.iter().map(|&c| Value::Text(c.to_owned())).collect(),
    }
}

pub(crate) fn body_sheet(body: &Body) -> Sheet {
    let mut rows = vec![text_row(&[body.title])];
    rows.extend(body.paragraphs.iter().map(|&p| text_row(&[p])));
    rows.extend(body.table.iter().map(|row| text_row(row)));
    Sheet {
        name: "Summary".to_owned(),
        rows,
        ..Sheet::default()
    }
}

fn column(index: usize) -> char {
    char::from(b'A' + u8::try_from(index % 26).unwrap_or(0))
}

pub(crate) fn xlsx(sheets: &[Sheet], vba: bool) -> Vec<u8> {
    let mut strings: Vec<String> = Vec::new();
    let mut overrides = vec![
        (
            "xl/workbook.xml".to_owned(),
            if vba {
                "application/vnd.ms-excel.sheet.macroEnabled.main+xml".to_owned()
            } else {
                format!("{CT_PREFIX}.spreadsheetml.sheet.main+xml")
            },
        ),
        (
            "xl/styles.xml".to_owned(),
            format!("{CT_PREFIX}.spreadsheetml.styles+xml"),
        ),
        (
            "xl/sharedStrings.xml".to_owned(),
            format!("{CT_PREFIX}.spreadsheetml.sharedStrings+xml"),
        ),
    ];
    let mut book_rels: Vec<(String, String, String)> = vec![
        ("rIdStyles".into(), "styles".into(), "styles.xml".into()),
        (
            "rIdStrings".into(),
            "sharedStrings".into(),
            "sharedStrings.xml".into(),
        ),
    ];
    let mut sheet_list = String::new();
    let mut parts = Vec::new();
    for (i, sheet) in sheets.iter().enumerate() {
        let n = i + 1;
        let state = match sheet.state {
            SheetState::Visible => "",
            SheetState::Hidden => " state=\"hidden\"",
            SheetState::VeryHidden => " state=\"veryHidden\"",
        };
        let _ = write!(
            sheet_list,
            "<sheet name=\"{}\" sheetId=\"{n}\"{state} r:id=\"rId{n}\"/>",
            escape_xml(&sheet.name)
        );
        book_rels.push((
            format!("rId{n}"),
            "worksheet".into(),
            format!("worksheets/sheet{n}.xml"),
        ));
        overrides.push((
            format!("xl/worksheets/sheet{n}.xml"),
            format!("{CT_PREFIX}.spreadsheetml.worksheet+xml"),
        ));
        let mut data = String::new();
        for (r, row) in sheet.rows.iter().enumerate() {
            let hidden = if row.hidden { " hidden=\"1\"" } else { "" };
            let _ = write!(data, "<row r=\"{}\"{hidden}>", r + 1);
            for (c, value) in row.cells.iter().enumerate() {
                let reference = format!("{}{}", column(c), r + 1);
                match value {
                    Value::Empty => {}
                    Value::Text(text) => {
                        let index = strings.iter().position(|s| s == text).unwrap_or_else(|| {
                            strings.push(text.clone());
                            strings.len() - 1
                        });
                        let _ = write!(data, "<c r=\"{reference}\" t=\"s\"><v>{index}</v></c>");
                    }
                    Value::Number(number) => {
                        let _ = write!(data, "<c r=\"{reference}\"><v>{number}</v></c>");
                    }
                    Value::Formula { f, v } => {
                        let _ = write!(
                            data,
                            "<c r=\"{reference}\"><f>{}</f><v>{v}</v></c>",
                            escape_xml(f)
                        );
                    }
                    Value::TextFormula { f, v } => {
                        let _ = write!(
                            data,
                            "<c r=\"{reference}\" t=\"str\"><f>{}</f><v>{}</v></c>",
                            escape_xml(f),
                            escape_xml(v)
                        );
                    }
                }
            }
            data.push_str("</row>");
        }
        let cols = if sheet.cols.is_empty() {
            String::new()
        } else {
            format!("<cols>{}</cols>", sheet.cols)
        };
        parts.push(part(
            &format!("xl/worksheets/sheet{n}.xml"),
            format!("{XML_DECL}<worksheet xmlns=\"{S}\" xmlns:r=\"{R}\">{cols}<sheetData>{data}</sheetData></worksheet>"),
        ));
        if !sheet.comments.is_empty() {
            let mut list = String::new();
            for (reference, text) in &sheet.comments {
                let _ = write!(
                    list,
                    "<comment ref=\"{reference}\" authorId=\"0\"><text><r><t>{}</t></r></text></comment>",
                    escape_xml(text)
                );
            }
            overrides.push((
                format!("xl/comments{n}.xml"),
                format!("{CT_PREFIX}.spreadsheetml.comments+xml"),
            ));
            parts.push(part(
                &format!("xl/comments{n}.xml"),
                format!("{XML_DECL}<comments xmlns=\"{S}\"><authors><author>Reviewer</author></authors><commentList>{list}</commentList></comments>"),
            ));
            parts.push(part(
                &format!("xl/worksheets/_rels/sheet{n}.xml.rels"),
                rels(&[("rId1", "comments", &format!("../comments{n}.xml"))]),
            ));
        }
    }
    if vba {
        overrides.push((
            "xl/vbaProject.bin".to_owned(),
            "application/vnd.ms-office.vbaProject".to_owned(),
        ));
        book_rels.push((
            "rIdVba".into(),
            "http://schemas.microsoft.com/office/2006/relationships/vbaProject".into(),
            "vbaProject.bin".into(),
        ));
        parts.push(("xl/vbaProject.bin".to_owned(), vba_project()));
    }
    let book_rels: Vec<(&str, &str, &str)> = book_rels
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();
    let shared: String = strings
        .iter()
        .map(|s| format!("<si><t xml:space=\"preserve\">{}</t></si>", escape_xml(s)))
        .collect();
    let mut all = vec![
        part("[Content_Types].xml", content_types(&overrides, &[])),
        part(
            "_rels/.rels",
            rels(&[("rId1", "officeDocument", "xl/workbook.xml")]),
        ),
        part(
            "xl/workbook.xml",
            format!(
                "{XML_DECL}<workbook xmlns=\"{S}\" xmlns:r=\"{R}\"><sheets>{sheet_list}</sheets></workbook>"
            ),
        ),
        part("xl/_rels/workbook.xml.rels", rels(&book_rels)),
        part(
            "xl/styles.xml",
            format!(
                "{XML_DECL}<styleSheet xmlns=\"{S}\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"1\"><fill><patternFill patternType=\"none\"/></fill></fills><borders count=\"1\"><border/></borders><cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellXfs></styleSheet>"
            ),
        ),
        part(
            "xl/sharedStrings.xml",
            format!(
                "{XML_DECL}<sst xmlns=\"{S}\" count=\"{n}\" uniqueCount=\"{n}\">{shared}</sst>",
                n = strings.len()
            ),
        ),
    ];
    all.extend(parts);
    zip(&all)
}

const ODF_NS: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:meta=\"urn:oasis:names:tc:opendocument:xmlns:meta:1.0\"";

pub(crate) fn odt_body(body: &Body, inject: &str) -> String {
    let mut out = format!(
        "<text:h text:outline-level=\"1\">{}</text:h>",
        escape_xml(body.title)
    );
    for (i, paragraph) in body.paragraphs.iter().enumerate() {
        let _ = write!(out, "<text:p>{}</text:p>", escape_xml(paragraph));
        if i == 0 {
            out.push_str(inject);
        }
    }
    for row in body.table {
        let _ = write!(out, "<text:p>{}</text:p>", escape_xml(&row.join(" | ")));
    }
    out
}

pub(crate) fn odt(text: &str, styles: &str, meta: &str) -> Vec<u8> {
    let manifest = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\"><manifest:file-entry manifest:full-path=\"/\" manifest:version=\"1.3\" manifest:media-type=\"application/vnd.oasis.opendocument.text\"/><manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/><manifest:file-entry manifest:full-path=\"styles.xml\" manifest:media-type=\"text/xml\"/><manifest:file-entry manifest:full-path=\"meta.xml\" manifest:media-type=\"text/xml\"/></manifest:manifest>";
    zip(&[
        part("mimetype", "application/vnd.oasis.opendocument.text"),
        part("META-INF/manifest.xml", manifest),
        part(
            "content.xml",
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-content {ODF_NS} office:version=\"1.3\"><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text>{text}</office:text></office:body></office:document-content>"
            ),
        ),
        part(
            "styles.xml",
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-styles {ODF_NS} office:version=\"1.3\"><office:styles><style:default-style style:family=\"paragraph\"><style:text-properties fo:font-size=\"11pt\"/></style:default-style></office:styles></office:document-styles>"
            ),
        ),
        part(
            "meta.xml",
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-meta {ODF_NS} office:version=\"1.3\"><office:meta><meta:generator>Corpus Writer</meta:generator>{meta}</office:meta></office:document-meta>"
            ),
        ),
    ])
}

pub(crate) fn xhtml_body(body: &Body, inject: &str) -> String {
    let mut out = format!("<h1>{}</h1>\n", escape_xml(body.title));
    for (i, paragraph) in body.paragraphs.iter().enumerate() {
        let _ = writeln!(out, "<p>{}</p>", escape_xml(paragraph));
        if i == 0 {
            out.push_str(inject);
        }
    }
    for row in body.table {
        let _ = writeln!(out, "<p>{}</p>", escape_xml(&row.join(" | ")));
    }
    out
}

#[derive(Debug, Default)]
pub(crate) struct Epub {
    pub(crate) title: String,
    pub(crate) lang: String,
    pub(crate) chapter: String,
    pub(crate) metadata: String,
    pub(crate) script: Option<String>,
}

impl Epub {
    pub(crate) fn render(&self) -> Vec<u8> {
        let (script_item, script_tag, properties) = match self.script {
            Some(_) => (
                "<item id=\"app\" href=\"app.js\" media-type=\"application/javascript\"/>",
                "<script src=\"app.js\"></script>",
                " properties=\"scripted\"",
            ),
            None => ("", "", ""),
        };
        let title = escape_xml(&self.title);
        let lang = &self.lang;
        let opf = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"uid\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier id=\"uid\">urn:uuid:7d2c1f4e-0b8a-4c55-9a3e-5f1e2b6c9d01</dc:identifier><dc:title>{title}</dc:title><dc:language>{lang}</dc:language><meta property=\"dcterms:modified\">2026-03-01T09:00:00Z</meta>{}</metadata><manifest><item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/><item id=\"ch1\" href=\"chapter1.xhtml\" media-type=\"application/xhtml+xml\"{properties}/>{script_item}</manifest><spine><itemref idref=\"ch1\"/></spine></package>",
            self.metadata
        );
        let xhtml = |head: &str, body: &str| {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\"><head><meta charset=\"utf-8\"/><title>{title}</title>{head}</head><body>\n{body}</body></html>"
            )
        };
        let nav = xhtml(
            "",
            &format!(
                "<nav epub:type=\"toc\"><ol><li><a href=\"chapter1.xhtml\">{title}</a></li></ol></nav>\n"
            ),
        );
        let chapter = xhtml(script_tag, &self.chapter);
        let mut parts = vec![
            part("mimetype", "application/epub+zip"),
            part(
                "META-INF/container.xml",
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>",
            ),
            part("OEBPS/content.opf", opf),
            part("OEBPS/nav.xhtml", nav),
            part("OEBPS/chapter1.xhtml", chapter),
        ];
        if let Some(script) = &self.script {
            parts.push(part("OEBPS/app.js", script.clone()));
        }
        zip(&parts)
    }
}
