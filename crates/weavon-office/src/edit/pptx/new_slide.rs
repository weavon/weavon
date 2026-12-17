//! The XML of a new slide with a title and body lines, ECMA-376 Part 1,
//! 19.3.1.38 `sld`.

use std::fmt::Write as _;

use crate::edit::markup;
use crate::edit::tree::{Tree, Vocab};
use crate::edit::types::{EditResult, invalid_value};

const MAIN: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The placeholder types that hold a title.
const TITLES: &[&str] = &["title", "ctrTitle"];
/// The placeholder types that hold body text. A placeholder with no type
/// has the type `obj`.
const BODIES: &[&str] = &["body", "subTitle", "obj"];

/// A shape of a new slide that holds one text.
struct TextShape<'a> {
    id: u32,
    name: &'a str,
    /// The `p:ph` element of the layout placeholder, or `None` for a text box.
    placeholder: Option<String>,
    /// The text box frame as x, y, width and height in EMU.
    frame: [u64; 4],
    /// The run properties of a text box.
    props: &'a str,
    paragraphs: Vec<&'a str>,
}

/// Returns the XML of a slide whose title and body lines go into the title
/// and body placeholders of `layout`, or into text boxes on a slide of
/// `size` when the layout has no such placeholder.
pub(super) fn slide_xml(
    layout: &Tree<'_>,
    (cx, cy): (u64, u64),
    title: &str,
    body: &[String],
) -> EditResult<String> {
    for text in std::iter::once(title).chain(body.iter().map(String::as_str)) {
        markup::check_text(text)?;
        if text.contains('\r') {
            return Err(invalid_value("The text has a carriage return"));
        }
    }
    let mut shapes = vec![TextShape {
        id: 2,
        name: "Title 1",
        placeholder: placeholder(layout, TITLES),
        frame: [cx / 12, cy / 18, cx / 12 * 10, cy / 9 * 2],
        props: r#"<a:rPr sz="3200" b="1"/>"#,
        paragraphs: vec![title],
    }];
    if !body.is_empty() {
        shapes.push(TextShape {
            id: 3,
            name: "Body 2",
            placeholder: placeholder(layout, BODIES),
            frame: [cx / 12, cy / 18 * 5, cx / 12 * 10, cy / 18 * 11],
            props: r#"<a:rPr sz="2000"/>"#,
            paragraphs: body.iter().map(String::as_str).collect(),
        });
    }
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="{DRAWING}" xmlns:r="{RELATIONSHIPS}" xmlns:p="{MAIN}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#
    );
    for text_shape in &shapes {
        shape(&mut out, text_shape);
    }
    out.push_str("</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>");
    Ok(out)
}

/// Returns a `p:ph` element like the first text placeholder of the layout
/// whose type is one of `kinds`.
fn placeholder(layout: &Tree<'_>, kinds: &[&str]) -> Option<String> {
    layout
        .find(Vocab::Presentation, "ph")
        .filter(|&ph| {
            layout
                .ancestors(ph)
                .any(|node| layout.is(node, Vocab::Presentation, "nvSpPr"))
        })
        .find(|&ph| kinds.contains(&layout.attr(ph, "type").unwrap_or("obj")))
        .map(|ph| {
            let mut element = String::from("<p:ph");
            for name in ["type", "idx"] {
                if let Some(value) = layout.attr(ph, name) {
                    let _ = write!(element, r#" {name}="{}""#, markup::attr(value));
                }
            }
            element.push_str("/>");
            element
        })
}

fn shape(out: &mut String, text_shape: &TextShape<'_>) {
    let TextShape { id, name, .. } = text_shape;
    let _ = write!(out, r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/>"#);
    let props = match &text_shape.placeholder {
        Some(ph) => {
            let _ = write!(
                out,
                r#"<p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/>"#
            );
            ""
        }
        None => {
            let [x, y, width, height] = text_shape.frame;
            let _ = write!(
                out,
                r#"<p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{width}" cy="{height}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap="square"><a:normAutofit/></a:bodyPr>"#
            );
            text_shape.props
        }
    };
    out.push_str("<a:lstStyle/>");
    for text in &text_shape.paragraphs {
        out.push_str("<a:p>");
        for (idx, line) in text.split('\n').enumerate() {
            if idx > 0 {
                out.push_str("<a:br/>");
            }
            if !line.is_empty() {
                let _ = write!(out, "<a:r>{props}<a:t>{}</a:t></a:r>", markup::text(line));
            }
        }
        out.push_str("</a:p>");
    }
    out.push_str("</p:txBody></p:sp>");
}
