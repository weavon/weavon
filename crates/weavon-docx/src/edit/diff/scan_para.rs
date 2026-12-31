use std::collections::HashMap;
use std::ops::Range;

use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::Package;
use super::super::output::concat_parts;
use super::inspect::{
    CommentRangeMeta, HyperlinkSpan, HyperlinkTarget, ParaImage, ParaMeta, RelLookup, StyleSig,
    append_canonical_tag, decode_xml_attr, find_attr, local, push_xml_ref,
};
use super::numbering::{EffectiveNum, NumberingIndex};

struct RunScan {
    depth: usize,
    start: usize,
    rpr_key: String,
    rpr_depth: Option<usize>,
    has_drawing: bool,
    blip: Option<(Range<usize>, String)>,
    has_text: bool,
    is_plain_text_run: bool,
    body_buf: String,
}

struct ParaScanState {
    depth: usize,
    ppr_depth: Option<usize>,
    ppr_start: Option<usize>,
    ppr_range: Option<Range<usize>>,
    ppr_buf: String,
    has_ppr_change: bool,
    numpr_depth: Option<usize>,
    nested_p_depth: Option<usize>,
    math_depth: usize,
    fld_data_depth: usize,
    t_depth: usize,
    style: StyleSig,
    has_sect_pr: bool,
    fields: Vec<Range<usize>>,
    fld_simple_stack: Vec<(usize, usize)>,
    fld_char_starts: Vec<usize>,
    has_simple_field: bool,
    has_complex_field: bool,
    hyperlinks: Vec<HyperlinkSpan>,
    open_hyperlinks: Vec<(usize, usize, Option<Range<usize>>, HyperlinkTarget)>,
    current_run: Option<RunScan>,
    images: Vec<ParaImage>,
    open_comments: Vec<(String, usize)>,
    comments: Vec<CommentRangeMeta>,
    text_offset: usize,
    has_math: bool,
    has_complex_drawing: bool,
    has_ref_or_object: bool,
    has_existing_revision: bool,
    has_comment_range: bool,
    inline_buf: String,
    struct_buf: String,
    last_plain_rpr: Option<String>,
}

impl ParaScanState {
    fn new() -> Self {
        Self {
            depth: 0,
            ppr_depth: None,
            ppr_start: None,
            ppr_range: None,
            ppr_buf: String::new(),
            has_ppr_change: false,
            numpr_depth: None,
            nested_p_depth: None,
            math_depth: 0,
            fld_data_depth: 0,
            t_depth: 0,
            style: StyleSig {
                style: None,
                num_id: None,
                num_id_val_range: None,
                ilvl: None,
                effective_num: EffectiveNum::None,
            },
            has_sect_pr: false,
            fields: Vec::new(),
            fld_simple_stack: Vec::new(),
            fld_char_starts: Vec::new(),
            has_simple_field: false,
            has_complex_field: false,
            hyperlinks: Vec::new(),
            open_hyperlinks: Vec::new(),
            current_run: None,
            images: Vec::new(),
            open_comments: Vec::new(),
            comments: Vec::new(),
            text_offset: 0,
            has_math: false,
            has_complex_drawing: false,
            has_ref_or_object: false,
            has_existing_revision: false,
            has_comment_range: false,
            inline_buf: String::new(),
            struct_buf: String::new(),
            last_plain_rpr: None,
        }
    }

    fn flush_plain_run(&mut self, rpr_key: &str, text_buf: &str) {
        if self.last_plain_rpr.as_deref() != Some(rpr_key) {
            self.inline_buf.push_str("\x01R:");
            self.inline_buf.push_str(rpr_key);
            self.inline_buf.push('\x02');
            self.struct_buf.push_str("\x01R:");
            self.struct_buf.push_str(rpr_key);
            self.struct_buf.push('\x02');
            self.last_plain_rpr = Some(rpr_key.to_owned());
        }
        self.inline_buf.push_str(text_buf);
    }

