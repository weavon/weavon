//! Namespace-URI aware single-pass XML scanner for conversion auditing.
//!
//! Tracks active `xmlns` and `xmlns:prefix` bindings across start and end
//! tags so elements and attributes match by their resolved namespace URI and
//! local name rather than by prefix spelling.

use weavon_core::Result;

/// Checks the conversion deadline.
pub(crate) type Check<'a> = &'a dyn Fn() -> Result<()>;

const TAGS_PER_CHECK: usize = 4096;

pub(crate) const W_TRANS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub(crate) const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
pub(crate) const R_TRANS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const R_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
pub(crate) const M_TRANS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
pub(crate) const M_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/math";
pub(crate) const P_TRANS: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
pub(crate) const P_STRICT: &str = "http://purl.oclc.org/ooxml/presentationml/main";
pub(crate) const A_TRANS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub(crate) const A_STRICT: &str = "http://purl.oclc.org/ooxml/drawingml/main";
pub(crate) const DGM_TRANS: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
pub(crate) const DGM_STRICT: &str = "http://purl.oclc.org/ooxml/drawingml/diagram";
pub(crate) const C_TRANS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
pub(crate) const C_STRICT: &str = "http://purl.oclc.org/ooxml/drawingml/chart";
pub(crate) const S_TRANS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub(crate) const S_STRICT: &str = "http://purl.oclc.org/ooxml/spreadsheetml/main";
pub(crate) const WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
pub(crate) const VML: &str = "urn:schemas-microsoft-com:vml";
pub(crate) const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
pub(crate) const ODF_OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
pub(crate) const ODF_TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
pub(crate) const ODF_DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
pub(crate) const ODF_STYLE: &str = "urn:oasis:names:tc:opendocument:xmlns:style:1.0";
pub(crate) const ODF_TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
pub(crate) const PKG_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const XHTML: &str = "http://www.w3.org/1999/xhtml";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum NsKind {
    None,
    Word,
    Relationships,
    Math,
    Presentation,
    Drawing,
    Diagram,
    Chart,
    Spreadsheet,
    WordShape,
    Vml,
    MarkupCompat,
    OdfOffice,
    OdfText,
    OdfDraw,
    OdfStyle,
    OdfTable,
    PkgRels,
    Xhtml,
    Other,
}

impl NsKind {
    pub(crate) fn from_uri(uri: &str) -> Self {
        match uri {
            "" => Self::None,
            W_TRANS | W_STRICT => Self::Word,
            R_TRANS | R_STRICT => Self::Relationships,
            M_TRANS | M_STRICT => Self::Math,
            P_TRANS | P_STRICT => Self::Presentation,
            A_TRANS | A_STRICT => Self::Drawing,
            DGM_TRANS | DGM_STRICT => Self::Diagram,
            C_TRANS | C_STRICT => Self::Chart,
            S_TRANS | S_STRICT => Self::Spreadsheet,
            WPS => Self::WordShape,
            VML => Self::Vml,
            MC => Self::MarkupCompat,
            ODF_OFFICE => Self::OdfOffice,
            ODF_TEXT => Self::OdfText,
            ODF_DRAW => Self::OdfDraw,
            ODF_STYLE => Self::OdfStyle,
            ODF_TABLE => Self::OdfTable,
            PKG_RELS => Self::PkgRels,
            XHTML => Self::Xhtml,
            _ => Self::Other,
        }
    }

    fn from_undeclared_prefix(prefix: &str) -> Self {
        match prefix {
            "w" => Self::Word,
            "r" => Self::Relationships,
            "m" => Self::Math,
            "p" => Self::Presentation,
            "a" => Self::Drawing,
            "dgm" => Self::Diagram,
            "c" => Self::Chart,
            "wps" => Self::WordShape,
            "v" => Self::Vml,
            "mc" => Self::MarkupCompat,
            "office" => Self::OdfOffice,
            "text" => Self::OdfText,
            "draw" => Self::OdfDraw,
            "style" => Self::OdfStyle,
            "table" => Self::OdfTable,
            _ => Self::Other,
        }
    }
}

pub(crate) struct StartTag<'s, 'a> {
    pub(crate) ns: NsKind,
    pub(crate) local: &'a str,
    attrs: &'s [(NsKind, &'a str, &'a str)],
}

