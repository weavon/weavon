use crate::{
    Codec, Format, Inventory, Result, Tree, Unsafe,
    privacy::Audit,
    text::xml_text,
    tree::{
        Output,
        Piece::{Pair, Part, Tag},
    },
    with_session,
};
use alloc::{borrow::Cow, string::String, vec::Vec};
use core::fmt::Write;
use weavon_base::{BoundedVec, Fuel};
use weavon_opc_kernel::{
    opc::{Package, Target},
    xml_ns::{Kind, NodeId, XmlDoc},
    zip,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Document,
    WordStyles,
    Numbering,
    Footnotes,
    Endnotes,
    Header,
    Footer,
    Layout,
    Sheet,
    Slide,
    Shared,
    CellStyles,
}
use Role::*;
macro_rules! schema {
    ($path:literal) => {
        concat!("http:/", "/schemas.openxmlformats.org/", $path)
    };
}
const REL: &str = schema!("officeDocument/2006/relationships");
const REL_START: &str = concat!(
    r#"<Relationships xmlns=""#,
    schema!("package/2006/relationships"),
    r#"">"#
);
const W: &str = schema!("wordprocessingml/2006/main");
const X: &str = schema!("spreadsheetml/2006/main");
const P: &str = schema!("presentationml/2006/main");
const A: &str = schema!("drawingml/2006/main");
const M: &str = schema!("officeDocument/2006/math");
const WORD: &str = "body sectPr p pPr r rPr t br tab b i u strike smallCaps caps vertAlign sz color jc spacing ind keepNext pageBreakBefore pStyle rStyle style name basedOn next tbl tblPr tblStyle tblGrid gridCol tr trPr tc tcPr gridSpan vMerge numPr ilvl numId bookmarkStart bookmarkEnd hyperlink fldSimple fldChar sym highlight abstractNum num abstractNumId lvl start numFmt lvlText lvlJc suff footnote endnote footnoteRef endnoteRef footnoteReference endnoteReference";
const SHEET: &str = "sheetData row c v is t f r rPr b i si mergeCells mergeCell cols col sheetViews sheetView pane pageSetup pageMargins printOptions headerFooter oddHeader oddFooter conditionalFormatting cfRule formula autoFilter borders border fills fill patternFill fonts font cellXfs xf";
const PRESENTATION: &str =
    "cSld spTree sp nvSpPr cNvPr cNvSpPr nvPr ph spPr txBody graphicFrame grpSp xfrm";
const DRAWING: &str = "bodyPr lstStyle p pPr r rPr t br endParaRPr buAutoNum buChar graphic graphicData tbl tblPr tblGrid gridCol tr tc tcPr txBody xfrm off ext prstGeom";
const MATH: &str = "oMath oMathPara r t f num den sSup sSub e sup sub rad deg";

fn main_part(format: Format) -> Result<(&'static str, &'static str, &'static str)> {
    match format {
        Format::Docx => Ok((
            "word/document.xml",
            "word/_rels/document.xml.rels",
            "wordprocessingml.document.main",
        )),
        Format::Xlsx => Ok((
            "xl/workbook.xml",
            "xl/_rels/workbook.xml.rels",
            "spreadsheetml.sheet.main",
        )),
        Format::Pptx => Ok((
            "ppt/presentation.xml",
            "ppt/_rels/presentation.xml.rels",
            "presentationml.presentation.main",
        )),
        _ => Err(Unsafe),
    }
}

impl Role {
    fn spec(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Document => (
                "word/document.xml",
                "w:document",
                "wordprocessingml.document.main",
                "",
            ),
            WordStyles => (
                "word/styles.xml",
                "w:styles",
                "wordprocessingml.styles",
                "styles",
            ),
            Numbering => (
                "word/numbering.xml",
                "w:numbering",
                "wordprocessingml.numbering",
                "numbering",
            ),
            Footnotes => (
                "word/footnotes.xml",
                "w:footnotes",
                "wordprocessingml.footnotes",
                "footnotes",
            ),
            Endnotes => (
                "word/endnotes.xml",
                "w:endnotes",
                "wordprocessingml.endnotes",
                "endnotes",
            ),
            Header => ("word/header", "w:hdr", "wordprocessingml.header", "header"),
            Footer => ("word/footer", "w:ftr", "wordprocessingml.footer", "footer"),
            CellStyles => (
                "xl/styles.xml",
                "styleSheet",
                "spreadsheetml.styles",
                "styles",
            ),
            Shared => (
                "xl/sharedStrings.xml",
                "sst",
                "spreadsheetml.sharedStrings",
                "sharedStrings",
            ),
            Sheet => (
                "xl/worksheets/sheet",
                "worksheet",
                "spreadsheetml.worksheet",
                "worksheet",
            ),
            Slide => ("ppt/slides/slide", "p:sld", "presentationml.slide", "slide"),
            Layout => (
                "ppt/slideLayouts/slideLayout",
                "p:sldLayout",
                "presentationml.slideLayout",
                "slideLayout",
            ),
        }
    }
}

