use weavon_archive::gather::Put as _;
use weavon_ast::walk::{VisitorMut, walk_mut};
use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_core::shared::{Quotes, escape_html_into, xml_scan};
use weavon_tagsoup::{BorrowedTokenKind, tokenize_borrowed};

use super::conform::{MAX_DEPTH, lowercase_names, split_body};
use super::elements::is_void;
use super::page::{Page, attribute};

const XML_NS_PREFIX: &str = "xml";
const XMLNS_PREFIX: &str = "xmlns";

const EPUB2_HTML4_ATTRS: &[&str] = &[
    "abbr",
    "accept",
    "accept-charset",
    "accesskey",
    "action",
    "align",
    "alink",
    "alt",
    "archive",
    "axis",
    "background",
    "bgcolor",
    "border",
    "cellpadding",
    "cellspacing",
    "char",
    "charoff",
    "charset",
    "checked",
    "cite",
    "class",
    "classid",
    "clear",
    "code",
    "codebase",
    "codetype",
    "color",
    "cols",
    "colspan",
    "compact",
    "content",
    "coords",
    "data",
    "datetime",
    "declare",
    "defer",
    "dir",
    "disabled",
    "enctype",
    "face",
    "for",
    "frame",
    "frameborder",
    "headers",
    "height",
    "href",
    "hreflang",
    "hspace",
    "http-equiv",
    "id",
    "ismap",
    "label",
    "lang",
    "language",
    "link",
    "longdesc",
    "marginheight",
    "marginwidth",
    "maxlength",
    "media",
    "method",
    "multiple",
    "name",
    "nohref",
    "noresize",
    "noshade",
    "nowrap",
    "object",
    "onblur",
    "onchange",
    "onclick",
    "ondblclick",
    "onfocus",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onmousedown",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onreset",
    "onselect",
    "onsubmit",
    "onunload",
    "profile",
    "prompt",
    "readonly",
    "rel",
    "rev",
    "rows",
    "rowspan",
    "rules",
    "scheme",
    "scope",
    "scrolling",
    "selected",
    "shape",
    "size",
    "span",
    "src",
    "standby",
    "start",
    "style",
    "summary",
    "tabindex",
    "target",
    "text",
    "title",
    "usemap",
    "valign",
    "value",
    "valuetype",
    "version",
    "vlink",
    "vspace",
    "width",
];

fn is_epub2_attr(key: &str) -> bool {
    if key.starts_with("xml:") {
        is_xml_qname(key)
    } else {
        weavon_ast::is_name!(key, in EPUB2_HTML4_ATTRS)
    }
}

fn is_reserved_ns_prefix(prefix: &str) -> bool {
    prefix == XML_NS_PREFIX || prefix == XMLNS_PREFIX
}

fn is_xml_ncname(part: &str) -> bool {
    !part.contains(':') && xml_scan::is_name(part)
}

fn is_xml_qname(name: &str) -> bool {
    match name.split_once(':') {
        Some((prefix, local)) => is_xml_ncname(prefix) && is_xml_ncname(local),
        None => is_xml_ncname(name),
    }
}

