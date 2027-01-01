//! The text and the attributes of XML, HTML and Markdown markup.

use super::*;
use weavon::ast::slicing::SliceExt as _;

/// Visits every element in an [`XmlElement`] tree iteratively without recursion.
#[inline(never)]
fn walk_xml_elements_dyn(root: &XmlElement, visit: &mut dyn FnMut(&XmlElement)) {
    let mut stack = vec![root];
    while let Some(elem) = stack.pop() {
        visit(elem);
        for child in elem.children.iter().rev() {
            if let XmlNode::Element(el) = child {
                stack.push(el);
            }
        }
    }
}

pub(super) fn walk_xml_elements(root: &XmlElement, mut visit: impl FnMut(&XmlElement)) {
    walk_xml_elements_dyn(root, &mut visit);
}

/// Extracts all text nodes (including CDATA decoded by the XML parser) and
/// attribute values from a parsed XML DOM, inserting newlines at block boundaries
/// while joining inline text runs seamlessly.
pub(super) fn collect_xml_dom_text_and_attrs(root: &XmlElement) -> String {
    collect_xml_dom(root, true)
}

pub(super) fn collect_xmp_dom_text_and_attrs(root: &XmlElement) -> String {
    collect_xml_dom(root, false)
}

/// Returns the text of an element that stands for a character in a Word file
/// (`<w:noBreakHyphen/>`, `<w:tab/>`) or in an ODT file (`<text:s/>`). The
/// element `s` of HTML strikes its text out.
fn character_element(elem: &XmlElement) -> &'static str {
    let ns = elem.name.ns.as_deref().unwrap_or_default();
    weavon::ast::match_name! { elem.name.local.as_str(),
        "noBreakHyphen" => "-",
        "tab" => " ",
        "s" => if ns.ends_with(":xmlns:text:1.0") { " " } else { "" },
        _ => "",
    }
}