fn roles(format: Format) -> &'static [Role] {
    match format {
        Format::Docx => &[
            Document, WordStyles, Numbering, Footnotes, Endnotes, Header, Footer,
        ],
        Format::Xlsx => &[CellStyles, Shared, Sheet],
        Format::Pptx => &[Slide, Layout],
        _ => &[],
    }
}

fn has_xml_ext(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".xml")
}

fn role(format: Format, name: &str) -> Option<Role> {
    roles(format).iter().copied().find(|role| {
        let path = role.spec().0;
        if path.ends_with(".xml") {
            return name.eq_ignore_ascii_case(path);
        }
        if !has_xml_ext(name) {
            return false;
        }
        let base = &name[..name.len() - 4];
        if *role == Layout {
            return base.rsplit_once('/').is_some_and(|(dir, leaf)| {
                dir.eq_ignore_ascii_case("ppt/slideLayouts") && !leaf.is_empty()
            });
        }
        base.get(..path.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(path))
            && (matches!(role, Header | Footer) && !base[path.len()..].contains('/')
                || base.len() > path.len()
                    && base[path.len()..].bytes().all(|b| b.is_ascii_digit()))
    })
}

pub(crate) fn build(
    source: &[u8],
    t: &mut Tree,
    inv: &mut Inventory,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<()> {
    let p = inv.decode_session(f, codec, |s| Package::open(source, s))?;
    let (main, _, _) = main_part(t.format)?;
    for set in p.all_relationships() {
        for link in set.links() {
            inv.payload(link.target.as_bytes(), f)?;
        }
    }
    let mut found_main = false;
    for entry in p.entries() {
        let data = inv.decode_session(f, codec, |s| entry.read(s))?;
        inv.decoded(&data, f)?;
        let Some(part) = p.part(entry.name()) else {
            continue;
        };
        let path = part.name();
        if !has_xml_ext(path) {
            continue;
        }
        let text = data.xml_text(f)?;
        let xml = XmlDoc::parse(text.as_bytes(), f)?;
        let root = xml
            .node(xml.root())
            .and_then(|n| n.element())
            .ok_or(Unsafe)?;
        let selected = role(t.format, path);
        for n in xml.nodes() {
            match &n.kind {
                Kind::Element(e) => {
                    for a in &e.attributes {
                        if matches!(
                            a.name.local,
                            "author"
                                | "name"
                                | "styleId"
                                | "descr"
                                | "title"
                                | "instr"
                                | "alt"
                                | "val"
                                | "font"
                        ) {
                            inv.payload(a.value.as_bytes(), f)?;
                        }
                    }
                }
                Kind::Cdata(value) | Kind::Comment(value) | Kind::Text(value) => {
                    let tag = n
                        .parent
                        .and_then(|id| xml.node(id)?.element())
                        .map(|e| e.name.local);
                    let content = if matches!(tag, Some("f" | "formula")) {
                        value
                            .split_once('(')
                            .map_or(value.as_ref(), |(_, args)| args)
                    } else {
                        value.as_ref()
                    };
                    inv.payload(content.as_bytes(), f)?;
                }
                _ => {}
            }
        }
        if path.eq_ignore_ascii_case(main) {
            found_main = true;
            if !matches!(
                (t.format, root.name.local),
                (Format::Docx, "document")
                    | (Format::Xlsx, "workbook")
                    | (Format::Pptx, "presentation")
            ) {
                return Err(Unsafe);
            }
        }
        let Some(role) = selected else {
            continue;
        };
        let expected = role.spec().1.rsplit(':').next().ok_or(Unsafe)?;
        if root.name.local != expected {
            return Err(Unsafe);
        }
        let parent = t.start(
            Part(
                role,
                part.content_type.eq_ignore_ascii_case("application/xml"),
            ),
            role == Document,
            f,
        )?;
        children(&xml, xml.root(), role, t, f)?;
        t.end(parent, f)?;
    }
    if !found_main {
        return Err(Unsafe);
    }
    Ok(())
}

fn field<'a>(xml: &'a XmlDoc<'_>, node: NodeId) -> Option<&'a str> {
    xml.children(node).find_map(|n| match &n.kind {
        Kind::Text(v) | Kind::Cdata(v) => Some(v.as_ref()),
        _ => None,
    })
}

fn formula(value: &str) -> &'static str {
    match value.trim_start_matches('=').split_once('(').map(|p| p.0) {
        Some("SUM") => "SUM(B1:B2)",
        Some("AVERAGE") => "AVERAGE(B1:B2)",
        Some("IF") => "IF(0,0,0)",
        Some("COUNT") => "COUNT(B1:B2)",
        Some("MAX") => "MAX(B1:B2)",
        Some("MIN") => "MIN(B1:B2)",
        _ if value.contains('*') => "A1*0",
        _ if value.contains('/') => "A1/1",
        _ if value.contains('-') => "A1-0",
        _ if value.contains('+') => "A1+0",
        _ => "0",
    }
}