fn is_valid_pi_content(inner: &str) -> bool {
    if inner.contains("?>") {
        return false;
    }
    let target_end = inner
        .bytes()
        .position(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
        .unwrap_or(inner.len());
    let target = &inner[..target_end];
    is_xml_ncname(target)
        && !target.eq_ignore_ascii_case(XML_NS_PREFIX)
        && inner.chars().all(|c| is_xml_1_0_codepoint(c as u32))
}

pub(super) fn sanitize_epub2_attributes(doc: &mut Pandoc) {
    fn clean(attr: &mut Attr) {
        attr.attributes.retain(|(key, _)| is_epub2_attr(key));
    }

    struct Sanitize;
    impl VisitorMut for Sanitize {
        fn block(&mut self, block: &mut Block) {
            match block {
                Block::CodeBlock(b) => clean(&mut b.0),
                Block::Header(b) => clean(&mut b.1),
                Block::Div(b) => clean(&mut b.0),
                Block::Figure(b) => clean(&mut b.0),
                Block::Table(table) => {
                    clean(&mut table.attr);
                    clean(&mut table.head.attr);
                    for row in &mut table.head.rows {
                        clean(&mut row.attr);
                        for cell in &mut row.cells {
                            clean(&mut cell.attr);
                        }
                    }
                    for body in &mut table.bodies {
                        clean(&mut body.attr);
                        for row in body.head.iter_mut().chain(body.body.iter_mut()) {
                            clean(&mut row.attr);
                            for cell in &mut row.cells {
                                clean(&mut cell.attr);
                            }
                        }
                    }
                    clean(&mut table.foot.attr);
                    for row in &mut table.foot.rows {
                        clean(&mut row.attr);
                        for cell in &mut row.cells {
                            clean(&mut cell.attr);
                        }
                    }
                }
                _ => {}
            }
        }

        fn inline(&mut self, inline: &mut Inline) {
            match inline {
                Inline::Code(b) => clean(&mut b.0),
                Inline::Link(b) | Inline::Image(b) => clean(&mut b.0),
                Inline::Span(b) => clean(&mut b.0),
                _ => {}
            }
        }
    }

    walk_mut(doc, &mut Sanitize);
}

pub(super) fn ensure_well_formed_epub2_pages(
    chapters: &mut [Page],
    title_page: Option<&mut Page>,
    nav: &mut Page,
) {
    for page in chapters {
        ensure_well_formed_epub2_page(page);
    }
    if let Some(page) = title_page {
        ensure_well_formed_epub2_page(page);
    }
    ensure_well_formed_epub2_page(nav);
}

fn ensure_well_formed_epub2_page(page: &mut Page) {
    let Some((head, body, tail)) = split_body(&page.text) else {
        return;
    };
    let inherited_ns = collect_inherited_ns_prefixes(head);
    if is_well_formed_xhtml_body(body, &inherited_ns) {
        return;
    }
    let repaired = repair_xhtml_body(body, &inherited_ns);
    page.text = weavon_data::concat3(head, &repaired, tail);
}

fn collect_inherited_ns_prefixes(head: &str) -> Vec<String> {
    if !head.contains("xmlns:") {
        return Vec::new();
    }
    let tokens = tokenize_borrowed(head);
    let mut open: Vec<(&str, usize)> = Vec::new();
    let mut ns_prefixes: Vec<String> = Vec::new();
    let mut previous = None;
    for (index, token) in tokens.tokens.iter().enumerate() {
        match &token.kind {
            BorrowedTokenKind::Open(name, attr_range) => {
                let empty = tokens.tokens.get(index + 1).is_some_and(|next| {
                    next.bytes == token.bytes && matches!(next.kind, BorrowedTokenKind::Close(_))
                });
                previous = empty.then_some(token.bytes);
                if name.starts_with('?') || name.starts_with('!') {
                    continue;
                }
                let ns_base = ns_prefixes.len();
                for (key, _) in tokens.attrs(*attr_range) {
                    if let Some(prefix) = key.strip_prefix("xmlns:")
                        && is_xml_qname(key)
                        && !is_reserved_ns_prefix(prefix)
                    {
                        ns_prefixes.push(prefix.to_owned());
                    }
                }
                let self_closing = empty || is_void(&name.to_ascii_lowercase());
                if self_closing {
                    ns_prefixes.truncate(ns_base);
                } else {
                    open.push((name, ns_base));
                }
            }
            BorrowedTokenKind::Close(_) if previous == Some(token.bytes) => {}
            BorrowedTokenKind::Close(name) => {
                if let Some(pos) = open
                    .iter()
                    .rposition(|(open_name, _)| open_name.eq_ignore_ascii_case(name))
                {
                    while open.len() > pos {
                        if let Some((_, ns_base)) = open.pop() {
                            ns_prefixes.truncate(ns_base);
                        }
                    }
                }
            }
            BorrowedTokenKind::Text(_) | BorrowedTokenKind::Comment(_) => {}
        }
    }
    ns_prefixes
}

fn is_well_formed_xhtml_body(body: &str, inherited_ns: &[String]) -> bool {
    let bytes = body.as_bytes();
    let mut pos = 0;
    let mut open: Vec<(&str, usize)> = Vec::new();
    let mut ns_prefixes: Vec<&str> = inherited_ns.iter().map(String::as_str).collect();

    while pos < bytes.len() {
        if bytes[pos] != b'<' {
            let start = pos;
            while pos < bytes.len() && bytes[pos] != b'<' {
                pos += 1;
            }
            if !valid_xml_text(&body[start..pos], false) {
                return false;
            }
            continue;
        }
        let rest = &body[pos..];
        if let Some(after) = rest.strip_prefix("<!--") {
            let Some(end) = after.find("-->") else {
                return false;
            };
            let inner = &after[..end];
            if inner.contains("--") || inner.ends_with('-') {
                return false;
            }
            pos += 4 + end + 3;
        } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let Some(end) = after.find("]]>") else {
                return false;
            };
            pos += 9 + end + 3;
        } else if let Some(after) = rest.strip_prefix("<?") {
            let Some(end) = after.find("?>") else {
                return false;
            };
            if !is_valid_pi_content(&after[..end]) {
                return false;
            }
            pos += 2 + end + 2;
        } else if rest.starts_with("</") {
            let Some((name, next)) = parse_close_tag(body, pos + 2) else {
                return false;
            };
            let Some((expected, ns_base)) = open.pop() else {
                return false;
            };
            if expected != name {
                return false;
            }
            ns_prefixes.truncate(ns_base);
            pos = next;
        } else {
            let ns_base = ns_prefixes.len();
            let Some((name, self_closing, next)) = parse_start_tag(body, pos + 1, &mut ns_prefixes)
            else {
                return false;
            };
            if self_closing {
                ns_prefixes.truncate(ns_base);
            } else {
                if open.len() >= MAX_DEPTH {
                    return false;
                }
                open.push((name, ns_base));
            }
            pos = next;
        }
    }
    open.is_empty()
}

