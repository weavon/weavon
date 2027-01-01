//! Single-pass HTML, MathML, and Office XML scanner for source inventory.

use weavon_core::{Context, Result};

use super::super::xml_ns::{
    Ancestor, Check, NsKind, StartTag, XmlEvent, decode_xml_text, lookup_packed_char, walk_xml,
};
use super::scan::{
    ANN_COMMENT, ANN_DEL, ANN_INS, META_ALT_BIT, META_TITLE, MetaSlots, TextScan,
    encode_annotation, push_math_operands,
};

#[derive(Default)]
pub(super) struct XmlScan {
    pub(super) text: String,
    pub(super) meta: MetaSlots,
    #[cfg(feature = "format-office")]
    pub(super) notes: usize,
    #[cfg(feature = "format-office")]
    pub(super) has_media: bool,
    #[cfg(feature = "format-office")]
    pub(super) hidden_slide: bool,
    pub(super) math_count: usize,
    pub(super) math_text: String,
    pub(super) table_count: usize,
    pub(super) image_count: usize,
    pub(super) links: Vec<String>,
    pub(super) revisions: Vec<String>,
    pub(super) comments: Vec<String>,
}

pub(super) const MODE_ALL: u8 = 0;
pub(super) const MODE_WORD_FOOTNOTES: u8 = 1;
pub(super) const MODE_WORD_ENDNOTES: u8 = 2;
pub(super) const MODE_ODF_HEADER: u8 = 3;
pub(super) const MODE_ODF_FOOTER: u8 = 4;
pub(super) const MODE_SKIP_DEL: u8 = 5;
pub(super) const MODE_SKIP_INS: u8 = 6;
pub(super) const MODE_META_PART: u8 = 7;
pub(super) const MODE_ZIP_BODY: u8 = 8;
pub(super) const MODE_EPUB_TITLE: u8 = 9;

const ROLE_IGNORE: u8 = 1;
const ROLE_TITLE_BLOCK: u8 = 2;
const ROLE_META_BASE: u8 = 3;
const ROLE_MATH_TEX: u8 = 9;
const ROLE_MATH_SPAN: u8 = 10;

/// Packs `(depth, role)` into one `usize` so `roles` reuses `Vec<usize>`.
#[derive(Default)]
struct ScanState {
    roles: Vec<usize>,
    math_depth: Option<usize>,
    cur_math_mml: String,
    cur_math_tex: String,
    docx_p_depth: Option<usize>,
    docx_p_role: Option<u8>,
}

impl ScanState {
    fn push_role(&mut self, depth: usize, role: u8) {
        self.roles.push((depth << 4) | usize::from(role));
    }

    fn top_role(&self) -> Option<u8> {
        self.roles.last().map(|&v| (v & 0xf) as u8)
    }

    fn has_role(&self, target: u8) -> bool {
        self.roles.iter().any(|&v| (v & 0xf) as u8 == target)
    }

    #[cold]
    #[inline(never)]
    fn unwind(&mut self, depth: usize, out: &mut XmlScan) {
        while self.roles.last().is_some_and(|&v| (v >> 4) >= depth) {
            self.roles.pop();
        }
        if self.math_depth.is_some_and(|d| depth <= d) {
            self.flush_math(out);
        }
        if self.docx_p_depth.is_some_and(|d| depth <= d) {
            self.docx_p_depth = None;
            self.docx_p_role = None;
        }
    }

    #[cold]
    #[inline(never)]
    fn flush_math(&mut self, out: &mut XmlScan) {
        if self.math_depth.take().is_some() {
            if !self.cur_math_tex.is_empty() {
                push_math_operands(&self.cur_math_tex, &mut out.math_text);
            } else if !self.cur_math_mml.is_empty() {
                out.math_text.push_str(&self.cur_math_mml);
                out.math_text.push(' ');
            }
            self.cur_math_tex.clear();
            self.cur_math_mml.clear();
        }
    }
}