fn children(
    xml: &XmlDoc<'_>,
    parent: NodeId,
    role: Role,
    t: &mut Tree,
    f: &mut Fuel,
) -> Result<()> {
    for node in xml.children(parent) {
        let Some(e) = node.element() else { continue };
        let (prefix, allowed) = match e.expanded.namespace.as_ref() {
            W => ("w", WORD),
            X => ("", SHEET),
            P => ("p", PRESENTATION),
            A => ("a", DRAWING),
            M => ("m", MATH),
            _ => continue,
        };
        let Some(local) = allowed
            .split_ascii_whitespace()
            .find(|n| *n == e.name.local)
        else {
            continue;
        };
        let attr = match (prefix, local) {
            ("w", "sym") => " w:font=\"Symbol\" w:char=\"0041\"",
            ("w", "highlight") => " w:val=\"yellow\"",
            ("w", "fldSimple") => " w:instr=\"REF w\"",
            ("w", "style") => " w:type=\"paragraph\"",
            ("w", "pStyle" | "rStyle" | "tblStyle" | "name" | "basedOn" | "next") => {
                " w:val=\"w0\""
            }
            ("w", "jc") => " w:val=\"center\"",
            ("w", "gridSpan" | "vMerge" | "ilvl" | "numId" | "sz") => " w:val=\"1\"",
            ("", "c") => match e.attr("", "t") {
                Some("s") => " t=\"s\"",
                Some("inlineStr") => " t=\"inlineStr\"",
                Some("b") => " t=\"b\"",
                Some("e") => " t=\"e\"",
                Some("str") => " t=\"str\"",
                _ => "",
            },
            ("", "mergeCell") => " ref=\"A1:B1\"",
            ("", "pageSetup") => " fitToWidth=\"1\" fitToHeight=\"1\"",
            ("a", "buAutoNum") => " type=\"arabicPeriod\"",
            _ => "",
        };
        let required = matches!(local, "body" | "sheetData" | "spTree" | "cSld" | "v")
            || role == Shared && matches!(local, "r" | "t");
        let i = t.start(Tag(prefix, local, attr), required, f)?;
        if let Some(value) = field(xml, node.id).filter(|s| !s.trim().is_empty()) {
            match local {
                "t" | "oddHeader" | "oddFooter" => t.fixed("w", f)?,
                "v" => {
                    let ty = xml
                        .node(parent)
                        .and_then(|n| n.element())
                        .and_then(|c| c.attr("", "t"));
                    t.fixed(
                        match ty {
                            Some("e") => "#N/A",
                            Some("str") => "w",
                            _ => "0",
                        },
                        f,
                    )?;
                }
                "f" if role == Sheet => t.fixed(formula(value), f)?,
                "formula" => t.fixed(formula(value), f)?,
                _ => {}
            }
        }
        if role == Shared
            && local == "si"
            && !xml
                .children(node.id)
                .any(|n| n.element().is_some_and(|e| e.is(X, "t") || e.is(X, "r")))
        {
            t.fixed("<t>w</t>", f)?;
        }
        if role == Shared
            && local == "r"
            && !xml
                .children(node.id)
                .any(|n| n.element().is_some_and(|e| e.is(X, "t")))
        {
            t.fixed("<t>w</t>", f)?;
        }
        children(xml, node.id, role, t, f)?;
        t.end(i, f)?;
    }
    Ok(())
}

mod render;
pub(crate) mod syntax;
pub(crate) use render::render;