    fn push_both(&mut self, s: &str) {
        self.last_plain_rpr = None;
        self.inline_buf.push_str(s);
        self.struct_buf.push_str(s);
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "token handler takes parsed XML slice metadata and part relationship index"
    )]
    fn on_start_or_empty(
        &mut self,
        part_path: &str,
        rels: &RelLookup,
        body: &str,
        body_start: usize,
        start: usize,
        end: usize,
        is_start: bool,
    ) {
        let (qname, _) = xml_scan::split_name(body);
        let loc = local(qname);
        let this_depth = self.depth;
        if is_start {
            self.depth += 1;
        }
        if self.nested_p_depth.is_some() {
            return;
        }
        if loc == "p" {
            if is_start {
                self.nested_p_depth = Some(this_depth);
            }
            return;
        }
        if this_depth == 0 && loc == "pPr" {
            if is_start {
                self.ppr_depth = Some(this_depth);
                self.ppr_start = Some(start);
            } else {
                self.ppr_range = Some(start..end);
            }
            return;
        }
        if self.ppr_depth.is_some() {
            self.handle_ppr_element(loc, qname.len(), body, body_start, this_depth, is_start);
            return;
        }
        self.record_feature_flags(loc, is_start);
        if loc == "r" && self.current_run.is_none() && self.math_depth == 0 {
            if is_start {
                self.current_run = Some(RunScan {
                    depth: this_depth,
                    start,
                    rpr_key: String::new(),
                    rpr_depth: None,
                    has_drawing: false,
                    blip: None,
                    has_text: false,
                    is_plain_text_run: true,
                    body_buf: String::new(),
                });
            }
            return;
        }
        if self.current_run.is_some() {
            self.handle_run_child(
                loc,
                qname.len(),
                body,
                body_start,
                end,
                this_depth,
                is_start,
            );
            return;
        }
        self.handle_inline_element(
            part_path,
            rels,
            loc,
            qname.len(),
            body,
            body_start,
            start,
            end,
            this_depth,
            is_start,
        );
    }

    fn handle_ppr_element(
        &mut self,
        loc: &str,
        name_len: usize,
        body: &str,
        body_start: usize,
        this_depth: usize,
        is_start: bool,
    ) {
        match loc {
            "pStyle" => {
                if let Some((val, _)) = find_attr(body, body_start, name_len, "val") {
                    self.style.style = Some(decode_xml_attr(val).into_owned());
                }
            }
            "numPr" if is_start => self.numpr_depth = Some(this_depth),
            "numId" if self.numpr_depth.is_some() => {
                if let Some((val, val_range)) = find_attr(body, body_start, name_len, "val") {
                    self.style.num_id = Some(decode_xml_attr(val).into_owned());
                    self.style.num_id_val_range = Some(val_range);
                }
            }
            "ilvl" if self.numpr_depth.is_some() => {
                if let Some((val, _)) = find_attr(body, body_start, name_len, "val") {
                    self.style.ilvl = Some(decode_xml_attr(val).into_owned());
                }
            }
            "sectPr" => self.has_sect_pr = true,
            "pPrChange" => self.has_ppr_change = true,
            "ins" | "del" | "moveFrom" | "moveTo" => self.has_existing_revision = true,
            _ => {}
        }
        if loc != "numId" {
            append_canonical_tag(
                &mut self.ppr_buf,
                loc,
                body,
                name_len,
                &["paraId", "textId"],
                &["rsid", "id"],
            );
        }
    }

    fn record_feature_flags(&mut self, loc: &str, is_start: bool) {
        if matches!(loc, "ins" | "del" | "moveFrom" | "moveTo") {
            self.has_existing_revision = true;
        }
        if matches!(
            loc,
            "commentRangeStart" | "commentRangeEnd" | "commentReference"
        ) {
            self.has_comment_range = true;
        }
        if matches!(
            loc,
            "footnoteReference"
                | "endnoteReference"
                | "object"
                | "pict"
                | "sdt"
                | "smartTag"
                | "customXml"
        ) {
            self.has_ref_or_object = true;
        }
        if matches!(loc, "oMath" | "oMathPara") {
            self.has_math = true;
            if is_start {
                self.math_depth += 1;
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "inspects child element tokens inside a Word run"
    )]
    fn handle_run_child(
        &mut self,
        loc: &str,
        name_len: usize,
        body: &str,
        body_start: usize,
        end: usize,
        this_depth: usize,
        is_start: bool,
    ) {
        let Some(run) = &mut self.current_run else {
            return;
        };
        if run.rpr_depth.is_some() {
            append_canonical_tag(
                &mut run.rpr_key,
                loc,
                body,
                name_len,
                &["paraId", "textId"],
                &["rsid"],
            );
            return;
        }
        if loc == "rPr" && this_depth == run.depth + 1 {
            if is_start {
                run.rpr_depth = Some(this_depth);
            }
            return;
        }
        match loc {
            "t" => {
                run.has_text = true;
                if is_start {
                    self.t_depth += 1;
                }
            }
            "tab" => {
                run.has_text = true;
                run.body_buf.push('\t');
                self.text_offset += 1;
            }
            "br" | "cr" => {
                run.has_text = true;
                run.body_buf.push('\n');
                self.text_offset += 1;
            }
            "delText" | "instrText" => {
                run.has_text = true;
                run.is_plain_text_run = false;
                append_canonical_tag(
                    &mut run.body_buf,
                    loc,
                    body,
                    name_len,
                    &["paraId", "textId"],
                    &["rsid"],
                );
            }
            "fldChar" => {
                run.is_plain_text_run = false;
                self.has_complex_field = true;
                if let Some((val, _)) = find_attr(body, body_start, name_len, "fldCharType") {
                    match decode_xml_attr(val).as_ref() {
                        "begin" => self.fld_char_starts.push(run.start),
                        "end" => {
                            if let Some(fld_start) = self.fld_char_starts.pop() {
                                self.fields.push(fld_start..end);
                            }
                        }
                        _ => {}
                    }
                }
                append_canonical_tag(
                    &mut run.body_buf,
                    loc,
                    body,
                    name_len,
                    &["paraId", "textId"],
                    &["rsid"],
                );
            }
            "drawing" => {
                run.has_drawing = true;
                run.is_plain_text_run = false;
            }
            "blip" => {
                if run.has_drawing
                    && let Some((embed, embed_range)) =
                        find_attr(body, body_start, name_len, "embed")
                {
                    if run.blip.is_some() {
                        self.has_complex_drawing = true;
                    } else {
                        run.blip = Some((embed_range, decode_xml_attr(embed).into_owned()));
                    }
                }
            }
            "commentReference" => {
                run.is_plain_text_run = false;
                let id = find_attr(body, body_start, name_len, "id")
                    .map(|(v, _)| decode_xml_attr(v))
                    .unwrap_or_default();
                run.body_buf.push_str("<commentReference id:");
                run.body_buf.push_str(&id);
                run.body_buf.push('>');
            }
            _ => {
                if !run.has_drawing {
                    run.is_plain_text_run = false;
                    append_canonical_tag(
                        &mut run.body_buf,
                        loc,
                        body,
                        name_len,
                        &["paraId", "textId"],
                        &["rsid"],
                    );
                }
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "inspects non-run inline elements (fields, links, comments, math)"
    )]
    fn handle_inline_element(
        &mut self,
        part_path: &str,
        rels: &RelLookup,
        loc: &str,
        name_len: usize,
        body: &str,
        body_start: usize,
        start: usize,
        end: usize,
        this_depth: usize,
        is_start: bool,
    ) {
        match loc {
            "fldSimple" => {
                self.has_simple_field = true;
                if is_start {
                    self.fld_simple_stack.push((this_depth, start));
                } else {
                    self.fields.push(start..end);
                }
                let mut tag = String::new();
                append_canonical_tag(
                    &mut tag,
                    loc,
                    body,
                    name_len,
                    &["paraId", "textId"],
                    &["rsid"],
                );
                self.push_both(&tag);
            }
            "hyperlink" => {
                let rid_found = find_attr(body, body_start, name_len, "id");
                let rid = rid_found.as_ref().map(|(v, _)| decode_xml_attr(v));
                let rid_val_range = rid_found.map(|(_, r)| r);
                let anchor = find_attr(body, body_start, name_len, "anchor")
                    .map(|(v, _)| decode_xml_attr(v).into_owned());
                let (resolved_target, external) = rid
                    .as_deref()
                    .and_then(|id| rels.hyperlink_target(part_path, id))
                    .map_or((None, false), |(t, ext)| (Some(t), ext));
                let target = HyperlinkTarget {
                    target: resolved_target,
                    external,
                    anchor,
                };
                let mut tag = String::from("<hyperlink ");
                if let Some(t) = &target.target {
                    tag.push_str(if target.external { "ext:" } else { "int:" });
                    tag.push_str(t);
                }
                if let Some(a) = &target.anchor {
                    tag.push('#');
                    tag.push_str(a);
                }
                tag.push('>');
                self.push_both(&tag);
                if is_start {
                    self.open_hyperlinks
                        .push((this_depth, start, rid_val_range, target));
                } else {
                    self.hyperlinks.push(HyperlinkSpan {
                        range: start..end,
                        rid_val_range,
                        target,
                    });
                }
            }
            "commentRangeStart" => {
                let id = find_attr(body, body_start, name_len, "id")
                    .map(|(v, _)| decode_xml_attr(v))
                    .unwrap_or_default();
                self.open_comments
                    .push((id.as_ref().to_owned(), self.text_offset));
                let mut tag = String::from("<commentRangeStart id:");
                tag.push_str(&id);
                tag.push('>');
                self.push_both(&tag);
            }
            "commentRangeEnd" => {
                let id = find_attr(body, body_start, name_len, "id")
                    .map(|(v, _)| decode_xml_attr(v))
                    .unwrap_or_default();
                if let Some(pos) = self
                    .open_comments
                    .iter()
                    .rposition(|(cid, _)| cid == id.as_ref())
                {
                    let (cid, start_text) = self.open_comments.remove(pos);
                    self.comments.push(CommentRangeMeta {
                        id: cid,
                        start_text,
                        end_text: self.text_offset,
                    });
                }
                let mut tag = String::from("<commentRangeEnd id:");
                tag.push_str(&id);
                tag.push('>');
                self.push_both(&tag);
            }
            "drawing" => {
                self.has_complex_drawing = true;
                self.push_both("<drawing>");
            }
            "fldChar" => {
                self.has_complex_field = true;
                if let Some((val, _)) = find_attr(body, body_start, name_len, "fldCharType") {
                    match decode_xml_attr(val).as_ref() {
                        "begin" => self.fld_char_starts.push(start),
                        "end" => {
                            if let Some(fld_start) = self.fld_char_starts.pop() {
                                self.fields.push(fld_start..end);
                            }
                        }
                        _ => {}
                    }
                }
                let mut tag = String::new();
                append_canonical_tag(
                    &mut tag,
                    loc,
                    body,
                    name_len,
                    &["paraId", "textId"],
                    &["rsid"],
                );
                self.push_both(&tag);
            }
            "fldData" => {
                if is_start {
                    self.fld_data_depth += 1;
                }
                let mut tag = String::new();
                append_canonical_tag(
                    &mut tag,
                    loc,
                    body,
                    name_len,
                    &["paraId", "textId"],
                    &["rsid"],
                );
                self.push_both(&tag);
            }
            "bookmarkStart" | "bookmarkEnd" | "proofErr" => {}
            _ => {
                let mut tag = String::new();
                append_canonical_tag(
                    &mut tag,
                    loc,
                    body,
                    name_len,
                    &["paraId", "textId"],
                    &["rsid"],
                );
                self.push_both(&tag);
            }
        }
    }

    fn on_text(&mut self, text: &str) {
        if self.nested_p_depth.is_some() {
            return;
        }
        if self.ppr_depth.is_some() {
            return;
        }
        if let Some(run) = &mut self.current_run {
            if run.rpr_depth.is_some() {
                return;
            }
            if self.t_depth > 0 {
                run.body_buf.push_str(text);
                self.text_offset += text.len();
            } else if !run.is_plain_text_run
                && !run.has_drawing
                && (self.depth > run.depth + 1 || !text.trim().is_empty())
            {
                run.body_buf.push_str(text);
            }
            return;
        }
        if self.math_depth > 0 || self.fld_data_depth > 0 {
            self.push_both(text);
        }
    }

    fn on_end(
        &mut self,
        part_path: &str,
        body: &str,
        end: usize,
        rels: &RelLookup,
        package: &mut Package<'_>,
        media_digests: &mut HashMap<String, Sha256Digest>,
    ) -> EditResult<()> {
        self.depth = self.depth.saturating_sub(1);
        if self.nested_p_depth == Some(self.depth) {
            self.nested_p_depth = None;
            return Ok(());
        }
        if self.nested_p_depth.is_some() {
            return Ok(());
        }
        let loc = local(xml_scan::end_name(body));
        if self.ppr_depth == Some(self.depth) {
            self.ppr_depth = None;
            if let Some(p_start) = self.ppr_start.take() {
                self.ppr_range = Some(p_start..end);
            }
            return Ok(());
        }
        if self.ppr_depth.is_some() {
            if self.numpr_depth == Some(self.depth) {
                self.numpr_depth = None;
            }
            if loc != "numId" {
                self.ppr_buf.push_str("</>");
            }
            return Ok(());
        }

        if matches!(loc, "oMath" | "oMathPara") {
            self.math_depth = self.math_depth.saturating_sub(1);
        }
        if loc == "fldData" {
            self.fld_data_depth = self.fld_data_depth.saturating_sub(1);
        }
        if loc == "t" && self.t_depth > 0 {
            self.t_depth -= 1;
        }

        if let Some(run) = &mut self.current_run {
            if run.rpr_depth == Some(self.depth) {
                run.rpr_depth = None;
                return Ok(());
            }
            if run.rpr_depth.is_some() {
                run.rpr_key.push_str("</>");
                return Ok(());
            }
            if run.depth == self.depth {
                let RunScan {
                    start: r_start,
                    rpr_key,
                    has_drawing,
                    blip,
                    has_text,
                    is_plain_text_run,
                    body_buf,
                    ..
                } = self.current_run.take().unwrap_or(RunScan {
                    depth: 0,
                    start: 0,
                    rpr_key: String::new(),
                    rpr_depth: None,
                    has_drawing: false,
                    blip: None,
                    has_text: false,
                    is_plain_text_run: false,
                    body_buf: String::new(),
                });
                if has_drawing {
                    match (has_text, blip) {
                        (false, Some((embed_value_range, rel_id))) => {
                            if let Some(target_path) = rels.internal_path(part_path, &rel_id) {
                                let digest = if let Some(&cached) = media_digests.get(&target_path)
                                {
                                    cached
                                } else if let Some(img_bytes) = package.read_entry(&target_path)? {
                                    let d = Sha256Digest::of(&img_bytes);
                                    media_digests.insert(target_path.clone(), d);
                                    d
                                } else {
                                    self.has_complex_drawing = true;
                                    self.push_both("<img:missing>");
                                    return Ok(());
                                };
                                let marker = concat_parts(&["<img:", &digest.to_string(), ">"]);
                                self.push_both(&marker);
                                self.images.push(ParaImage {
                                    run_range: r_start..end,
                                    embed_value_range,
                                    target_path,
                                    digest,
                                });
                            } else {
                                self.has_complex_drawing = true;
                                self.push_both("<img:unresolved>");
                            }
                        }
                        _ => {
                            self.has_complex_drawing = true;
                            self.push_both("<img:complex>");
                        }
                    }
                } else if is_plain_text_run {
                    if !body_buf.is_empty() {
                        self.flush_plain_run(&rpr_key, &body_buf);
                    }
                } else {
                    let marker = concat_parts(&["<run:", &rpr_key, ">", &body_buf, "</run>"]);
                    self.push_both(&marker);
                }
                if let Some(last_field) = self.fields.last_mut()
                    && last_field.end > r_start
                    && last_field.end < end
                {
                    last_field.end = end;
                }
                return Ok(());
            }
            if !run.has_drawing && !run.is_plain_text_run && loc != "t" {
                run.body_buf.push_str("</>");
            }
            return Ok(());
        }

        if self
            .fld_simple_stack
            .last()
            .is_some_and(|(d, _)| *d == self.depth)
            && let Some((_, f_start)) = self.fld_simple_stack.pop()
        {
            self.fields.push(f_start..end);
        }
        if self
            .open_hyperlinks
            .last()
            .is_some_and(|(d, _, _, _)| *d == self.depth)
            && let Some((_, h_start, rid_val_range, target)) = self.open_hyperlinks.pop()
        {
            self.hyperlinks.push(HyperlinkSpan {
                range: h_start..end,
                rid_val_range,
                target,
            });
        }
        if !matches!(loc, "bookmarkStart" | "bookmarkEnd" | "proofErr") {
            self.push_both("</>");
        }
        Ok(())
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "single-pass paragraph scanner passes read-only context and mutable caches"
)]
#[inline(never)]
pub(super) fn scan_paragraph(
    source: &str,
    part_path: &str,
    index: usize,
    range: Range<usize>,
    content: Range<usize>,
    nested_in_para: Option<usize>,
    rels: &RelLookup,
    numbering: &NumberingIndex,
    package: &mut Package<'_>,
    media_digests: &mut HashMap<String, Sha256Digest>,
) -> EditResult<ParaMeta> {
    let slice = source.get(content.clone()).unwrap_or_default();
    let base = content.start;
    let mut scanner = Scanner::new(slice.as_bytes());
    let mut state = ParaScanState::new();
    loop {
        let start = base + scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(part_path, start, e.message()))?;
        let end = base + scanner.position();
        let body = slice.get(token.body.clone()).unwrap_or_default();
        let body_start = base + token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => state.on_start_or_empty(
                part_path,
                rels,
                body,
                body_start,
                start,
                end,
                token.kind == Kind::Start,
            ),
            Kind::End => state.on_end(part_path, body, end, rels, package, media_digests)?,
            Kind::Text | Kind::CData => state.on_text(&xml_scan::normalize_text(body)),
            Kind::Reference => {
                let mut buf = [0u8; 4];
                if let Some(Ok(ch)) = xml_scan::predefined_or_char_reference(body) {
                    state.on_text(ch.encode_utf8(&mut buf));
                } else {
                    let mut fallback = String::with_capacity(body.len() + 2);
                    push_xml_ref(&mut fallback, body);
                    state.on_text(&fallback);
                }
            }
            _ => {}
        }
    }
    for f_start in state.fld_char_starts {
        state.fields.push(f_start..content.end);
    }
    state.style.effective_num = numbering.effective(state.style.num_id.as_deref());
    match &state.style.effective_num {
        EffectiveNum::None => state.ppr_buf.push_str("\0num:none"),
        EffectiveNum::ExplicitZero => state.ppr_buf.push_str("\0num:0"),
        EffectiveNum::Defined(d) => {
            state.ppr_buf.push_str("\0num:");
            state.ppr_buf.push_str(&d.to_string());
        }
        EffectiveNum::Unresolved(id) => {
            state.ppr_buf.push_str("\0num:unresolved:");
            state.ppr_buf.push_str(id);
        }
    }
    let ppr_digest = Sha256Digest::of(state.ppr_buf.as_bytes());
    let inline_digest = Sha256Digest::of(state.inline_buf.as_bytes());
    let inline_structure_digest = Sha256Digest::of(state.struct_buf.as_bytes());
    Ok(ParaMeta {
        index,
        range,
        content,
        container: 0,
        nested_in_para,
        style: state.style,
        ppr_range: state.ppr_range,
        ppr_digest,
        has_ppr_change: state.has_ppr_change,
        inline_digest,
        inline_structure_digest,
        has_sect_pr: state.has_sect_pr,
        field_ranges: state.fields,
        has_simple_field: state.has_simple_field,
        has_complex_field: state.has_complex_field,
        hyperlinks: state.hyperlinks,
        images: state.images,
        comments: state.comments,
        has_math: state.has_math,
        has_complex_drawing: state.has_complex_drawing,
        has_ref_or_object: state.has_ref_or_object,
        has_existing_revision: state.has_existing_revision,
        has_comment_range: state.has_comment_range,
    })
}