fn parse_close_tag(body: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = body.as_bytes();
    let mut pos = start;
    while pos < bytes.len() && !matches!(bytes[pos], b' ' | b'\t' | b'\n' | b'\r' | b'>') {
        pos += 1;
    }
    let name = &body[start..pos];
    if !is_xml_qname(name) {
        return None;
    }
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    (bytes.get(pos) == Some(&b'>')).then_some((name, pos + 1))
}

fn parse_start_tag<'a>(
    body: &'a str,
    start: usize,
    ns_prefixes: &mut Vec<&'a str>,
) -> Option<(&'a str, bool, usize)> {
    let bytes = body.as_bytes();
    let mut pos = start;
    while pos < bytes.len() && !matches!(bytes[pos], b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>') {
        pos += 1;
    }
    let name = &body[start..pos];
    if !is_xml_qname(name) {
        return None;
    }
    let mut attr_names: Vec<&'a str> = Vec::new();
    let self_closing = parse_tag_attrs(body, &mut pos, &mut attr_names, ns_prefixes)?;
    if !prefix_in_scope(name, ns_prefixes) {
        return None;
    }
    for attr_name in attr_names {
        if attr_name != "xmlns"
            && !attr_name.starts_with("xmlns:")
            && !prefix_in_scope(attr_name, ns_prefixes)
        {
            return None;
        }
    }
    Some((name, self_closing, pos))
}

fn parse_tag_attrs<'a>(
    body: &'a str,
    pos: &mut usize,
    attr_names: &mut Vec<&'a str>,
    ns_prefixes: &mut Vec<&'a str>,
) -> Option<bool> {
    let bytes = body.as_bytes();
    loop {
        let had_ws = skip_ws(bytes, pos);
        match bytes.get(*pos) {
            Some(b'>') => {
                *pos += 1;
                return Some(false);
            }
            Some(b'/') => {
                if bytes.get(*pos + 1) != Some(&b'>') {
                    return None;
                }
                *pos += 2;
                return Some(true);
            }
            None => return None,
            Some(_) if !had_ws => return None,
            Some(_) => {}
        }
        let attr_name = parse_one_attr(body, pos, attr_names)?;
        if let Some(prefix) = attr_name.strip_prefix("xmlns:") {
            if is_reserved_ns_prefix(prefix) {
                return None;
            }
            ns_prefixes.push(prefix);
        }
    }
}

