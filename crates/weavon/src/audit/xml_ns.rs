//! Namespace-URI aware single-pass XML scanner for conversion auditing.

#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
use weavon_ast::match_name;
use weavon_core::Result;

/// Checks the conversion deadline.
#[cfg(not(test))]
pub(crate) type Check<'a> = &'a weavon_core::Context;
#[cfg(test)]
pub(crate) type Check<'a> = &'a dyn Fn() -> Result<()>;

#[inline]
fn run_check(check: Check<'_>) -> Result<()> {
    #[cfg(not(test))]
    {
        check.check_deadline()
    }
    #[cfg(test)]
    {
        check()
    }
}

const TAGS_PER_CHECK: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum NsKind {
    None = 0,
    Word = 1,
    Relationships = 2,
    Math = 3,
    Presentation = 4,
    Drawing = 5,
    Diagram = 6,
    Chart = 7,
    Spreadsheet = 8,
    WordShape = 9,
    Vml = 10,
    MarkupCompat = 11,
    OdfOffice = 12,
    OdfText = 13,
    OdfDraw = 14,
    OdfStyle = 15,
    OdfTable = 16,
    PkgRels = 17,
    Xhtml = 18,
    Other = 19,
}

impl NsKind {
    const ALL: [Self; 20] = [
        Self::None,
        Self::Word,
        Self::Relationships,
        Self::Math,
        Self::Presentation,
        Self::Drawing,
        Self::Diagram,
        Self::Chart,
        Self::Spreadsheet,
        Self::WordShape,
        Self::Vml,
        Self::MarkupCompat,
        Self::OdfOffice,
        Self::OdfText,
        Self::OdfDraw,
        Self::OdfStyle,
        Self::OdfTable,
        Self::PkgRels,
        Self::Xhtml,
        Self::Other,
    ];

    fn from_code(code: Option<u8>) -> Self {
        code.and_then(|b| b.checked_sub(b'a'))
            .and_then(|i| Self::ALL.get(i as usize).copied())
            .unwrap_or(Self::Other)
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn from_uri(uri: &str) -> Self {
        if uri.is_empty() {
            return Self::None;
        }
        if !uri.contains(':') {
            return Self::Other;
        }
        Self::from_code(weavon_data::cold::lookup_byte(
            weavon_data::cold::AUDIT_NS,
            uri,
        ))
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn from_undeclared_prefix(prefix: &str) -> Self {
        if prefix.is_empty() {
            return Self::None;
        }
        if prefix.contains(':') {
            return Self::Other;
        }
        Self::from_code(weavon_data::cold::lookup_byte(
            weavon_data::cold::AUDIT_NS,
            prefix,
        ))
    }
}

pub(crate) struct StartTag<'s, 'a> {
    pub(crate) ns: NsKind,
    pub(crate) local: &'a str,
    pub(crate) depth: usize,
    pub(crate) self_closing: bool,
    attrs_tail: &'a str,
    bindings: &'s [(&'a str, NsKind)],
}

impl<'a> StartTag<'_, 'a> {
    #[cold]
    #[inline(never)]
    pub(crate) fn attr(&self, target_ns: NsKind, target_local: &str) -> Option<&'a str> {
        let mut rest = self.attrs_tail;
        while let Some((aname, aval)) = next_attr(&mut rest) {
            if aname == "xmlns" || aname.starts_with("xmlns:") {
                continue;
            }
            let (aprefix, alocal) = split_qname(aname);
            if alocal == target_local && lookup_ns(self.bindings, aprefix, true) == target_ns {
                return Some(aval);
            }
        }
        None
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn attr_or_unqualified(&self, ns: NsKind, local: &str) -> Option<&'a str> {
        self.attr(ns, local)
            .or_else(|| self.attr(NsKind::None, local))
    }

    #[cfg(any(feature = "format-office", feature = "format-html"))]
    #[cold]
    #[inline(never)]
    pub(crate) fn attr_unqualified(&self, local: &str) -> Option<&'a str> {
        self.attr(NsKind::None, local)
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn attr_ci(&self, target_local: &str) -> Option<&'a str> {
        let mut rest = self.attrs_tail;
        while let Some((aname, aval)) = next_attr(&mut rest) {
            if aname == "xmlns" || aname.starts_with("xmlns:") {
                continue;
            }
            if split_qname(aname).1.eq_ignore_ascii_case(target_local) {
                return Some(aval);
            }
        }
        None
    }
}