impl<'a> StartTag<'_, 'a> {
    pub(crate) fn attr(&self, ns: NsKind, local: &str) -> Option<&'a str> {
        self.attrs
            .iter()
            .find(|&&(ans, alocal, _)| ans == ns && alocal == local)
            .map(|&(_, _, val)| val)
    }

    pub(crate) fn attr_or_unqualified(&self, ns: NsKind, local: &str) -> Option<&'a str> {
        self.attr(ns, local)
            .or_else(|| self.attr(NsKind::None, local))
    }

    pub(crate) fn attr_unqualified(&self, local: &str) -> Option<&'a str> {
        self.attr(NsKind::None, local)
    }
}

pub(crate) enum XmlEvent<'s, 'a> {
    Start(StartTag<'s, 'a>, &'s [(NsKind, &'a str)]),
    Text(&'s [(NsKind, &'a str)], &'a str),
}

fn find_from(text: &str, from: usize, needle: &str) -> usize {
    text.get(from..)
        .and_then(|rest| rest.find(needle))
        .map_or(text.len(), |at| from + at)
}

fn tag_end(xml: &[u8], from: usize) -> usize {
    let mut quote = None;
    let rest = xml.get(from..).unwrap_or_default();
    for (offset, &byte) in rest.iter().enumerate() {
        match (quote, byte) {
            (None, b'>') => return from + offset,
            (None, b'"' | b'\'') => quote = Some(byte),
            (Some(open), _) if byte == open => quote = None,
            _ => {}
        }
    }
    xml.len()
}

fn split_qname(name: &str) -> (&str, &str) {
    match name.split_once(':') {
        Some((prefix, local)) => (prefix, local),
        None => ("", name),
    }
}

fn lookup_ns(bindings: &[(&str, NsKind)], prefix: &str, is_attr: bool) -> NsKind {
    if prefix.is_empty() && is_attr {
        return NsKind::None;
    }
    for &(bound, kind) in bindings.iter().rev() {
        if bound == prefix {
            return kind;
        }
    }
    if prefix.is_empty() {
        NsKind::None
    } else {
        NsKind::from_undeclared_prefix(prefix)
    }
}

fn parse_raw_attrs<'a>(mut rest: &'a str, out: &mut Vec<(&'a str, &'a str)>) {
    out.clear();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        let Some(name_end) = rest.find(|c: char| c == '=' || c.is_ascii_whitespace()) else {
            break;
        };
        let Some((name, after_name)) = rest.split_at_checked(name_end) else {
            break;
        };
        let Some(after_eq) = after_name.trim_start().strip_prefix('=') else {
            break;
        };
        let after_eq = after_eq.trim_start();
        let Some(quote) = after_eq.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            break;
        };
        let Some((value, tail)) = after_eq.get(1..).and_then(|s| s.split_once(quote)) else {
            break;
        };
        out.push((name, value));
        rest = tail;
    }
}

/// Decodes common XML character and entity references into `out`.
pub(crate) fn decode_xml_text(raw: &str, out: &mut String) {
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        let Some(semi) = rest.find(';') else {
            out.push('&');
            break;
        };
        let entity = &rest[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            "nbsp" => out.push(' '),
            "pound" => out.push('£'),
            "euro" => out.push('€'),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Some(ch) = u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    out.push(ch);
                }
            }
            _ if entity.starts_with('#') => {
                if let Some(ch) = entity[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
}

struct Frame<'a> {
    ns: NsKind,
    local: &'a str,
    prev_bindings: usize,
    is_fallback: bool,
}