fn parse_one_attr<'a>(
    body: &'a str,
    pos: &mut usize,
    attr_names: &mut Vec<&'a str>,
) -> Option<&'a str> {
    let bytes = body.as_bytes();
    let attr_start = *pos;
    while *pos < bytes.len()
        && !matches!(
            bytes[*pos],
            b' ' | b'\t' | b'\n' | b'\r' | b'=' | b'/' | b'>'
        )
    {
        *pos += 1;
    }
    let attr_name = &body[attr_start..*pos];
    if !is_xml_qname(attr_name) || attr_names.contains(&attr_name) {
        return None;
    }
    attr_names.push(attr_name);
    skip_ws(bytes, pos);
    if bytes.get(*pos) != Some(&b'=') {
        return None;
    }
    *pos += 1;
    skip_ws(bytes, pos);
    let quote = match bytes.get(*pos) {
        Some(&q @ (b'"' | b'\'')) => q,
        _ => return None,
    };
    *pos += 1;
    let val_start = *pos;
    while *pos < bytes.len() && bytes[*pos] != quote {
        if bytes[*pos] == b'<' {
            return None;
        }
        *pos += 1;
    }
    if bytes.get(*pos) != Some(&quote) || !valid_xml_text(&body[val_start..*pos], true) {
        return None;
    }
    *pos += 1;
    Some(attr_name)
}

fn skip_ws(bytes: &[u8], pos: &mut usize) -> bool {
    let start = *pos;
    while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
    *pos > start
}

fn prefix_in_scope(name: &str, ns_prefixes: &[&str]) -> bool {
    match name.split_once(':') {
        None => true,
        Some((prefix, _)) if prefix == XML_NS_PREFIX => true,
        Some((prefix, _)) => ns_prefixes.contains(&prefix),
    }
}

fn valid_xml_text(text: &str, in_attr: bool) -> bool {
    if !in_attr && text.contains("]]>") {
        return false;
    }
    let bytes = text.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        if bytes[pos] == b'&' {
            let rest = &text[pos + 1..];
            let Some(semi) = rest.find(';') else {
                return false;
            };
            if !valid_xml_entity(&rest[..semi]) {
                return false;
            }
            pos += 1 + semi + 1;
        } else {
            pos += 1;
        }
    }
    true
}

fn valid_xml_entity(entity: &str) -> bool {
    if matches!(entity, "amp" | "lt" | "gt" | "quot" | "apos") {
        return true;
    }
    let code = if let Some(hex) = entity.strip_prefix("#x") {
        (!hex.is_empty())
            .then(|| u32::from_str_radix(hex, 16).ok())
            .flatten()
    } else if let Some(dec) = entity.strip_prefix('#') {
        (!dec.is_empty()).then(|| dec.parse::<u32>().ok()).flatten()
    } else {
        None
    };
    code.is_some_and(is_xml_1_0_codepoint)
}

