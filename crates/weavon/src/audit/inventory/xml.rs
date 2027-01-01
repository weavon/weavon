//! Single-pass HTML, MathML, SVG, and Office XML scanner for source inventory.

use weavon_core::{Context, Result};

use super::super::xml_ns::{
    Ancestor, Check, NsKind, StartTag, XmlEvent, decode_xml_text, lookup_packed_char, walk_xml,
};
use super::math::{canonicalize_tex, push_math_tex};
use super::scan::{
    ANN_COMMENT, ANN_DEL, ANN_INS, META_ALT_BIT, META_TITLE, MetaSlots, TextScan,
    append_range_text, encode_annotation, pop_range_entry, push_punct_block, set_annotation_anchor,
};
use super::xml_math::{
    MATH_MML, MATH_OMML, MATH_SVG, MF_SPAN_CLOSE, ROLE_IGNORE, ROLE_MATH_TEX, XmlMathState,
    pack_frame,
};

#[derive(Default)]
pub(super) struct XmlScan {
    pub(super) text: String,
    pub(super) punct_blocks: Vec<String>,
    pub(super) meta: MetaSlots,
    #[cfg(feature = "format-office")]
    pub(super) notes: usize,
    #[cfg(feature = "format-office")]
    pub(super) has_media: bool,
    #[cfg(feature = "format-office")]
    pub(super) hidden_slide: bool,
    pub(super) math_count: usize,
    pub(super) math_exprs: Vec<String>,
    pub(super) table_count: usize,
    pub(super) image_count: usize,
    pub(super) links: Vec<String>,
    pub(super) revisions: Vec<String>,
    pub(super) comments: Vec<String>,
    #[cfg_attr(
        not(any(feature = "format-office", feature = "format-html")),
        allow(dead_code, reason = "used by ZIP archive comment range matching")
    )]
    pub(super) comment_ids: Vec<String>,
    #[cfg_attr(
        not(any(feature = "format-office", feature = "format-html")),
        allow(dead_code, reason = "used by ZIP archive comment range matching")
    )]
    pub(super) comment_ranges: Vec<String>,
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

const ROLE_TITLE_BLOCK: u8 = 2;
const ROLE_META_BASE: u8 = 3;
const ROLE_MATH_SPAN: u8 = 10;

#[derive(Default)]
struct ScanState {
    is_output: bool,
    roles: Vec<usize>,
    math: XmlMathState,
    docx_p_depth: Option<usize>,
    docx_p_role: Option<u8>,
    block_depth: Option<usize>,
    block_start: usize,
    open_anns: Vec<String>,
    open_ranges: Vec<String>,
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

    fn count_math(&mut self, out: &mut XmlScan) {
        if self.has_role(ROLE_MATH_SPAN) {
            self.math.span_had_child = true;
        } else {
            out.math_count += 1;
        }
    }

    fn flush_block(&mut self, out: &mut XmlScan) {
        if self.block_depth.take().is_some() {
            push_punct_block(&out.text[self.block_start..], &mut out.punct_blocks);
        }
    }

    #[cold]
    #[inline(never)]
    fn push_ann_frame(
        &mut self,
        depth: usize,
        kind: char,
        id: &str,
        role: u8,
        author: &str,
        date: &str,
    ) {
        let mut s = String::with_capacity(id.len() + author.len() + date.len() + 16);
        weavon_data::push_usize(&mut s, depth);
        s.push('\x1e');
        s.push(kind);
        s.push('\x1e');
        s.push_str(id);
        s.push('\x1e');
        s.push(role as char);
        s.push('\x1e');
        s.push_str(author);
        s.push('\x1e');
        s.push_str(date);
        s.push('\x1e');
        self.open_anns.push(s);
    }

    fn in_comment_body(&self) -> bool {
        self.open_anns.iter().any(|entry| {
            entry
                .split('\x1e')
                .nth(1)
                .is_some_and(|k| k == "C" || k == "H")
        })
    }

    #[cold]
    #[inline(never)]
    fn append_ann_and_range_text(&mut self, decoded: &str) {
        append_range_text(&mut self.open_anns, decoded);
        if !self.in_comment_body() {
            append_range_text(&mut self.open_ranges, decoded);
        }
    }