pub(crate) type Ancestor<'a> = (NsKind, &'a str, usize);

pub(crate) enum XmlEvent<'s, 'a> {
    Start(StartTag<'s, 'a>),
    Text(&'s [Ancestor<'a>], &'a str),
}

fn find_from(text: &str, from: usize, needle: &str) -> usize {
    if from >= text.len() {
        text.len()
    } else {
        text[from..].find(needle).map_or(text.len(), |at| from + at)
    }
}

fn tag_end(xml: &[u8], from: usize) -> usize {
    let mut quote = 0u8;
    let mut i = from;
    while i < xml.len() {
        let byte = xml[i];
        if quote == 0 {
            if byte == b'>' {
                return i;
            }
            if byte == b'"' || byte == b'\'' {
                quote = byte;
            }
        } else if byte == quote {
            quote = 0;
        }
        i += 1;
    }
    xml.len()
}

fn split_qname(name: &str) -> (&str, &str) {
    name.split_once(':').unwrap_or(("", name))
}

#[cold]
#[inline(never)]
fn lookup_ns(bindings: &[(&str, NsKind)], prefix: &str, is_attr: bool) -> NsKind {
    if prefix.is_empty() && is_attr {
        return NsKind::None;
    }
    for &(bound, kind) in bindings.iter().rev() {
        if bound == prefix {
            return kind;
        }
    }
    NsKind::from_undeclared_prefix(prefix)
}

#[cold]
#[inline(never)]
fn next_attr<'a>(rest: &mut &'a str) -> Option<(&'a str, &'a str)> {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
        i += 1;
    }
    let name_start = i;
    while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i == name_start {
        return None;
    }
    let name = &rest[name_start..i];
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) != Some(&b'=') {
        return None;
    }
    i += 1;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let quote = *bytes.get(i)?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let val_start = i + 1;
    let rel_end = bytes[val_start..].iter().position(|&b| b == quote)?;
    let val_end = val_start + rel_end;
    let value = &rest[val_start..val_end];
    *rest = &rest[val_end + 1..];
    Some((name, value))
}

/// Looks up `key` in a NUL-separated table where each entry ends with its
/// single-`char` value (for example `"amp&\0lt<"`).
#[cold]
#[inline(never)]
pub(crate) fn lookup_packed_char(table: &str, key: &str, ci: bool) -> Option<char> {
    for entry in table.split('\0') {
        let ch = entry.chars().next_back()?;
        let name = &entry[..entry.len() - ch.len_utf8()];
        if if ci {
            name.eq_ignore_ascii_case(key)
        } else {
            name == key
        } {
            return Some(ch);
        }
    }
    None
}