fn is_xml_1_0_codepoint(code: u32) -> bool {
    matches!(code, 0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

fn repair_xhtml_body(body: &str, inherited_ns: &[String]) -> String {
    let mut tokens = tokenize_borrowed(body);
    lowercase_names(&mut tokens);
    let mut out = String::with_capacity(body.len());
    let mut open: Vec<(&str, usize, bool)> = Vec::new();
    let mut ns_prefixes: Vec<&str> = inherited_ns.iter().map(String::as_str).collect();
    let mut previous = None;

    for (index, token) in tokens.tokens.iter().enumerate() {
        match &token.kind {
            BorrowedTokenKind::Open(name, attr_range) => {
                if name.starts_with('?') {
                    previous = None;
                    if let Some(raw) = body.get(token.start_byte()..token.end_byte())
                        && let Some(inner) =
                            raw.strip_prefix("<?").and_then(|s| s.strip_suffix("?>"))
                        && is_valid_pi_content(inner)
                    {
                        out.push_str(raw);
                    }
                    continue;
                }
                let empty = tokens.tokens.get(index + 1).is_some_and(|next| {
                    next.bytes == token.bytes && matches!(next.kind, BorrowedTokenKind::Close(_))
                });
                previous = empty.then_some(token.bytes);
                write_repaired_open(
                    name,
                    tokens.attrs(*attr_range),
                    empty,
                    &mut open,
                    &mut ns_prefixes,
                    &mut out,
                );
            }
            BorrowedTokenKind::Close(_) if previous == Some(token.bytes) => {}
            BorrowedTokenKind::Close(name) => {
                if let Some(pos) = open
                    .iter()
                    .rposition(|(open_name, _, _)| *open_name == &**name)
                {
                    while open.len() > pos {
                        if let Some((closed, ns_base, _)) = open.pop() {
                            weavon_data::push3(&mut out, "</", closed, ">");
                            ns_prefixes.truncate(ns_base);
                        }
                    }
                }
            }
            BorrowedTokenKind::Text(text) => {
                escape_html_into(text, Quotes::None, &mut out);
            }
            BorrowedTokenKind::Comment(text) => {
                let text = text.replace("--", "- -").replace("--", "- -");
                let end = if text.ends_with('-') { " -->" } else { "-->" };
                weavon_data::push3(&mut out, "<!--", &text, end);
            }
        }
    }
    while let Some((closed, ns_base, _)) = open.pop() {
        weavon_data::push3(&mut out, "</", closed, ">");
        ns_prefixes.truncate(ns_base);
    }
    out
}

fn write_repaired_open<'a>(
    name: &'a str,
    attrs: &'a [weavon_tagsoup::BorrowedAttr<'a>],
    empty: bool,
    open: &mut Vec<(&'a str, usize, bool)>,
    ns_prefixes: &mut Vec<&'a str>,
    out: &mut String,
) {
    if !is_xml_qname(name) {
        return;
    }
    let ns_base = ns_prefixes.len();
    for (key, _) in attrs {
        if let Some(prefix) = key.strip_prefix("xmlns:")
            && is_xml_qname(key)
            && !is_reserved_ns_prefix(prefix)
        {
            ns_prefixes.push(prefix);
        }
    }
    if !prefix_in_scope(name, ns_prefixes) {
        ns_prefixes.truncate(ns_base);
        return;
    }
    let in_foreign = open.last().is_some_and(|(_, _, foreign)| *foreign);
    let foreign = in_foreign || matches!(name, "svg" | "math");
    let self_closing = empty || (!foreign && is_void(name));
    if !self_closing && open.len() >= MAX_DEPTH {
        ns_prefixes.truncate(ns_base);
        return;
    }
    weavon_data::push2(out, "<", name);
    let mut seen: Vec<&str> = Vec::new();
    for (key, value) in attrs {
        let key = &**key;
        if !is_xml_qname(key) || seen.contains(&key) {
            continue;
        }
        if let Some(prefix) = key.strip_prefix("xmlns:")
            && is_reserved_ns_prefix(prefix)
        {
            continue;
        }
        if key != "xmlns" && !key.starts_with("xmlns:") && !prefix_in_scope(key, ns_prefixes) {
            continue;
        }
        seen.push(key);
        attribute(out, key, value);
    }
    if self_closing {
        out.push_str(" />");
        ns_prefixes.truncate(ns_base);
    } else {
        out.push('>');
        open.put((name, ns_base, foreign));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epub2_html4_attrs_table_is_strictly_sorted() {
        assert!(EPUB2_HTML4_ATTRS.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(EPUB2_HTML4_ATTRS.iter().all(|name| is_epub2_attr(name)));
        assert!(is_epub2_attr("title"));
        assert!(is_epub2_attr("xml:lang"));
        assert!(!is_epub2_attr("xml:1abc"));
        assert!(!is_epub2_attr("xml:-k"));
        assert!(!is_epub2_attr("custom"));
        assert!(!is_epub2_attr("data-note"));
        assert!(!is_epub2_attr("aria-label"));
    }

    #[test]
    fn xml_qname_accepts_unicode_and_rejects_invalid_names() {
        assert!(is_xml_qname("data-café"));
        assert!(is_xml_qname("xml:lang"));
        assert!(is_xml_qname("q:note"));
        assert!(is_xml_qname("日本語"));
        assert!(!is_xml_qname("@click"));
        assert!(!is_xml_qname(":class"));
        assert!(!is_xml_qname("1a"));
        assert!(!is_xml_qname("xml:1abc"));
        assert!(!is_xml_qname("xml:-k"));
        assert!(!is_xml_qname("a:b:c"));
    }
}