pub(crate) fn verify(
    bytes: &[u8],
    format: Format,
    audit: &mut Audit<'_>,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<()> {
    let package = with_session(f, codec, |s| Package::open(bytes, s))?;
    let (main, rels, _) = main_part(format)?;
    if package.part(main).is_none() {
        return Err(Unsafe);
    }
    for set in package.all_relationships() {
        for link in set.links() {
            let Target::Internal(target) = &link.resolved else {
                return Err(Unsafe);
            };
            if package.part(target.as_str()).is_none() {
                return Err(Unsafe);
            }
        }
    }
    for entry in package.entries() {
        let n = entry.name();
        if !matches!(n, "[Content_Types].xml" | "_rels/.rels")
            && n != main
            && n != rels
            && !(format == Format::Pptx
                && n.starts_with("ppt/slides/_rels/slide")
                && n.ends_with(".xml.rels"))
            && role(format, n).is_none()
        {
            return Err(Unsafe);
        }
        let data = with_session(f, codec, |s| entry.read(s))?;
        xml_text(&data, format, audit, f)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RedactVerifier, Redactions};

    #[derive(Default)]
    struct Scan(Vec<String>);

    impl RedactVerifier for Scan {
        fn scan(&mut self, value: &str) -> Result<Redactions> {
            self.0.push(value.into());
            Ok(Redactions::default())
        }
    }

    #[test]
    fn reopened_xml_rejects_private_fields_and_text() -> Result<()> {
        let mut f = Fuel::new(1 << 20, usize::MAX, 64);
        let source = b"Quincefield center average";
        let mut inventory = Inventory::new(source, Format::Xlsx, &mut f)?;
        inventory.payload(source, &mut f)?;
        inventory.seal(&mut f)?;
        let id = alloc::format!(r#"<w:bookmarkStart w:id="{}"/>"#, source.len());
        for fragment in [
            &id[..],
            r#"<w:jc w:val="Quincefield"/>"#,
            r#"<w:highlight w:val="center"/>"#,
            r#"<w:jc val="center"/>"#,
            r#"<w:jc Target="Quincefield"/>"#,
            r#"<w:t>Quincefield</w:t>"#,
            r#"<w:t>center</w:t>"#,
            r#"<a:t>Quincefield</a:t>"#,
            r#"<t>AVERAGE(B1:B2)</t>"#,
            r#"<v>Quincefield</v>"#,
            r#"<oddHeader>Quincefield</oddHeader>"#,
            r#"<oddFooter>Quincefield</oddFooter>"#,
            r#"<m:t>Quincefield</m:t>"#,
            r#"<m:f>AVERAGE(B1:B2)</m:f>"#,
            r#"<f><![CDATA[AVERAGE(B1:B2)]]></f>"#,
            r#"<f>AVERAGE(Quincefield)</f>"#,
            r#"<formula>AVERAGE(B1:B3)</formula>"#,
            r#"<f>AVERAGE(B1:B2)<![CDATA[0]]></f>"#,
        ] {
            let xml = alloc::format!(
                r#"<root xmlns="{X}" xmlns:w="{W}" xmlns:a="{A}" xmlns:m="{M}">{fragment}</root>"#
            );
            let mut scan = Scan::default();
            let mut audit = Audit::new(&inventory, &mut scan);
            assert_eq!(
                xml_text(xml.as_bytes(), Format::Xlsx, &mut audit, &mut f),
                Err(Unsafe),
                "{fragment}"
            );
        }
        Ok(())
    }

    #[test]
    fn fixed_values_reach_the_verifier_without_joining_cell_text() -> Result<()> {
        let mut f = Fuel::new(1 << 20, usize::MAX, 64);
        let inventory = Inventory::new(b"original", Format::Xlsx, &mut f)?;
        let mut scan = Scan::default();
        let mut audit = Audit::new(&inventory, &mut scan);
        let formulas = [
            "SUM(B1:B2)",
            "AVERAGE(B1:B2)",
            "IF(0,0,0)",
            "COUNT(B1:B2)",
            "MAX(B1:B2)",
            "MIN(B1:B2)",
            "A1*0",
            "A1/1",
            "A1-0",
            "A1+0",
            "0",
        ];
        for formula in formulas {
            let xml =
                alloc::format!(r#"<c xmlns="{X}" t="inlineStr"><f>{formula}</f><v>w</v></c>"#);
            xml_text(xml.as_bytes(), Format::Xlsx, &mut audit, &mut f)?;
        }
        audit.finish(&mut f)?;
        for value in formulas.into_iter().chain([X, "inlineStr"]) {
            assert!(scan.0.iter().any(|v| v == value), "{value}");
        }
        assert_eq!(scan.0.last(), Some(&"w".repeat(formulas.len())));
        Ok(())
    }
}