/// Walks `xml` in a single pass with active XML namespace scope resolution.
///
/// Skips comments, processing instructions, declarations, and the contents of
/// Markup Compatibility `Fallback` subtrees regardless of prefix spelling.
pub(crate) fn walk_xml<'a>(
    xml: &'a str,
    check: Check<'_>,
    visit: &mut dyn FnMut(XmlEvent<'_, 'a>),
) -> Result<()> {
    let bytes = xml.as_bytes();
    let mut at = 0;
    let mut tags = 0usize;
    let mut fallback_depth = 0usize;
    let mut bindings: Vec<(&'a str, NsKind)> = Vec::new();
    let mut frames: Vec<Frame<'a>> = Vec::new();
    let mut ancestors: Vec<(NsKind, &'a str)> = Vec::new();
    let mut raw_attrs: Vec<(&'a str, &'a str)> = Vec::new();
    let mut resolved_attrs: Vec<(NsKind, &'a str, &'a str)> = Vec::new();

    check()?;
    while let Some(offset) = xml.get(at..).and_then(|rest| rest.find('<')) {
        tags += 1;
        if tags.is_multiple_of(TAGS_PER_CHECK) {
            check()?;
        }
        let start = at + offset;
        if fallback_depth == 0
            && start > at
            && let Some(text) = xml.get(at..start)
        {
            visit(XmlEvent::Text(&ancestors, text));
        }
        let rest = xml.get(start..).unwrap_or("");
        if rest.starts_with("<!--") {
            at = find_from(xml, start + 4, "-->").saturating_add(3);
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let cdata_end = find_from(xml, start + 9, "]]>");
            if fallback_depth == 0
                && let Some(text) = xml.get(start + 9..cdata_end)
            {
                visit(XmlEvent::Text(&ancestors, text));
            }
            at = cdata_end.saturating_add(3);
            continue;
        }
        if rest.starts_with("<?") {
            at = find_from(xml, start + 2, "?>").saturating_add(2);
            continue;
        }
        let end = tag_end(bytes, start + 1);
        at = end.saturating_add(1);
        let inner = xml.get(start + 1..end.min(xml.len())).unwrap_or("");
        if inner.starts_with('!') || inner.is_empty() {
            continue;
        }
        if let Some(close_name) = inner.strip_prefix('/') {
            let close_name = close_name.trim();
            let (close_prefix, close_local) = split_qname(close_name);
            let close_ns = lookup_ns(&bindings, close_prefix, false);
            if let Some(pos) = frames
                .iter()
                .rposition(|f| f.local == close_local && f.ns == close_ns)
            {
                while frames.len() > pos {
                    if let Some(frame) = frames.pop() {
                        bindings.truncate(frame.prev_bindings);
                        ancestors.pop();
                        if frame.is_fallback {
                            fallback_depth = fallback_depth.saturating_sub(1);
                        }
                    }
                }
            }
            continue;
        }
        let self_closing = inner.trim_end().ends_with('/');
        let name_end = inner
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .unwrap_or(inner.len());
        let (qname, attrs_tail) = inner.split_at_checked(name_end).unwrap_or((inner, ""));
        if qname.is_empty() {
            continue;
        }

        let prev_bindings = bindings.len();
        parse_raw_attrs(attrs_tail, &mut raw_attrs);
        for &(aname, aval) in &raw_attrs {
            if aname == "xmlns" {
                bindings.push(("", NsKind::from_uri(aval)));
            } else if let Some(prefix) = aname.strip_prefix("xmlns:") {
                bindings.push((prefix, NsKind::from_uri(aval)));
            }
        }
        let (prefix, local) = split_qname(qname);
        let ns = lookup_ns(&bindings, prefix, false);
        let is_fallback = ns == NsKind::MarkupCompat && local == "Fallback";

        if is_fallback {
            if !self_closing {
                fallback_depth += 1;
                frames.push(Frame {
                    ns,
                    local,
                    prev_bindings,
                    is_fallback: true,
                });
                ancestors.push((ns, local));
            } else {
                bindings.truncate(prev_bindings);
            }
            continue;
        }

        if fallback_depth == 0 {
            resolved_attrs.clear();
            for &(aname, aval) in &raw_attrs {
                if aname == "xmlns" || aname.starts_with("xmlns:") {
                    continue;
                }
                let (aprefix, alocal) = split_qname(aname);
                let ans = lookup_ns(&bindings, aprefix, true);
                resolved_attrs.push((ans, alocal, aval));
            }
            let tag = StartTag {
                ns,
                local,
                attrs: &resolved_attrs,
            };
            visit(XmlEvent::Start(tag, &ancestors));
        }

        if self_closing {
            bindings.truncate(prev_bindings);
        } else {
            frames.push(Frame {
                ns,
                local,
                prev_bindings,
                is_fallback: false,
            });
            ancestors.push((ns, local));
        }
    }
    check()?;
    Ok(())
}