/// Decodes common XML character and entity references into `out`.
#[cold]
#[inline(never)]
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
        let named = lookup_packed_char(
            "amp&\0lt<\0gt>\0quot\"\0apos'\0cent¢\0pound£\0euro€\0yen¥\0copy©\0reg®\0trade™\0deg°\0plusmn±\0times×\0divide÷\0minus\u{2212}",
            entity,
            false,
        )
        .or_else(|| {
            (!entity.is_empty() && entity.bytes().all(|b| b.is_ascii_alphabetic())).then_some(' ')
        });
        let ch = named.or_else(|| {
            let b = entity.strip_prefix('#')?.as_bytes();
            let (digits, base) = match b.first() {
                Some(b'x' | b'X') => (&b[1..], 16u32),
                _ => (b, 10u32),
            };
            if digits.is_empty() {
                return None;
            }
            let mut v = 0u32;
            for &d in digits {
                let n = match d {
                    b'0'..=b'9' => u32::from(d - b'0'),
                    b'a'..=b'f' if base == 16 => u32::from(d - b'a' + 10),
                    b'A'..=b'F' if base == 16 => u32::from(d - b'A' + 10),
                    _ => return None,
                };
                v = v.checked_mul(base)?.checked_add(n)?;
            }
            char::from_u32(v)
        });
        if let Some(c) = ch {
            out.push(c);
        } else {
            out.push('&');
            out.push_str(entity);
            out.push(';');
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
}

/// Walks `xml` in a single pass with active XML namespace scope resolution.
///
/// Skips comments, processing instructions, declarations, and the contents of
/// Markup Compatibility `Fallback` subtrees regardless of prefix spelling.
#[cold]
#[inline(never)]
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
    let mut stack: Vec<Ancestor<'a>> = Vec::new();

    run_check(check)?;
    while at < xml.len() {
        let Some(offset) = xml[at..].find('<') else {
            if fallback_depth == 0 && at < xml.len() {
                visit(XmlEvent::Text(&stack, &xml[at..]));
            }
            break;
        };
        tags += 1;
        if tags.is_multiple_of(TAGS_PER_CHECK) {
            run_check(check)?;
        }
        let start = at + offset;
        if fallback_depth == 0 && start > at {
            visit(XmlEvent::Text(&stack, &xml[at..start]));
        }
        let rest = &xml[start..];
        if let Some((open_len, close)) = if rest.starts_with("<!--") {
            Some((4, "-->"))
        } else if rest.starts_with("<?") {
            Some((2, "?>"))
        } else {
            None
        } {
            at = find_from(xml, start + open_len, close).saturating_add(close.len());
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let cdata_end = find_from(xml, start + 9, "]]>");
            if fallback_depth == 0 && cdata_end > start + 9 {
                visit(XmlEvent::Text(&stack, &xml[start + 9..cdata_end]));
            }
            at = cdata_end.saturating_add(3);
            continue;
        }
        let end = tag_end(bytes, start + 1);
        at = end.saturating_add(1);
        let inner = &xml[start + 1..end];
        if inner.starts_with('!') || inner.is_empty() {
            continue;
        }
        if let Some(close_name) = inner.strip_prefix('/') {
            let (cp, cl) = split_qname(close_name.trim());
            let cns = lookup_ns(&bindings, cp, false);
            if let Some(pos) = stack.iter().rposition(|&(ns, l, _)| {
                ns == cns && (l == cl || (ns == NsKind::None && l.eq_ignore_ascii_case(cl)))
            }) {
                for &(ns, l, _) in &stack[pos..] {
                    if ns == NsKind::MarkupCompat && l == "Fallback" {
                        fallback_depth = fallback_depth.saturating_sub(1);
                    }
                }
                bindings.truncate(stack[pos].2);
                stack.truncate(pos);
            }
            continue;
        }
        let self_closing = inner.trim_end().ends_with('/');
        let name_end = inner
            .bytes()
            .position(|b| b.is_ascii_whitespace() || b == b'/')
            .unwrap_or(inner.len());
        let (qname, attrs_tail) = (&inner[..name_end], &inner[name_end..]);
        if qname.is_empty() {
            continue;
        }
        let prev_bindings = bindings.len();
        let mut scan_attrs = attrs_tail;
        while let Some((aname, aval)) = next_attr(&mut scan_attrs) {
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
            }
        } else if fallback_depth == 0 {
            visit(XmlEvent::Start(StartTag {
                ns,
                local,
                depth: stack.len(),
                self_closing,
                attrs_tail,
                bindings: &bindings,
            }));
        }
        if self_closing {
            bindings.truncate(prev_bindings);
        } else {
            stack.push((ns, local, prev_bindings));
        }
    }
    run_check(check)?;
    Ok(())
}