    #[cold]
    #[inline(never)]
    fn unwind_anns(&mut self, depth: usize, out: &mut XmlScan) {
        while let Some(last) = self.open_anns.last() {
            let d = last
                .split_once('\x1e')
                .and_then(|(ds, _)| weavon_data::parse_usize(ds))
                .unwrap_or(usize::MAX);
            if d < depth {
                break;
            }
            let entry = self.open_anns.pop().unwrap_or_default();
            let mut parts = entry.splitn(7, '\x1e');
            let _d = parts.next();
            let kind = parts.next().unwrap_or("");
            let id = parts.next().unwrap_or("");
            let role = parts
                .next()
                .and_then(|s| s.as_bytes().first().copied())
                .unwrap_or(ANN_INS);
            let author = parts.next().unwrap_or("");
            let date = parts.next().unwrap_or("");
            let text = parts.next().unwrap_or("");
            let encoded = encode_annotation(role, author, date, text, "");
            if kind == "C" || kind == "H" {
                let idx = out.comments.len();
                out.comments.push(encoded);
                out.comment_ids.push(id.to_owned());
                if kind == "H" {
                    let mut r = String::new();
                    r.push_str(id);
                    r.push('\x1e');
                    weavon_data::push_usize(&mut r, idx);
                    r.push('\x1e');
                    self.open_ranges.push(r);
                }
            } else {
                out.revisions.push(encoded);
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn close_range(&mut self, id: &str, is_html: bool, out: &mut XmlScan) {
        let Some(entry) = pop_range_entry(&mut self.open_ranges, id) else {
            return;
        };
        if let Some((eid, rest)) = entry.split_once('\x1e')
            && let Some((idx_str, anchor)) = rest.split_once('\x1e')
        {
            if is_html {
                if let Some(idx) = weavon_data::parse_usize(idx_str)
                    && let Some(slot) = out.comments.get_mut(idx)
                {
                    set_annotation_anchor(slot, anchor);
                }
            } else {
                out.comment_ranges
                    .push(weavon_data::concat3(eid, "\x1e", anchor));
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn unwind(&mut self, depth: usize, out: &mut XmlScan) {
        self.math.unwind(depth, self.is_output, &mut out.math_exprs);
        while let Some(&v) = self.roles.last() {
            if (v >> 4) < depth {
                break;
            }
            self.roles.pop();
            if (v & 0xf) as u8 == ROLE_MATH_SPAN {
                self.math.finish_span(self.is_output, &mut out.math_exprs);
            }
        }
        if self.block_depth.is_some_and(|d| depth <= d) {
            self.flush_block(out);
        }
        self.unwind_anns(depth, out);
        if self.docx_p_depth.is_some_and(|d| depth <= d) {
            self.docx_p_depth = None;
            self.docx_p_role = None;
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

fn is_html_leaf_block(low: &str) -> bool {
    matches!(
        low,
        "p" | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "li"
            | "dt"
            | "dd"
            | "td"
            | "th"
            | "pre"
            | "figcaption"
            | "caption"
    )
}

#[cold]
#[inline(never)]
pub(super) fn scan_html_text(html: &str, is_output: bool, context: &Context) -> Result<TextScan> {
    #[cfg(not(test))]
    let check = context;
    #[cfg(test)]
    let check_fn = || context.check_deadline();
    #[cfg(test)]
    let check: Check<'_> = &check_fn;
    let mut x = scan_xml(html, MODE_ALL, is_output, check)?;
    let mut annotations = x.revisions;
    annotations.append(&mut x.comments);
    Ok(TextScan {
        body_text: x.text,
        punct_blocks: x.punct_blocks,
        meta: x.meta,
        links: x.links,
        image_count: x.image_count,
        math_count: x.math_count,
        math_exprs: x.math_exprs,
        flat_math: Vec::new(),
        table_count: x.table_count,
        annotations,
    })
}

fn start_html_ann(
    kind: char,
    role: u8,
    tag: &StartTag<'_, '_>,
    st: &mut ScanState,
    out: &mut XmlScan,
) {
    let author = decode_opt(tag.attr_ci("data-author").or_else(|| tag.attr_ci("author")));
    let date = decode_opt(tag.attr_ci("data-date").or_else(|| tag.attr_ci("date")));
    let cid = decode_opt(
        tag.attr_ci("data-comment-id")
            .or_else(|| tag.attr_ci("comment-id"))
            .or_else(|| tag.attr_ci("id")),
    );
    st.push_ann_frame(tag.depth, kind, &cid, role, &author, &date);
    if tag.self_closing {
        st.unwind_anns(tag.depth, out);
    }
}

fn start_word_ann(
    kind: char,
    role: u8,
    tag: &StartTag<'_, '_>,
    st: &mut ScanState,
    out: &mut XmlScan,
) {
    let author = decode_opt(tag.attr_or_unqualified(NsKind::Word, "author"));
    let date = decode_opt(tag.attr_or_unqualified(NsKind::Word, "date"));
    let cid = decode_opt(tag.attr_or_unqualified(NsKind::Word, "id"));
    st.push_ann_frame(tag.depth, kind, &cid, role, &author, &date);
    if tag.self_closing {
        st.unwind_anns(tag.depth, out);
    }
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
            "sup" | "sub" => {
                st.math
                    .cur_span
                    .push_str(if low == "sup" { " #^{ " } else { " #_{ " });
                if !tag.self_closing {
                    st.math.frames.push(pack_frame(tag.depth, MF_SPAN_CLOSE, 0));
                } else {
                    st.math.cur_span.push_str(" #} ");
                }
            }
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
    if !in_title && !tag.self_closing && is_html_leaf_block(low) {
        st.flush_block(out);
        st.block_depth = Some(tag.depth);
        st.block_start = out.text.len();
    }
    match low {
        "img" => {
            if has_word(class, "math") {
                st.count_math(out);
                let tex = decode_opt(tag.attr_ci("alt").or_else(|| tag.attr_ci("title")));
                push_math_tex(st.is_output, canonicalize_tex(&tex), &mut out.math_exprs);
            } else {
                out.image_count += 1;
                if !in_title && let Some(alt) = tag.attr_ci("alt") {
                    out.text.push(' ');
                    decode_xml_text(alt, &mut out.text);
                    out.text.push(' ');
                }
            }
        }
        "svg" => out.image_count += 1,
        "eq" if tag.attr_ci("env").is_some() => {
            st.count_math(out);
            if !tag.self_closing {
                st.push_role(tag.depth, ROLE_MATH_SPAN);
                st.math.span_had_child = false;
            }
        }
        "a" => push_decoded_attr(tag.attr_ci("href"), &mut out.links),
        "table" => out.table_count += 1,
        "ins" => start_html_ann('R', ANN_INS, tag, st, out),
        "del" => start_html_ann('R', ANN_DEL, tag, st, out),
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
                                st.math.span_had_child = false;
                            }
                        }
                        "insertion" => start_html_ann('R', ANN_INS, tag, st, out),
                        "deletion" => start_html_ann('R', ANN_DEL, tag, st, out),
                        "comment-start" => start_html_ann('H', ANN_COMMENT, tag, st, out),
                        "comment-end" => {
                            let cid = decode_opt(
                                tag.attr_ci("data-comment-id")
                                    .or_else(|| tag.attr_ci("comment-id"))
                                    .or_else(|| tag.attr_ci("id")),
                            );
                            st.close_range(&cid, true, out);
                        }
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
    if st.math.depth.is_some() {
        st.math.handle_start(tag, low, &mut st.roles);
        return;
    }
    if low == "math" {
        st.count_math(out);
        st.math.mode = MATH_MML;
        st.math.depth = Some(tag.depth);
        if tag.self_closing {
            st.math.flush(st.is_output, &mut out.math_exprs);
        }
        return;
    }
    if low == "svg"
        && matches!(tag.ns, NsKind::Xhtml | NsKind::None | NsKind::Other)
        && has_word(tag.attr_ci("class"), "math")
    {
        st.count_math(out);
        st.math.mode = MATH_SVG;
        st.math.svg_base_size = 10_000;
        if let Some(label) = tag.attr_ci("aria-label") {
            decode_xml_text(label, &mut st.math.cur_tex);
        }
        st.math.depth = Some(tag.depth);
        if tag.self_closing {
            st.math.flush(st.is_output, &mut out.math_exprs);
        }
        return;
    }
    if tag.ns == NsKind::Math && tag.local == "oMath" {
        out.math_count += 1;
        st.math.mode = MATH_OMML;
        st.math.depth = Some(tag.depth);
        if tag.self_closing {
            st.math.flush(st.is_output, &mut out.math_exprs);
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
    if !in_meta_or_ignore
        && !in_math_span
        && !tag.self_closing
        && ((tag.ns == NsKind::Word && tag.local == "p")
            || (tag.ns == NsKind::OdfText && matches!(tag.local, "p" | "h")))
    {
        st.flush_block(out);
        st.block_depth = Some(tag.depth);
        st.block_start = out.text.len();
    }
    match (tag.ns, tag.local) {
        (NsKind::Word, l) if weavon_ast::is_name!(l, "ins" | "moveTo") => {
            start_word_ann('R', ANN_INS, tag, st, out);
        }
        (NsKind::Word, l) if weavon_ast::is_name!(l, "del" | "moveFrom") => {
            start_word_ann('R', ANN_DEL, tag, st, out);
        }
        (NsKind::Word, "comment") => start_word_ann('C', ANN_COMMENT, tag, st, out),
        (NsKind::Word, "commentRangeStart") => {
            let cid = decode_opt(tag.attr_or_unqualified(NsKind::Word, "id"));
            if !cid.is_empty() {
                st.open_ranges.push(weavon_data::concat2(&cid, "\x1e\x1e"));
            }
        }
        (NsKind::Word, "commentRangeEnd") => {
            let cid = decode_opt(tag.attr_or_unqualified(NsKind::Word, "id"));
            if !cid.is_empty() {
                st.close_range(&cid, false, out);
            }
        }
        (NsKind::Presentation, "cm") | (NsKind::OdfOffice, "annotation") => {
            st.push_ann_frame(tag.depth, 'C', "", ANN_COMMENT, "", "");
            if tag.self_closing {
                st.unwind_anns(tag.depth, out);
            }
        }
        (NsKind::OdfText, "changed-region") => {
            st.push_ann_frame(tag.depth, 'R', "", ANN_INS, "", "");
            if tag.self_closing {
                st.unwind_anns(tag.depth, out);
            }
        }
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
    if st.math.depth.is_some() {
        st.math.handle_text(st.top_role(), ns, local, text);
        return;
    }
    if let Some(role) = st.top_role() {
        match role {
            ROLE_IGNORE | ROLE_TITLE_BLOCK => return,
            ROLE_MATH_SPAN => {
                st.math.cur_span.push(' ');
                decode_xml_text(text, &mut st.math.cur_span);
                st.math.cur_span.push(' ');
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
    let keep = match ns {
        NsKind::Word => matches!(local, "t" | "delText"),
        NsKind::Drawing => local == "t",
        NsKind::Spreadsheet => matches!(local, "t" | "v"),
        NsKind::OdfText => weavon_ast::is_name!(local, "p" | "h" | "span" | "a" | "s"),
        NsKind::Xhtml | NsKind::None => true,
        _ => false,
    };
    if keep {
        let before = out.text.len();
        decode_xml_text(text, &mut out.text);
        let decoded_slice = out.text[before..].to_owned();
        st.append_ann_and_range_text(&decoded_slice);
        if matches!(ns, NsKind::Xhtml | NsKind::None) {
            out.text.push(' ');
        }
    }
}

#[cold]
#[inline(never)]
pub(super) fn scan_xml(xml: &str, mode: u8, is_output: bool, check: Check<'_>) -> Result<XmlScan> {
    let mut out = XmlScan::default();
    let note_local = match mode {
        MODE_WORD_FOOTNOTES => Some("footnote"),
        MODE_WORD_ENDNOTES => Some("endnote"),
        _ => None,
    };
    let mut st = ScanState {
        is_output,
        ..ScanState::default()
    };
    walk_xml(xml, check, &mut |event| match event {
        XmlEvent::Start(tag) => handle_start(&tag, mode, note_local, &mut st, &mut out),
        XmlEvent::Text(ancestors, text) => {
            handle_text(ancestors, text, mode, note_local, &mut st, &mut out);
        }
    })?;
    st.unwind(0, &mut out);
    Ok(out)
}