#[cold]
#[inline(never)]
fn collect_xml_dom(root: &XmlElement, break_on_blocks: bool) -> String {
    enum Step<'a> {
        Enter(&'a XmlElement),
        Text(&'a str),
        Break,
    }
    let is_block = |local: &str| {
        break_on_blocks
            && weavon::ast::is_name!(
                local,
                "p" | "tr"
                    | "tc"
                    | "br"
                    | "cr"
                    | "div"
                    | "li"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
            )
    };
    let mut out = String::new();
    let mut attrs_out = String::new();
    let mut stack = vec![Step::Enter(root)];
    while let Some(step) = stack.pop() {
        match step {
            Step::Text(t) => out.push_str(t),
            Step::Break => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Step::Enter(elem) => {
                for (_, val) in &elem.attrs {
                    if !val.is_empty() {
                        attrs_out.push('\n');
                        attrs_out.push_str(val);
                    }
                }
                if is_block(elem.name.local.as_str()) {
                    stack.push(Step::Break);
                }
                out.push_str(character_element(elem));
                for child in elem.children.iter().rev() {
                    match child {
                        XmlNode::Element(el) => stack.push(Step::Enter(el)),
                        XmlNode::Text(t) => stack.push(Step::Text(t.as_str())),
                    }
                }
            }
        }
    }
    out.push_str(&attrs_out);
    out
}

pub(super) fn extract_xml_comments(mut text: &str) -> Vec<&str> {
    let mut comments = Vec::new();
    while let Some((_, after)) = text.split_once("<!--") {
        let (body, rest) = after.split_once("-->").unwrap_or((after, ""));
        let body = body.trim();
        if !body.is_empty() {
            comments.push(body);
        }
        text = rest;
    }
    comments
}

#[cold]
#[inline(never)]
pub(super) fn decode_markup(text: &str) -> String {
    if !text.contains("<![CDATA[") {
        return decode_html_and_xml_entities(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((prefix, after)) = rest.split_once("<![CDATA[") {
        out.push_str(prefix);
        let (body, tail) = after.split_once("]]>").unwrap_or((after, ""));
        out.push_str(body);
        rest = tail;
    }
    out.push_str(rest);
    decode_html_and_xml_entities(&out)
}

/// Quote-aware, CDATA-aware HTML/XML text + attribute extractor with full
/// XML & HTML5 character entity decoding.
#[cold]
#[inline(never)]
pub(super) fn extract_markup_text_and_attrs(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut text_out = String::with_capacity(src.len());
    let mut attrs_out = String::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if src.at(pos..).starts_with("<![CDATA[") {
            let start = pos + 9;
            if let Some(end_rel) = src.at(start..).find("]]>") {
                text_out.push_str(src.at(start..start + end_rel));
                pos = start + end_rel + 3;
            } else {
                text_out.push_str(src.at(start..));
                break;
            }
            continue;
        }
        if src.at(pos..).starts_with("<!--") {
            let start = pos + 4;
            if let Some(end_rel) = src.at(start..).find("-->") {
                pos = start + end_rel + 3;
            } else {
                break;
            }
            continue;
        }
        if bytes[pos] == b'<' {
            // The redactor reads the text on each side of an image, a code
            // span or a line break as different runs, so the text here gets
            // a line break too. Thus `secret: <img src="u">.` does not give
            // the assignment `secret: .`.
            let name = src
                .at(pos + 1..)
                .trim_start_matches('/')
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .next()
                .unwrap_or_default();
            if "img br hr input code math svg video audio"
                .split(' ')
                .any(|tag| name.eq_ignore_ascii_case(tag))
            {
                text_out.push('\n');
            }
            pos += 1;
            let mut quote: Option<u8> = None;
            let mut attr_start = 0usize;
            while pos < bytes.len() {
                let b = bytes[pos];
                match quote {
                    Some(q) if b == q => {
                        let raw_attr = src.at(attr_start..pos);
                        if !raw_attr.is_empty() {
                            attrs_out.push('\n');
                            attrs_out.push_str(&decode_html_and_xml_entities(raw_attr));
                        }
                        quote = None;
                        pos += 1;
                    }
                    Some(_) => pos += 1,
                    None if b == b'"' || b == b'\'' => {
                        quote = Some(b);
                        pos += 1;
                        attr_start = pos;
                    }
                    None if b == b'>' => {
                        pos += 1;
                        break;
                    }
                    None => pos += 1,
                }
            }
            continue;
        }
        let next_lt = src.at(pos..).find('<').map_or(bytes.len(), |r| pos + r);
        text_out.push_str(&decode_html_and_xml_entities(src.at(pos..next_lt)));
        pos = next_lt;
    }
    text_out.push_str(&attrs_out);
    text_out
}

#[cold]
#[inline(never)]
pub(super) fn decode_html_and_xml_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((prefix, after)) = rest.split_once('&') {
        out.push_str(prefix);
        rest = after;
        if let Some(semi) = after.bytes().take(36).position(|b| b == b';') {
            let entity = after.at(..semi);
            if let Some(body) = entity.strip_prefix('#') {
                let hex = body.strip_prefix(['x', 'X']);
                if let Some(ch) = weavon::shared::numeric_entity(hex.unwrap_or(body), hex.is_some())
                {
                    out.push(ch);
                    rest = after.at(semi + 1..);
                    continue;
                }
            } else if let Some(value) = weavon::shared::named_entity(after.at(..semi + 1)) {
                out.push_str(value);
                rest = after.at(semi + 1..);
                continue;
            }
        }
        out.push('&');
    }
    out.push_str(rest);
    out
}

#[cold]
#[inline(never)]
pub(super) fn unescape_markdown_punctuation(text: &str) -> String {
    if !text.contains('\\') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(&next) = chars.peek()
            && next.is_ascii_punctuation()
        {
            out.push(next);
            chars.next();
            continue;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_markup_keeps_incomplete_comments_and_quoted_attributes() {
        assert_eq!(
            extract_xml_comments("a<!-- -->b<!-- first -->c<!-- last"),
            ["first", "last"]
        );
        assert_eq!(
            extract_markup_text_and_attrs("a<BR>b<Img alt='&auml; > c'>d<![CDATA[<&>]]>"),
            "a\nb\nd<&>\nä > c"
        );
        assert_eq!(
            decode_html_and_xml_entities("&x&copy; &#X41; &#x; &猫;"),
            "&x© A &#x; &猫;"
        );
    }

    #[test]
    fn each_kind_of_entity_gives_its_character() {
        assert_eq!(
            decode_html_and_xml_entities("&amp;&lt;&gt;&quot;&apos;&#65;&#x42;&commat; &none; &"),
            "&<>\"'AB@ &none; &"
        );
    }
}