/// Relationship kind tags recognized by [`scan_rels`].
#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
pub(crate) const REL_MAIN: u8 = 0;
#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
pub(crate) const REL_COMMENTS: u8 = 1;
#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
pub(crate) const REL_FOOTNOTES: u8 = 2;
#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
pub(crate) const REL_ENDNOTES: u8 = 3;
#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
pub(crate) const REL_HEADER: u8 = 4;
#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
pub(crate) const REL_FOOTER: u8 = 5;
#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
pub(crate) const REL_STYLES: u8 = 6;

/// Walks internal OPC `<Relationship>` entries in `rels_xml`, appending
/// `(REL_*, resolved_target)` pairs to `out`.
#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
#[cold]
#[inline(never)]
pub(crate) fn scan_rels(
    rels_xml: &str,
    base_dir: &str,
    check: Check<'_>,
    out: &mut Vec<(u8, String)>,
) -> Result<()> {
    walk_xml(rels_xml, check, &mut |event| {
        let XmlEvent::Start(tag) = event else {
            return;
        };
        if tag.local != "Relationship"
            || tag
                .attr_unqualified("TargetMode")
                .is_some_and(|m| m.eq_ignore_ascii_case("External"))
        {
            return;
        }
        if let (Some(ty), Some(target)) =
            (tag.attr_unqualified("Type"), tag.attr_unqualified("Target"))
            && let Some(kind) = match_name! {
                ty.rsplit_once('/').map_or("", |(_, s)| s),
                "officeDocument" => Some(REL_MAIN),
                "comments" => Some(REL_COMMENTS),
                "footnotes" => Some(REL_FOOTNOTES),
                "endnotes" => Some(REL_ENDNOTES),
                "header" => Some(REL_HEADER),
                "footer" => Some(REL_FOOTER),
                "styles" => Some(REL_STYLES),
                _ => None,
            }
        {
            out.push((kind, resolve_rel_path(base_dir, target)));
        }
    })
}

#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
#[cold]
#[inline(never)]
pub(crate) fn resolve_docx_rels(
    part: &mut dyn FnMut(&str) -> Option<String>,
    check: Check<'_>,
) -> Result<Vec<(u8, String)>> {
    let mut rels: Vec<(u8, String)> = Vec::new();
    if let Some(xml) = part("_rels/.rels") {
        scan_rels(&xml, "", check, &mut rels)?;
    }
    let main = rel_part(&rels, REL_MAIN, "word/document.xml").to_owned();
    let (base_dir, file) = main.rsplit_once('/').unwrap_or(("", &main));
    let mut main_rels = String::new();
    if !base_dir.is_empty() {
        main_rels.push_str(base_dir);
        main_rels.push('/');
    }
    main_rels.push_str("_rels/");
    main_rels.push_str(file);
    main_rels.push_str(".rels");
    if let Some(xml) = part(&main_rels) {
        scan_rels(&xml, base_dir, check, &mut rels)?;
    }
    Ok(rels)
}

#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
#[cold]
#[inline(never)]
pub(crate) fn rel_part<'a>(rels: &'a [(u8, String)], tag: u8, default: &'a str) -> &'a str {
    rels.iter()
        .find(|(t, _)| *t == tag)
        .map_or(default, |(_, p)| p.as_str())
}

#[cfg(any(feature = "format-office", all(test, feature = "format-markdown")))]
#[cold]
#[inline(never)]
fn resolve_rel_path(base_dir: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_owned();
    }
    let mut out = base_dir.to_owned();
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(slash) = out.rfind('/') {
                    out.truncate(slash);
                } else {
                    out.clear();
                }
            }
            other => {
                if !out.is_empty() {
                    out.push('/');
                }
                out.push_str(other);
            }
        }
    }
    out
}
