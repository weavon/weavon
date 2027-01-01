//! MathML, SVG, and OMML structural reconstruction helpers for XML scanning.

use super::super::xml_ns::{NsKind, StartTag, decode_xml_text};
use super::math::{
    MATH_FLAG_HAS_TEX, MATH_FLAG_SVG_PATH, canonicalize_math_visible, canonicalize_tex,
    encode_math_out, push_math_tex,
};

pub(super) const ROLE_IGNORE: u8 = 1;
pub(super) const ROLE_MATH_TEX: u8 = 9;
pub(super) const ROLE_MATH_TITLE: u8 = 11;

pub(super) const MATH_NONE: u8 = 0;
pub(super) const MATH_MML: u8 = 1;
pub(super) const MATH_SVG: u8 = 2;
pub(super) const MATH_OMML: u8 = 3;

pub(super) const MF_FRAC: usize = 1;
pub(super) const MF_SUP: usize = 2;
pub(super) const MF_SUB: usize = 3;
pub(super) const MF_SUBSUP: usize = 4;
pub(super) const MF_SQRT: usize = 5;
pub(super) const MF_OMML_F: usize = 6;
pub(super) const MF_OMML_CLOSE: usize = 7;
pub(super) const MF_OMML_R: usize = 8;
pub(super) const MF_OMML_NARY: usize = 9;
pub(super) const MF_OMML_NARY_PR: usize = 10;
pub(super) const MF_SPAN_CLOSE: usize = 11;

pub(super) fn pack_frame(depth: usize, kind: usize, count: usize) -> usize {
    (depth << 8) | ((kind & 0xf) << 4) | (count & 0xf)
}

#[derive(Default)]
pub(super) struct XmlMathState {
    pub(super) depth: Option<usize>,
    pub(super) mode: u8,
    pub(super) frames: Vec<usize>,
    pub(super) cur_mml: String,
    pub(super) cur_tex: String,
    pub(super) cur_title: String,
    pub(super) cur_span: String,
    pub(super) span_had_child: bool,
    pub(super) svg_has_path: bool,
    pub(super) svg_base_size: i64,
    pub(super) svg_text_depth: Option<usize>,
    pub(super) svg_cur_x: i64,
    pub(super) svg_cur_y: i64,
    pub(super) svg_cur_size: i64,
    pub(super) svg_cur_text: String,
    pub(super) svg_items: Vec<String>,
}