#[cold]
#[inline(never)]
fn lower_buf<'a>(s: &str, buf: &'a mut [u8; 20]) -> &'a str {
    let n = s.len().min(buf.len());
    for (dst, &src) in buf[..n].iter_mut().zip(s.as_bytes()) {
        *dst = src.to_ascii_lowercase();
    }
    std::str::from_utf8(&buf[..n]).unwrap_or("")
}

#[cold]
#[inline(never)]
fn contains_ci(hay: &str, needle: &[u8]) -> bool {
    hay.as_bytes()
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

#[cold]
#[inline(never)]
fn decode_opt(raw: Option<&str>) -> String {
    let Some(val) = raw else {
        return String::new();
    };
    let mut decoded = String::new();
    decode_xml_text(val.trim(), &mut decoded);
    decoded
}

#[cold]
#[inline(never)]
pub(super) fn push_decoded_attr(raw: Option<&str>, out: &mut Vec<String>) {
    let decoded = decode_opt(raw);
    if !decoded.is_empty() {
        out.push(decoded);
    }
}

#[cold]
#[inline(never)]
fn decode_into_meta(meta: &mut MetaSlots, slot: u8, raw: &str, pad: bool) {
    let mut buf = String::new();
    decode_xml_text(raw, &mut buf);
    meta.push(slot, &buf, pad);
}

#[cold]
#[inline(never)]
fn html_annotation(role: u8, tag: &StartTag<'_, '_>) -> String {
    let author = decode_opt(tag.attr_ci("data-author").or_else(|| tag.attr_ci("author")));
    let date = decode_opt(tag.attr_ci("data-date").or_else(|| tag.attr_ci("date")));
    encode_annotation(role, &author, &date)
}

#[cold]
#[inline(never)]
fn word_annotation(role: u8, tag: &StartTag<'_, '_>) -> String {
    let author = decode_opt(tag.attr_or_unqualified(NsKind::Word, "author"));
    let date = decode_opt(tag.attr_or_unqualified(NsKind::Word, "date"));
    encode_annotation(role, &author, &date)
}

fn has_word(class: Option<&str>, target: &str) -> bool {
    class.is_some_and(|c| c.split_ascii_whitespace().any(|w| w == target))
}

#[cold]
#[inline(never)]
fn meta_role_from_name(name: &str) -> Option<u8> {
    lookup_packed_char(
        "title\x03\0subtitle\x04\0author\x05\0date\x06\0dcterms.date\x06\0abstract\x07\0keywords\x08\0keyword\x08\0abstract-title\x01\0abstracttitle\x01",
        name,
        true,
    )
    .map(|c| c as u8)
}

#[cold]
#[inline(never)]
pub(super) fn scan_html_text(html: &str, context: &Context) -> Result<TextScan> {
    #[cfg(not(test))]
    let check = context;
    #[cfg(test)]
    let check_fn = || context.check_deadline();
    #[cfg(test)]
    let check: Check<'_> = &check_fn;
    let mut x = scan_xml(html, MODE_ALL, check)?;
    let mut annotations = x.revisions;
    annotations.append(&mut x.comments);
    Ok(TextScan {
        body_text: x.text,
        fallback_punct: String::new(),
        meta: x.meta,
        links: x.links,
        image_count: x.image_count,
        math_count: x.math_count,
        math_text: x.math_text,
        table_count: x.table_count,
        annotations,
    })
}

#[cold]
#[inline(never)]
fn handle_html_start(
    tag: &StartTag<'_, '_>,
    low: &str,
    mode: u8,
    in_math_span: bool,
    st: &mut ScanState,
    out: &mut XmlScan,
) {
    if in_math_span {
        match low {
            "sup" => out.math_text.push_str(" ^ "),
            "sub" => out.math_text.push_str(" _ "),
            _ => {}
        }
        return;
    }
    let id = tag.attr_ci("id");
    let class = tag.attr_ci("class");
    let is_title_container = !tag.self_closing
        && match low {
            "header" => id == Some("title-block-header"),
            "div" => {
                id == Some("header")
                    || has_word(class, "titlepage")
                    || has_word(class, "title-slide")
            }
            "section" => {
                id.is_some_and(|v| v.ends_with("title-slide"))
                    || has_word(class, "titlepage")
                    || class == Some("title")
            }
            _ => false,
        };
    if is_title_container {
        st.push_role(tag.depth, ROLE_TITLE_BLOCK);
        return;
    }
    let in_title = mode == MODE_EPUB_TITLE || st.has_role(ROLE_TITLE_BLOCK);
    if in_title
        && !tag.self_closing
        && let Some(c) = class
        && let Some(r) = c.split_ascii_whitespace().find_map(meta_role_from_name)
    {
        st.push_role(tag.depth, r);
        if r >= ROLE_META_BASE {
            out.meta.push(r - ROLE_META_BASE, " ", false);
        }
    }
    match low {
        "img" => {
            if has_word(class, "math") {
                if !st.has_role(ROLE_MATH_SPAN) {
                    out.math_count += 1;
                }
                let tex = decode_opt(tag.attr_ci("alt").or_else(|| tag.attr_ci("title")));
                if !tex.is_empty() {
                    push_math_operands(&tex, &mut out.math_text);
                }
            } else {
                out.image_count += 1;
                if !in_title && let Some(alt) = tag.attr_ci("alt") {
                    out.text.push(' ');
                    decode_xml_text(alt, &mut out.text);
                    out.text.push(' ');
                }
            }
        }
        "svg" => {
            out.image_count += 1;
        }
        "eq" if tag.attr_ci("env").is_some() => {
            if !st.has_role(ROLE_MATH_SPAN) {
                out.math_count += 1;
            }
            if !tag.self_closing {
                st.push_role(tag.depth, ROLE_MATH_SPAN);
            }
        }
        "a" => push_decoded_attr(tag.attr_ci("href"), &mut out.links),
        "table" => out.table_count += 1,
        "ins" => out.revisions.push(html_annotation(ANN_INS, tag)),
        "del" => out.revisions.push(html_annotation(ANN_DEL, tag)),
        "meta" => {
            if let Some(r) = tag.attr_ci("name").and_then(meta_role_from_name)
                && r >= ROLE_META_BASE
                && let Some(c) = tag.attr_ci("content")
            {
                decode_into_meta(&mut out.meta, (r - ROLE_META_BASE) | META_ALT_BIT, c, true);
            }
        }
        "span" | "div" => {
            if let Some(c) = class {
                for word in c.split_ascii_whitespace() {
                    match word {
                        "math" => {
                            out.math_count += 1;
                            if !tag.self_closing {
                                st.push_role(tag.depth, ROLE_MATH_SPAN);
                            }
                        }
                        "insertion" => out.revisions.push(html_annotation(ANN_INS, tag)),
                        "deletion" => out.revisions.push(html_annotation(ANN_DEL, tag)),
                        "comment-start" => out.comments.push(html_annotation(ANN_COMMENT, tag)),
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
}

#[cold]
#[inline(never)]
fn handle_start(
    tag: &StartTag<'_, '_>,
    mode: u8,
    note_local: Option<&str>,
    st: &mut ScanState,
    out: &mut XmlScan,
) {
    st.unwind(tag.depth, out);
    #[cfg(feature = "format-office")]
    if let Some(nt) = note_local
        && tag.ns == NsKind::Word
        && tag.local == nt
        && tag.attr_or_unqualified(NsKind::Word, "type").is_none()
    {
        out.notes += 1;
    }
    #[cfg(not(feature = "format-office"))]
    let _ = note_local;
    if mode == MODE_META_PART {
        if tag.local == "user-defined"
            && !tag.self_closing
            && let Some(r) = tag.attr_ci("name").and_then(meta_role_from_name)
        {
            st.push_role(tag.depth, r);
        }
        return;
    }
    if mode == MODE_ZIP_BODY {
        if tag.ns == NsKind::Word && tag.local == "p" && !tag.self_closing {
            st.docx_p_depth = Some(tag.depth);
            st.docx_p_role = None;
        } else if tag.ns == NsKind::Word
            && tag.local == "pStyle"
            && st.docx_p_depth.is_some()
            && let Some(r) = tag
                .attr_or_unqualified(NsKind::Word, "val")
                .and_then(meta_role_from_name)
        {
            st.docx_p_role = Some(r);
            if r >= ROLE_META_BASE {
                out.meta.push(r - ROLE_META_BASE, " ", false);
            }
        } else if tag.ns == NsKind::OdfText
            && tag.local == "p"
            && !tag.self_closing
            && let Some(r) = tag
                .attr_or_unqualified(NsKind::OdfText, "style-name")
                .and_then(meta_role_from_name)
        {
            st.push_role(tag.depth, r);
            if r >= ROLE_META_BASE {
                out.meta.push(r - ROLE_META_BASE, " ", false);
            }
        }
    }
    let mut lbuf = [0u8; 20];
    let low = lower_buf(tag.local, &mut lbuf);
    if st.math_depth.is_some() {
        match low {
            "annotation" if !tag.self_closing => {
                let is_tex = tag
                    .attr_ci("encoding")
                    .is_some_and(|e| contains_ci(e, b"tex"));
                st.push_role(tag.depth, if is_tex { ROLE_MATH_TEX } else { ROLE_IGNORE });
            }
            "title" if !tag.self_closing => {
                let role = if st.cur_math_tex.is_empty() {
                    ROLE_MATH_TEX
                } else {
                    ROLE_IGNORE
                };
                st.push_role(tag.depth, role);
            }
            "annotation-xml" | "defs" | "desc" if !tag.self_closing => {
                st.push_role(tag.depth, ROLE_IGNORE);
            }
            "msup" => st.cur_math_mml.push_str(" ^ "),
            "msub" => st.cur_math_mml.push_str(" _ "),
            "msubsup" => st.cur_math_mml.push_str(" _ ^ "),
            _ => {}
        }
        return;
    }
    if low == "math" {
        if !st.has_role(ROLE_MATH_SPAN) {
            out.math_count += 1;
        }
        if !tag.self_closing {
            st.math_depth = Some(tag.depth);
        }
        return;
    }
    if low == "svg"
        && matches!(tag.ns, NsKind::Xhtml | NsKind::None | NsKind::Other)
        && has_word(tag.attr_ci("class"), "math")
    {
        if !st.has_role(ROLE_MATH_SPAN) {
            out.math_count += 1;
        }
        if let Some(label) = tag.attr_ci("aria-label") {
            decode_xml_text(label, &mut st.cur_math_tex);
        }
        st.math_depth = Some(tag.depth);
        if tag.self_closing {
            st.flush_math(out);
        }
        return;
    }
    let in_meta_or_ignore = st.roles.iter().any(|&v| {
        let r = (v & 0xf) as u8;
        r == ROLE_IGNORE || r == ROLE_TITLE_BLOCK || (ROLE_META_BASE..ROLE_MATH_TEX).contains(&r)
    });
    let in_math_span = st.top_role() == Some(ROLE_MATH_SPAN);
    if !in_meta_or_ignore
        && !in_math_span
        && (matches!(tag.ns, NsKind::Xhtml | NsKind::None)
            || weavon_ast::is_name!(
                tag.local,
                "p" | "br" | "cr" | "tab" | "tr" | "tc" | "li" | "c" | "row" | "si"
            ))
    {
        out.text.push(' ');
    }
    match (tag.ns, tag.local) {
        (NsKind::Word, l) if weavon_ast::is_name!(l, "ins" | "moveTo") => {
            out.revisions.push(word_annotation(ANN_INS, tag));
        }
        (NsKind::Word, l) if weavon_ast::is_name!(l, "del" | "moveFrom") => {
            out.revisions.push(word_annotation(ANN_DEL, tag));
        }
        (NsKind::Word, "comment") => out.comments.push(word_annotation(ANN_COMMENT, tag)),
        (NsKind::Presentation, "cm") | (NsKind::OdfOffice, "annotation") => {
            out.comments.push(encode_annotation(ANN_COMMENT, "", ""));
        }
        (NsKind::OdfText, "changed-region") => {
            out.revisions.push(encode_annotation(ANN_INS, "", ""));
        }
        (NsKind::Math, "oMath") => out.math_count += 1,
        (NsKind::Math, "sSup") => out.math_text.push_str(" ^ "),
        (NsKind::Math, "sSub") => out.math_text.push_str(" _ "),
        (NsKind::Math, "sSubSup") => out.math_text.push_str(" _ ^ "),
        (NsKind::Word, "tbl") | (NsKind::OdfTable, "table") | (NsKind::Drawing, "tbl") => {
            out.table_count += 1;
        }
        (NsKind::Word, "drawing") | (NsKind::Drawing, "blip") | (NsKind::Vml, "imagedata") => {
            #[cfg(feature = "format-office")]
            {
                out.has_media = true;
            }
        }
        (NsKind::Presentation, "sld") => {
            #[cfg(feature = "format-office")]
            {
                out.hidden_slide = matches!(tag.attr_unqualified("show"), Some("0" | "false"));
            }
        }
        (NsKind::OdfText, "a") => push_decoded_attr(tag.attr_ci("href"), &mut out.links),
        (NsKind::Other, "svg") if !in_math_span => out.image_count += 1,
        (NsKind::Xhtml | NsKind::None, _) => {
            handle_html_start(tag, low, mode, in_math_span, st, out);
        }
        _ => {}
    }
}

#[cold]
#[inline(never)]
fn handle_text(
    ancestors: &[Ancestor<'_>],
    text: &str,
    mode: u8,
    note_local: Option<&str>,
    st: &mut ScanState,
    out: &mut XmlScan,
) {
    st.unwind(ancestors.len(), out);
    let (ns, local) = ancestors
        .last()
        .map_or((NsKind::None, ""), |&(ns, l, _)| (ns, l));
    if mode == MODE_META_PART {
        let slot = st
            .top_role()
            .and_then(|r| {
                (ROLE_META_BASE..ROLE_MATH_TEX)
                    .contains(&r)
                    .then_some(r - ROLE_META_BASE)
            })
            .or_else(|| {
                lookup_packed_char(
                    "title0\0creator2\0keywords5\0keyword5\0description4\0subject1\0date3",
                    local,
                    false,
                )
                .map(|c| c as u8 - b'0')
            });
        if let Some(idx) = slot {
            decode_into_meta(&mut out.meta, idx | META_ALT_BIT, text, true);
        }
        return;
    }
    let odf_want = match mode {
        MODE_ODF_HEADER => Some("header"),
        MODE_ODF_FOOTER => Some("footer"),
        _ => None,
    };
    let mut in_odf = false;
    let mut in_head = false;
    let mut in_note = note_local.is_none();
    for &(ans, l, _) in ancestors {
        if let Some(want) = odf_want {
            if ans == NsKind::OdfStyle && l.starts_with(want) {
                in_odf = true;
            }
            continue;
        }
        if Some(l) == note_local && ans == NsKind::Word {
            in_note = true;
        }
        if matches!(ans, NsKind::Xhtml | NsKind::None) && l.eq_ignore_ascii_case("head") {
            in_head = true;
        }
        if (ans == NsKind::Word
            && ((mode == MODE_SKIP_DEL && l == "del")
                || (mode == MODE_SKIP_INS && l == "ins")
                || weavon_ast::is_name!(l, "instrText" | "delInstrText" | "fldSimple")))
            || l.eq_ignore_ascii_case("script")
            || l.eq_ignore_ascii_case("style")
        {
            return;
        }
    }
    if odf_want.is_some() {
        if in_odf {
            decode_xml_text(text, &mut out.text);
            out.text.push(' ');
        }
        return;
    }
    if !in_note {
        return;
    }
    if in_head {
        if matches!(ns, NsKind::Xhtml | NsKind::None) && local.eq_ignore_ascii_case("title") {
            decode_into_meta(&mut out.meta, META_TITLE | META_ALT_BIT, text, true);
        }
        return;
    }
    if st.math_depth.is_some() {
        let mut lbuf = [0u8; 20];
        match st.top_role() {
            Some(ROLE_MATH_TEX) => decode_xml_text(text, &mut st.cur_math_tex),
            Some(ROLE_IGNORE) => {}
            _ if matches!(
                lower_buf(local, &mut lbuf),
                "mi" | "mn" | "mo" | "mtext" | "text" | "tspan"
            ) =>
            {
                st.cur_math_mml.push(' ');
                decode_xml_text(text, &mut st.cur_math_mml);
                st.cur_math_mml.push(' ');
            }
            _ => {}
        }
        return;
    }
    if let Some(role) = st.top_role() {
        match role {
            ROLE_IGNORE | ROLE_TITLE_BLOCK => return,
            ROLE_MATH_SPAN => {
                let mut decoded = String::new();
                decode_xml_text(text, &mut decoded);
                push_math_operands(&decoded, &mut out.math_text);
                return;
            }
            r if (ROLE_META_BASE..ROLE_MATH_TEX).contains(&r) => {
                decode_into_meta(
                    &mut out.meta,
                    r - ROLE_META_BASE,
                    text,
                    matches!(ns, NsKind::Xhtml | NsKind::None),
                );
                return;
            }
            _ => {}
        }
    }
    if mode == MODE_ZIP_BODY
        && let Some(r) = st.docx_p_role
        && ns == NsKind::Word
        && matches!(local, "t" | "delText")
    {
        if r >= ROLE_META_BASE {
            decode_into_meta(&mut out.meta, r - ROLE_META_BASE, text, false);
        }
        return;
    }
    if ns == NsKind::Math && local == "t" {
        out.math_text.push(' ');
        decode_xml_text(text, &mut out.math_text);
        out.math_text.push(' ');
        return;
    }
    let keep = match ns {
        NsKind::Word => matches!(local, "t" | "delText"),
        NsKind::Drawing => local == "t",
        NsKind::Spreadsheet => matches!(local, "t" | "v"),
        NsKind::OdfText => weavon_ast::is_name!(local, "p" | "h" | "span" | "a" | "s"),
        NsKind::Xhtml | NsKind::None => true,
        _ => false,
    };
    if keep {
        decode_xml_text(text, &mut out.text);
        if matches!(ns, NsKind::Xhtml | NsKind::None) {
            out.text.push(' ');
        }
    }
}

#[cold]
#[inline(never)]
pub(super) fn scan_xml(xml: &str, mode: u8, check: Check<'_>) -> Result<XmlScan> {
    let mut out = XmlScan::default();
    let note_local = match mode {
        MODE_WORD_FOOTNOTES => Some("footnote"),
        MODE_WORD_ENDNOTES => Some("endnote"),
        _ => None,
    };
    let mut st = ScanState::default();
    walk_xml(xml, check, &mut |event| match event {
        XmlEvent::Start(tag) => handle_start(&tag, mode, note_local, &mut st, &mut out),
        XmlEvent::Text(ancestors, text) => {
            handle_text(ancestors, text, mode, note_local, &mut st, &mut out);
        }
    })?;
    st.flush_math(&mut out);
    Ok(out)
}