impl XmlMathState {
    fn flush_svg_text(&mut self) {
        if self.svg_text_depth.take().is_some() {
            if !self.svg_cur_text.trim().is_empty() {
                let text = std::mem::take(&mut self.svg_cur_text);
                push_svg_item(
                    &mut self.svg_items,
                    'T',
                    self.svg_cur_x,
                    self.svg_cur_y,
                    self.svg_cur_size,
                    text.trim(),
                );
            } else {
                self.svg_cur_text.clear();
            }
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn unwind(&mut self, depth: usize, is_output: bool, math_exprs: &mut Vec<String>) {
        if self.svg_text_depth.is_some_and(|d| depth <= d) {
            self.flush_svg_text();
        }
        unwind_math_frames(
            &mut self.frames,
            depth,
            &mut self.cur_mml,
            &mut self.cur_span,
        );
        if self.depth.is_some_and(|d| depth <= d) {
            self.flush(is_output, math_exprs);
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn finish_span(&mut self, is_output: bool, math_exprs: &mut Vec<String>) {
        if !self.span_had_child && !self.cur_span.trim().is_empty() {
            let canon = if self.cur_span.contains("#^{") || self.cur_span.contains("#_{") {
                canonicalize_math_visible(&self.cur_span)
            } else {
                canonicalize_tex(&self.cur_span)
            };
            push_math_tex(is_output, canon, math_exprs);
        }
        self.cur_span.clear();
        self.span_had_child = false;
    }

    #[cold]
    #[inline(never)]
    pub(super) fn flush(&mut self, is_output: bool, math_exprs: &mut Vec<String>) {
        self.flush_svg_text();
        unwind_math_frames(&mut self.frames, 0, &mut self.cur_mml, &mut self.cur_span);
        if self.depth.take().is_some() {
            let mode = self.mode;
            self.mode = MATH_NONE;
            let tex_canon = if !self.cur_tex.trim().is_empty() {
                canonicalize_tex(&self.cur_tex)
            } else {
                String::new()
            };
            let title_canon = if !self.cur_title.trim().is_empty() {
                canonicalize_tex(&self.cur_title)
            } else {
                String::new()
            };
            let vis_raw = if mode == MATH_SVG {
                reconstruct_svg_math(&self.svg_items, self.svg_base_size)
            } else {
                std::mem::take(&mut self.cur_mml)
            };
            let vis_canon = if !vis_raw.trim().is_empty() {
                canonicalize_math_visible(&vis_raw)
            } else {
                String::new()
            };
            if is_output {
                let (primary, secondary) = if !tex_canon.is_empty() {
                    (tex_canon, title_canon)
                } else {
                    (title_canon, String::new())
                };
                let mut flags = 0u8;
                if mode == MATH_SVG && self.svg_has_path {
                    flags |= MATH_FLAG_SVG_PATH;
                }
                if !primary.is_empty() {
                    flags |= MATH_FLAG_HAS_TEX;
                }
                math_exprs.push(encode_math_out(flags, &primary, &vis_canon, &secondary));
            } else {
                let chosen = if !tex_canon.is_empty() {
                    tex_canon
                } else if !title_canon.is_empty() {
                    title_canon
                } else {
                    vis_canon
                };
                math_exprs.push(chosen);
            }
            self.cur_tex.clear();
            self.cur_title.clear();
            self.cur_mml.clear();
            self.svg_items.clear();
            self.svg_has_path = false;
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_start(
        &mut self,
        tag: &StartTag<'_, '_>,
        low: &str,
        roles: &mut Vec<usize>,
    ) {
        match self.mode {
            MATH_SVG => self.handle_svg_child(tag, low, roles),
            MATH_OMML => {
                handle_omml_child(tag, roles, &mut self.frames, &mut self.cur_mml);
            }
            _ => handle_mml_child(tag, low, roles, &mut self.frames, &mut self.cur_mml),
        }
    }

    #[cold]
    #[inline(never)]
    fn handle_svg_child(&mut self, tag: &StartTag<'_, '_>, low: &str, roles: &mut Vec<usize>) {
        if roles.last().map(|&v| (v & 0xf) as u8) == Some(ROLE_IGNORE) {
            return;
        }
        match low {
            "title" if !tag.self_closing => {
                roles.push((tag.depth << 4) | usize::from(ROLE_MATH_TITLE));
            }
            "defs" | "desc" if !tag.self_closing => {
                roles.push((tag.depth << 4) | usize::from(ROLE_IGNORE));
            }
            "g" => {
                if let Some(sz) = parse_svg_tenths(tag.attr_ci("font-size"))
                    && sz > 0
                {
                    self.svg_base_size = sz;
                }
            }
            "path" => self.svg_has_path = true,
            "line" => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                    parse_svg_tenths(tag.attr_ci("x1")),
                    parse_svg_tenths(tag.attr_ci("y1")),
                    parse_svg_tenths(tag.attr_ci("x2")),
                    parse_svg_tenths(tag.attr_ci("y2")),
                ) && (y1 - y2).abs() <= 50
                    && (x2 - x1).abs() >= 100
                {
                    push_svg_item(&mut self.svg_items, 'L', x1, x2, y1, "");
                }
            }
            "text" | "tspan" => {
                self.flush_svg_text();
                self.svg_cur_x = parse_svg_tenths(tag.attr_ci("x")).unwrap_or(0);
                self.svg_cur_y = parse_svg_tenths(tag.attr_ci("y")).unwrap_or(0);
                self.svg_cur_size =
                    parse_svg_tenths(tag.attr_ci("font-size")).unwrap_or(self.svg_base_size);
                self.svg_cur_text.clear();
                if !tag.self_closing {
                    self.svg_text_depth = Some(tag.depth);
                }
            }
            _ => {}
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_text(
        &mut self,
        top_role: Option<u8>,
        ns: NsKind,
        local: &str,
        text: &str,
    ) {
        match top_role {
            Some(ROLE_MATH_TEX) => decode_xml_text(text, &mut self.cur_tex),
            Some(ROLE_MATH_TITLE) => decode_xml_text(text, &mut self.cur_title),
            Some(ROLE_IGNORE) => {}
            _ if self.mode == MATH_SVG => {
                if self.svg_text_depth.is_some() {
                    decode_xml_text(text, &mut self.svg_cur_text);
                }
            }
            _ if self.mode == MATH_OMML => {
                if ns == NsKind::Math && local == "t" {
                    self.cur_mml.push(' ');
                    decode_xml_text(text, &mut self.cur_mml);
                    self.cur_mml.push(' ');
                }
            }
            _ if local.eq_ignore_ascii_case("mi")
                || local.eq_ignore_ascii_case("mn")
                || local.eq_ignore_ascii_case("mo")
                || local.eq_ignore_ascii_case("mtext") =>
            {
                self.cur_mml.push(' ');
                decode_xml_text(text, &mut self.cur_mml);
                self.cur_mml.push(' ');
            }
            _ => {}
        }
    }
}

pub(super) fn unpack_frame(v: usize) -> (usize, usize, usize) {
    (v >> 8, (v >> 4) & 0xf, v & 0xf)
}

#[cold]
#[inline(never)]
fn parse_svg_tenths(raw: Option<&str>) -> Option<i64> {
    let mut b = raw?.trim().as_bytes();
    let neg = b.first() == Some(&b'-');
    if neg || b.first() == Some(&b'+') {
        b = &b[1..];
    }
    let mut whole = 0i64;
    let mut frac = 0i64;
    let mut saw_digit = false;
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        whole = whole
            .saturating_mul(10)
            .saturating_add(i64::from(b[i] - b'0'));
        saw_digit = true;
        i += 1;
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        if i < b.len() && b[i].is_ascii_digit() {
            frac = i64::from(b[i] - b'0');
            saw_digit = true;
        }
    }
    if !saw_digit {
        return None;
    }
    let val = whole.saturating_mul(10).saturating_add(frac);
    Some(if neg { -val } else { val })
}

#[cold]
#[inline(never)]
fn push_svg_item(items: &mut Vec<String>, tag: char, a: i64, b: i64, c: i64, text: &str) {
    let mut s = String::with_capacity(text.len() + 24);
    s.push(tag);
    for v in [a, b, c] {
        s.push('\x1f');
        weavon_data::push_i64(&mut s, v);
    }
    s.push('\x1f');
    s.push_str(text);
    items.push(s);
}

fn parse_svg_item(entry: &str) -> (u8, i64, i64, i64, &str) {
    let mut parts = entry.splitn(5, '\x1f');
    let tag = parts
        .next()
        .and_then(|s| s.as_bytes().first().copied())
        .unwrap_or(0);
    let a = parts.next().and_then(weavon_data::parse_i64).unwrap_or(0);
    let b = parts.next().and_then(weavon_data::parse_i64).unwrap_or(0);
    let c = parts.next().and_then(weavon_data::parse_i64).unwrap_or(0);
    let text = parts.next().unwrap_or("");
    (tag, a, b, c, text)
}

#[cold]
#[inline(never)]
fn reconstruct_svg_math(items: &[String], base10: i64) -> String {
    let thresh = (base10 * 85) / 100;
    let mut baseline_y = 0i64;
    let mut has_baseline = false;
    for entry in items {
        let (tag, _, y, sz, _) = parse_svg_item(entry);
        if tag == b'T' && (sz == 0 || sz >= thresh) {
            baseline_y = y;
            has_baseline = true;
            break;
        }
    }
    let mut out = String::new();
    let mut i = 0;
    while i < items.len() {
        let (tag, a, b, c, text) = parse_svg_item(&items[i]);
        if tag == b'L' {
            let (x1, x2, ly) = (a.min(b), a.max(b), c);
            let mut num = String::new();
            let mut den = String::new();
            let mut j = i + 1;
            while j < items.len() {
                let (tt, tx, ty, _, ttext) = parse_svg_item(&items[j]);
                if tt != b'T' || tx < x1 - 500 || tx > x2 + 500 {
                    break;
                }
                if ty < ly {
                    num.push(' ');
                    num.push_str(ttext);
                } else if ty > ly {
                    den.push(' ');
                    den.push_str(ttext);
                }
                j += 1;
            }
            if !num.is_empty() && !den.is_empty() {
                out.push_str(" #F{ ");
                out.push_str(&num);
                out.push_str(" #F/ ");
                out.push_str(&den);
                out.push_str(" #F} ");
                i = j;
                continue;
            }
            i += 1;
            continue;
        }
        if tag == b'T' {
            let is_script = has_baseline && c > 0 && c < thresh && (b - baseline_y).abs() > 500;
            if is_script {
                let marker = if b < baseline_y { " #^{ " } else { " #_{ " };
                out.push_str(marker);
                out.push_str(text);
                let mut j = i + 1;
                while j < items.len() {
                    let (tt, _, ty, tsz, ttext) = parse_svg_item(&items[j]);
                    if tt == b'T' && tsz > 0 && tsz < thresh && (ty - b).abs() <= 200 {
                        out.push(' ');
                        out.push_str(ttext);
                        j += 1;
                    } else {
                        break;
                    }
                }
                out.push_str(" #} ");
                i = j;
                continue;
            }
            if c == 0 || c >= thresh {
                baseline_y = b;
                has_baseline = true;
            }
            out.push(' ');
            out.push_str(text);
            out.push(' ');
        }
        i += 1;
    }
    out
}

#[cold]
#[inline(never)]
pub(super) fn contains_ci(hay: &str, needle: &[u8]) -> bool {
    hay.as_bytes()
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

#[cold]
#[inline(never)]
pub(super) fn unwind_math_frames(
    frames: &mut Vec<usize>,
    depth: usize,
    cur_mml: &mut String,
    cur_span: &mut String,
) {
    while let Some(&packed) = frames.last() {
        let (fd, kind, count) = unpack_frame(packed);
        if fd < depth {
            break;
        }
        frames.pop();
        match kind {
            MF_FRAC | MF_OMML_F => cur_mml.push_str(" #F} "),
            MF_SUP | MF_SUB | MF_SUBSUP if count >= 2 => cur_mml.push_str(" #} "),
            MF_SQRT | MF_OMML_R => cur_mml.push_str(" #R} "),
            MF_OMML_CLOSE => cur_mml.push_str(" #} "),
            MF_SPAN_CLOSE => cur_span.push_str(" #} "),
            MF_OMML_NARY_PR => {
                if let Some(prev) = frames.last() {
                    let (_, pk, pc) = unpack_frame(*prev);
                    if pk == MF_OMML_NARY && pc == 0 {
                        cur_mml.push_str(" ∫ ");
                    }
                }
            }
            _ => {}
        }
    }
}

#[cold]
#[inline(never)]
pub(super) fn handle_omml_child(
    tag: &StartTag<'_, '_>,
    roles: &mut Vec<usize>,
    frames: &mut Vec<usize>,
    cur_mml: &mut String,
) {
    if tag.ns != NsKind::Math {
        return;
    }
    match tag.local {
        "f" if !tag.self_closing => {
            cur_mml.push_str(" #F{ ");
            frames.push(pack_frame(tag.depth, MF_OMML_F, 0));
        }
        "den" => cur_mml.push_str(" #F/ "),
        "sub" if !tag.self_closing => {
            cur_mml.push_str(" #_{ ");
            frames.push(pack_frame(tag.depth, MF_OMML_CLOSE, 0));
        }
        "sup" if !tag.self_closing => {
            cur_mml.push_str(" #^{ ");
            frames.push(pack_frame(tag.depth, MF_OMML_CLOSE, 0));
        }
        "rad" if !tag.self_closing => {
            cur_mml.push_str(" #R{ ");
            frames.push(pack_frame(tag.depth, MF_OMML_R, 0));
        }
        "deg" if !tag.self_closing => roles.push((tag.depth << 4) | usize::from(ROLE_IGNORE)),
        "nary" if !tag.self_closing => frames.push(pack_frame(tag.depth, MF_OMML_NARY, 0)),
        "naryPr" if !tag.self_closing => frames.push(pack_frame(tag.depth, MF_OMML_NARY_PR, 0)),
        "chr" => {
            if let Some(val) = tag.attr_or_unqualified(NsKind::Math, "val") {
                cur_mml.push(' ');
                decode_xml_text(val, cur_mml);
                cur_mml.push(' ');
                for slot in frames.iter_mut().rev() {
                    let (fd, kind, _) = unpack_frame(*slot);
                    if kind == MF_OMML_NARY {
                        *slot = pack_frame(fd, kind, 1);
                        break;
                    }
                }
            }
        }
        _ => {}
    }
}

#[cold]
#[inline(never)]
pub(super) fn handle_mml_child(
    tag: &StartTag<'_, '_>,
    low: &str,
    roles: &mut Vec<usize>,
    frames: &mut Vec<usize>,
    cur_mml: &mut String,
) {
    match low {
        "annotation" if !tag.self_closing => {
            let is_tex = tag
                .attr_ci("encoding")
                .is_some_and(|e| contains_ci(e, b"tex"));
            let role = if is_tex { ROLE_MATH_TEX } else { ROLE_IGNORE };
            roles.push((tag.depth << 4) | usize::from(role));
            return;
        }
        "annotation-xml" | "defs" | "desc" if !tag.self_closing => {
            roles.push((tag.depth << 4) | usize::from(ROLE_IGNORE));
            return;
        }
        _ => {}
    }
    let top = roles.last().map(|&v| (v & 0xf) as u8);
    if top == Some(ROLE_IGNORE) || top == Some(ROLE_MATH_TEX) {
        return;
    }
    if let Some(last) = frames.last_mut() {
        let (fd, kind, count) = unpack_frame(*last);
        if fd + 1 == tag.depth {
            *last = pack_frame(fd, kind, count + 1);
            match (kind, count) {
                (MF_FRAC, 1) => cur_mml.push_str(" #F/ "),
                (MF_SUP, 1) => cur_mml.push_str(" #^{ "),
                (MF_SUB, 1) | (MF_SUBSUP, 1) => cur_mml.push_str(" #_{ "),
                (MF_SUBSUP, 2) => cur_mml.push_str(" #} #^{ "),
                _ => {}
            }
        }
    }
    if !tag.self_closing {
        let kind = match low {
            "mfrac" => {
                cur_mml.push_str(" #F{ ");
                MF_FRAC
            }
            "msup" | "mover" => MF_SUP,
            "msub" | "munder" => MF_SUB,
            "msubsup" | "munderover" => MF_SUBSUP,
            "msqrt" => {
                cur_mml.push_str(" #R{ ");
                MF_SQRT
            }
            _ => 0,
        };
        if kind != 0 {
            frames.push(pack_frame(tag.depth, kind, 0));
        }
    }
}
