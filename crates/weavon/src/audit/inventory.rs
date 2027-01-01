//! Independent source inventory and written-output verification.

mod office;
mod scan;
mod tokens;
#[cfg(feature = "format-office")]
mod xlsx;
mod xml;

#[cfg(feature = "format-office")]
pub(super) use office::{open_zip_sorted, read_utf8};

use weavon_core::{Context, FormatId, ReaderOptions, Result, TrackChanges};

use super::{
    InventoryItem, InventoryState, LossCategory, LossEvent, LossOrigin, LossSeverity,
    OutputArtifact, SourceInput, cold_word,
};
#[cfg(feature = "format-office")]
use scan::decode_annotation;
use scan::{
    META_ABSTRACT, META_ALL, META_ALT_BIT, META_AUTHOR, META_COUNT, META_DATE, META_SUBTITLE,
    META_TITLE, MetaSlots, TextScan, is_html_format, parse_text_doc, parsed_meta_roles,
    scan_pandoc_doc, scan_plain_output,
};
use tokens::{BAG_MATH, BAG_PUNCT, BAG_TEXT, TokenBag};

pub(super) fn detail_text(idx: usize) -> &'static str {
    cold_word(38, idx)
}
pub(super) const DETAIL_VERIFIED: usize = 0;
pub(super) const DETAIL_ABSENT: usize = 1;
pub(super) const DETAIL_NOT_VERIFIED: usize = 2;
#[cfg(feature = "format-office")]
pub(super) const DETAIL_EXCLUDED: usize = 3;

pub(super) fn cap_u32(n: usize) -> u32 {
    n.min(u32::MAX as usize) as u32
}

pub(super) struct InspectCtx<'a> {
    pub(super) view: &'a mut OutputView,
    #[cfg_attr(
        not(feature = "format-office"),
        allow(dead_code, reason = "used by Office inventory")
    )]
    pub(super) replayed: bool,
    #[cfg_attr(
        not(feature = "format-office"),
        allow(dead_code, reason = "used by Office inventory")
    )]
    pub(super) track_changes: TrackChanges,
    #[cfg_attr(
        not(feature = "format-office"),
        allow(dead_code, reason = "used by Office inventory")
    )]
    pub(super) include_hidden: bool,
    #[cfg_attr(
        not(feature = "format-office"),
        allow(dead_code, reason = "used by Office inventory")
    )]
    pub(super) include_notes: bool,
    pub(super) standalone: bool,
    pub(super) existing_events: &'a [LossEvent],
    pub(super) context: &'a Context,
    pub(super) items: Vec<InventoryItem>,
    pub(super) extra_events: Vec<LossEvent>,
}

impl InspectCtx<'_> {
    #[cold]
    #[inline(never)]
    pub(super) fn push_item(
        &mut self,
        kind: &str,
        source: Option<&str>,
        state: InventoryState,
        count: u32,
        detail: &str,
    ) {
        self.items.push(InventoryItem {
            kind: kind.to_owned(),
            source: source.map(str::to_owned),
            state,
            count,
            detail: detail.to_owned(),
        });
    }

    #[cold]
    #[inline(never)]
    pub(super) fn record_checked(
        &mut self,
        kind: &str,
        source: Option<&str>,
        count: u32,
        kept: bool,
        lost_event: Option<(&str, LossCategory)>,
    ) {
        let (state, detail_id) = if kept {
            (InventoryState::Kept, DETAIL_VERIFIED)
        } else {
            (InventoryState::Lost, DETAIL_ABSENT)
        };
        let detail = detail_text(detail_id);
        self.push_item(kind, source, state, count, detail);
        if !kept && let Some((code, cat)) = lost_event {
            let mut ev =
                LossEvent::new(code, LossSeverity::Dropped, cat, LossOrigin::Reader, detail)
                    .with_count(count);
            if let Some(sub) = source {
                ev = ev.with_subject(sub);
            }
            self.extra_events.push(ev);
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn has_event(&self, code: &str) -> bool {
        self.existing_events.iter().any(|e| e.code == code)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn has_dropped_event(&self, code: &str) -> bool {
        self.existing_events
            .iter()
            .any(|e| e.code == code && e.severity == LossSeverity::Dropped)
    }

    #[cfg(feature = "format-office")]
    #[cold]
    #[inline(never)]
    pub(super) fn part_kept(&mut self, part: &str, text: &str) -> bool {
        if self.replayed && self.view.has_zip_entry(part) {
            return true;
        }
        self.view.consume_source_text(text)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn record_media(
        &mut self,
        kind: &str,
        source: Option<&str>,
        expected: usize,
        replayed: bool,
    ) {
        let count = cap_u32(expected);
        let ref_kept = self.view.image_count >= expected
            && (replayed
                || (!self.has_event("image-dropped") && !self.has_dropped_event("media-missing")));
        if ref_kept && !replayed && self.has_event("media-missing") {
            self.push_item(
                kind,
                source,
                InventoryState::Changed,
                count,
                detail_text(DETAIL_VERIFIED),
            );
        } else {
            let ev = (!self.has_event("image-dropped") && !self.has_event("media-missing"))
                .then_some(("image-dropped", LossCategory::Image));
            self.record_checked(kind, source, count, ref_kept, ev);
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn record_math(&mut self, source: Option<&str>, expected: usize, math_text: &str) {
        let count = cap_u32(expected);
        let degraded = self.has_event("math-degraded") || self.has_event("W_PDF_MATH_FALLBACK");
        let text_ok = self.replayed || self.view.consume_math_text(math_text);
        let expects_markup = !self.replayed && self.view.format != Some(FormatId::Pdf);
        let markup_ok = !expects_markup || self.view.math_count >= expected;
        if degraded && (text_ok || self.view.non_empty) {
            self.push_item(
                "math",
                source,
                InventoryState::Changed,
                count,
                detail_text(DETAIL_VERIFIED),
            );
        } else {
            let kept = text_ok && markup_ok;
            self.record_checked(
                "math",
                source,
                count,
                kept,
                Some(("source-math-lost", LossCategory::Math)),
            );
        }
    }

    #[cfg(any(feature = "format-office", feature = "format-html"))]
    #[cold]
    #[inline(never)]
    pub(super) fn record_text_part(
        &mut self,
        kind: &str,
        source: Option<&str>,
        count: u32,
        text: &str,
        lost_code: &str,
    ) -> bool {
        let kept = self.replayed || self.view.consume_source_text(text);
        self.record_checked(
            kind,
            source,
            count,
            kept,
            Some((lost_code, LossCategory::Element)),
        );
        kept
    }
}

fn is_zip_format(fmt: FormatId) -> bool {
    matches!(
        fmt,
        FormatId::Docx
            | FormatId::Pptx
            | FormatId::Odt
            | FormatId::Xlsx
            | FormatId::Epub
            | FormatId::Epub2
            | FormatId::Epub3
            | FormatId::Chunkedhtml
    )
}

/// Inspects raw `sources` independently of the converter, compares them
/// against the written `output`, and returns the source inventory plus any
/// additional loss events proved by inspecting the written output.
pub fn inspect_conversion(
    sources: &[SourceInput<'_>],
    output: &OutputArtifact<'_>,
    reader_options: &ReaderOptions,
    existing_events: &[LossEvent],
    context: &Context,
) -> Result<(Vec<InventoryItem>, Vec<LossEvent>)> {
    inspect_conversion_flags(
        sources,
        output,
        reader_options.track_changes,
        reader_options
            .extensions
            .contains(weavon_core::Extension::XHidden),
        reader_options
            .extensions
            .contains(weavon_core::Extension::XNotes),
        reader_options.standalone,
        existing_events,
        context,
    )
}

/// Lightweight entry point avoiding `ReaderOptions` cloning in the CLI pipeline.
#[cold]
#[inline(never)]
#[allow(
    clippy::too_many_arguments,
    reason = "CLI pipeline forwards reader flags without cloning ReaderOptions"
)]
pub fn inspect_conversion_flags(
    sources: &[SourceInput<'_>],
    output: &OutputArtifact<'_>,
    track_changes: TrackChanges,
    include_hidden: bool,
    include_notes: bool,
    standalone: bool,
    existing_events: &[LossEvent],
    context: &Context,
) -> Result<(Vec<InventoryItem>, Vec<LossEvent>)> {
    let target_fmt = parse_format(output.format);
    let mut view = OutputView::from_artifact(output, target_fmt, context)?;
    let mut ctx = InspectCtx {
        view: &mut view,
        replayed: output.replayed_package,
        track_changes,
        include_hidden,
        include_notes,
        standalone,
        existing_events,
        context,
        items: Vec::new(),
        extra_events: Vec::new(),
    };
    let mut saw_pdf_layout = false;

    for source in sources {
        context.check_deadline()?;
        let src_fmt = parse_format(source.format);
        match src_fmt {
            Some(fmt) if is_zip_format(fmt) && fmt != FormatId::Chunkedhtml => {
                office::inspect_archive(source, fmt, &mut ctx)?;
            }
            Some(FormatId::Pdf) => {
                saw_pdf_layout = true;
                inspect_pdf(source, output.layout_verified, &mut ctx);
            }
            _ => inspect_text_source(source, src_fmt, &mut ctx)?,
        }
    }

    if target_fmt == Some(FormatId::Pdf) && !saw_pdf_layout {
        push_pdf_layout("pdf", output.layout_verified, &mut ctx);
    }

    add_event_inventory(&mut ctx.items, existing_events);
    Ok((ctx.items, ctx.extra_events))
}

#[cold]
#[inline(never)]
fn push_pdf_layout(label: &str, verified: bool, ctx: &mut InspectCtx<'_>) {
    let (state, detail) = if verified {
        (InventoryState::Kept, DETAIL_VERIFIED)
    } else {
        (InventoryState::NotChecked, DETAIL_NOT_VERIFIED)
    };
    ctx.push_item("page-layout", Some(label), state, 1, detail_text(detail));
}

fn parse_format(format: &str) -> Option<FormatId> {
    let end = format
        .bytes()
        .position(|b| b == b'+' || b == b'-')
        .unwrap_or(format.len());
    FormatId::from_name(&format[..end].to_ascii_lowercase())
}

pub(super) struct OutputView {
    tokens: TokenBag,
    punct_tokens: TokenBag,
    math_tokens: TokenBag,
    math_from_body: bool,
    meta: MetaSlots,
    meta_roles_supported: u8,
    zip_entries: Vec<String>,
    non_empty: bool,
    format: Option<FormatId>,
    links: Vec<String>,
    pub(super) image_count: usize,
    pub(super) math_count: usize,
    pub(super) table_count: usize,
    #[cfg_attr(
        not(feature = "format-office"),
        allow(dead_code, reason = "used by Office inventory")
    )]
    annotations: Vec<String>,
}

impl OutputView {
    #[cold]
    #[inline(never)]
    fn from_artifact(
        output: &OutputArtifact<'_>,
        fmt: Option<FormatId>,
        context: &Context,
    ) -> Result<Self> {
        let mut zip_entries = Vec::new();
        let mut links = Vec::new();
        let mut annotations = Vec::new();
        let mut meta = MetaSlots::default();
        let math_text;
        let mut math_fallback_from_body = false;
        let image_count;
        let mut math_count = 0usize;
        let mut table_count = 0usize;
        let meta_roles_supported;

        let body_text = match fmt {
            Some(f) if is_zip_format(f) => {
                let z = office::extract_zip_output(output.bytes, &mut zip_entries, context)?;
                links = z.links;
                image_count = z.image_count;
                math_count = z.math_count;
                math_text = z.math_text;
                table_count = z.table_count;
                annotations = z.annotations;
                meta = z.meta;
                meta_roles_supported = match f {
                    FormatId::Docx | FormatId::Odt | FormatId::Chunkedhtml => META_ALL,
                    FormatId::Epub | FormatId::Epub2 | FormatId::Epub3 => {
                        (1 << META_TITLE)
                            | (1 << META_SUBTITLE)
                            | (1 << META_AUTHOR)
                            | (1 << META_DATE)
                            | (1 << META_ABSTRACT)
                    }
                    _ => 0,
                };
                z.text
            }
            Some(FormatId::Pdf) => {
                image_count = count_bytes(output.bytes, b"/Subtype /Image")
                    + count_bytes(output.bytes, b"/Subtype/Image");
                extract_pdf_uris(output.bytes, &mut links);
                meta_roles_supported = 0;
                math_fallback_from_body = true;
                let (body, pdf_math) = extract_pdf_parts(output.bytes, context).unwrap_or_default();
                math_text = pdf_math;
                body
            }
            _ => {
                let s = String::from_utf8_lossy(output.bytes);
                let scan = if is_html_format(fmt) || s.trim_start().starts_with('<') {
                    meta_roles_supported = META_ALL;
                    xml::scan_html_text(&s, context)?
                } else if let Some(doc) = parse_text_doc(output.format, &s, context) {
                    meta_roles_supported = parsed_meta_roles(fmt);
                    scan_pandoc_doc(&doc, true, false)
                } else {
                    meta_roles_supported = 0;
                    math_fallback_from_body = true;
                    scan_plain_output(&s)
                };
                links = scan.links;
                image_count = scan.image_count;
                math_count = scan.math_count;
                math_text = scan.math_text;
                table_count = scan.table_count;
                annotations = scan.annotations;
                meta = scan.meta;
                scan.body_text
            }
        };
        let tokens = TokenBag::build(&body_text, BAG_TEXT);
        let punct_tokens = TokenBag::build(&body_text, BAG_PUNCT);
        let math_tokens = if math_text.is_empty() && math_fallback_from_body {
            TokenBag::build(&body_text, BAG_MATH)
        } else {
            TokenBag::build(&math_text, BAG_MATH)
        };
        let non_empty = !tokens.is_empty()
            || !punct_tokens.is_empty()
            || !math_tokens.is_empty()
            || !zip_entries.is_empty()
            || image_count > 0;
        Ok(Self {
            tokens,
            punct_tokens,
            math_tokens,
            math_from_body: math_fallback_from_body,
            meta,
            meta_roles_supported,
            zip_entries,
            non_empty,
            format: fmt,
            links,
            image_count,
            math_count,
            table_count,
            annotations,
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn consume_source_text(&mut self, source_text: &str) -> bool {
        if self.math_from_body {
            let body_math = TokenBag::build(source_text, BAG_MATH);
            if !body_math.is_empty() {
                let _ = self.math_tokens.consume(&body_math);
            }
        }
        let needed = TokenBag::build(source_text, BAG_TEXT);
        if needed.is_empty() {
            if source_text.trim().is_empty() {
                return true;
            }
            return self.consume_punct(source_text);
        }
        self.tokens.consume(&needed)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn consume_punct(&mut self, source_text: &str) -> bool {
        let needed = TokenBag::build(source_text, BAG_PUNCT);
        if needed.is_empty() {
            return source_text.trim().is_empty();
        }
        self.punct_tokens.consume(&needed)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn consume_math_text(&mut self, source_math: &str) -> bool {
        let needed = TokenBag::build(source_math, BAG_MATH);
        if needed.is_empty() {
            return source_math.trim().is_empty();
        }
        self.math_tokens.consume(&needed)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn has_meta_field(&self, idx: u8, source_text: &str) -> bool {
        let mut mode = BAG_TEXT;
        let mut needed = TokenBag::build(source_text, BAG_TEXT);
        if needed.is_empty() {
            if source_text.trim().is_empty() {
                return true;
            }
            mode = BAG_PUNCT;
            needed = TokenBag::build(source_text, BAG_PUNCT);
            if needed.is_empty() {
                return false;
            }
        }
        for slot in [idx, idx | META_ALT_BIT] {
            let cand = self.meta.get(slot);
            if !cand.is_empty() && TokenBag::build(cand, mode).consume(&needed) {
                return true;
            }
        }
        false
    }

    #[cold]
    #[inline(never)]
    pub(super) fn consume_link(&mut self, url: &str) -> bool {
        if let Some(pos) = self.links.iter().position(|candidate| {
            candidate == url
                || (url.ends_with(".md")
                    && candidate.strip_suffix(".html") == url.strip_suffix(".md"))
        }) {
            self.links.swap_remove(pos);
            return true;
        }
        false
    }

    #[cfg(feature = "format-office")]
    #[cold]
    #[inline(never)]
    fn consume_annotations(&mut self, needed: &[String]) -> bool {
        let mut ok = true;
        for req in needed {
            let pos = self
                .annotations
                .iter()
                .position(|cand| cand == req)
                .or_else(|| {
                    let (r_role, r_author, r_date) = decode_annotation(req);
                    (r_author.is_empty() || r_date.is_empty()).then(|| {
                        self.annotations.iter().position(|cand| {
                            let (c_role, c_author, c_date) = decode_annotation(cand);
                            c_role == r_role
                                && (r_author.is_empty() || c_author == r_author)
                                && (r_date.is_empty() || c_date == r_date)
                        })
                    })?
                });
            if let Some(idx) = pos {
                self.annotations.swap_remove(idx);
            } else {
                ok = false;
            }
        }
        ok
    }

    #[cfg_attr(
        not(feature = "format-office"),
        allow(dead_code, reason = "used by Office inventory")
    )]
    pub(super) fn has_zip_entry(&self, name: &str) -> bool {
        self.zip_entries.iter().any(|e| e == name)
    }
}

#[cold]
#[inline(never)]
fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cold]
#[inline(never)]
fn count_bytes(mut hay: &[u8], needle: &[u8]) -> usize {
    let mut count = 0;
    while let Some(pos) = find_bytes(hay, needle) {
        count += 1;
        hay = &hay[pos + needle.len()..];
    }
    count
}

#[cold]
#[inline(never)]
fn extract_pdf_uris(bytes: &[u8], out: &mut Vec<String>) {
    let mut i = 0;
    while let Some(rel) = find_bytes(&bytes[i..], b"/URI") {
        let mut p = i + rel + 4;
        while p < bytes.len() && bytes[p].is_ascii_whitespace() {
            p += 1;
        }
        if bytes.get(p) == Some(&b'(') {
            p += 1;
            let mut uri = Vec::new();
            let mut depth = 1usize;
            while p < bytes.len() && depth > 0 {
                let c = bytes[p];
                if c == b'\\' && p + 1 < bytes.len() {
                    uri.push(bytes[p + 1]);
                    p += 2;
                    continue;
                }
                depth = match c {
                    b'(' => depth + 1,
                    b')' => depth - 1,
                    _ => depth,
                };
                if depth > 0 {
                    uri.push(c);
                }
                p += 1;
            }
            if let Ok(s) = String::from_utf8(uri)
                && !s.is_empty()
            {
                out.push(s);
            }
        }
        i = p.max(i + rel + 4);
    }
}

#[cfg(feature = "reader-pdf")]
#[cold]
#[inline(never)]
fn extract_pdf_parts(bytes: &[u8], context: &Context) -> Option<(String, String)> {
    let mut scratch = Context::pure();
    scratch.limits = context.limits;
    let doc = weavon_pdf::read_pdf(bytes, &ReaderOptions::default(), &mut scratch).ok()?;
    let scan = scan_pandoc_doc(&doc, false, true);
    Some((scan.body_text, scan.math_text))
}

#[cfg(not(feature = "reader-pdf"))]
fn extract_pdf_parts(_: &[u8], _: &Context) -> Option<(String, String)> {
    None
}

#[cold]
#[inline(never)]
fn extract_pdf_text(bytes: &[u8], context: &Context) -> Option<String> {
    extract_pdf_parts(bytes, context).map(|(body, _)| body)
}

#[cold]
#[inline(never)]
fn inspect_pdf(source: &SourceInput<'_>, layout_verified: bool, ctx: &mut InspectCtx<'_>) {
    let label = if source.name.is_empty() {
        "pdf"
    } else {
        source.name
    };
    push_pdf_layout(label, layout_verified, ctx);

    let has_pages = find_bytes(source.bytes, b"/Type /Page").is_some()
        || find_bytes(source.bytes, b"/Type/Page").is_some();
    if let Some(src_text) = extract_pdf_text(source.bytes, ctx.context)
        && !src_text.trim().is_empty()
    {
        let kept = ctx.view.consume_source_text(&src_text);
        if kept {
            let state = if ctx
                .existing_events
                .iter()
                .any(|e| e.category == LossCategory::Font)
            {
                InventoryState::Changed
            } else {
                InventoryState::Kept
            };
            ctx.push_item("body", Some(label), state, 1, detail_text(DETAIL_VERIFIED));
        } else {
            ctx.record_checked(
                "body",
                Some(label),
                1,
                false,
                Some(("source-body-lost", LossCategory::Element)),
            );
        }
    } else if has_pages && !ctx.view.non_empty {
        ctx.record_checked(
            "body",
            Some(label),
            1,
            false,
            Some(("source-body-lost", LossCategory::Element)),
        );
    } else if has_pages {
        ctx.push_item(
            "body",
            Some(label),
            InventoryState::NotChecked,
            1,
            detail_text(DETAIL_NOT_VERIFIED),
        );
    }
    if find_bytes(source.bytes, b"/Subtype /Image").is_some()
        || find_bytes(source.bytes, b"/Subtype/Image").is_some()
    {
        ctx.push_item(
            "pdf-images",
            Some(label),
            InventoryState::NotChecked,
            1,
            detail_text(DETAIL_NOT_VERIFIED),
        );
    }
    if find_bytes(source.bytes, b"/Annots").is_some() {
        ctx.push_item(
            "annotations",
            Some(label),
            InventoryState::NotChecked,
            1,
            detail_text(DETAIL_NOT_VERIFIED),
        );
    }
}

fn expects_table_markup(fmt: Option<FormatId>) -> bool {
    is_html_format(fmt)
        || matches!(
            fmt,
            Some(
                FormatId::Latex
                    | FormatId::Beamer
                    | FormatId::Context
                    | FormatId::Docx
                    | FormatId::Odt
                    | FormatId::Json
                    | FormatId::Typst
            )
        )
}

fn expects_meta_output(standalone: bool, fmt: Option<FormatId>) -> bool {
    standalone
        || matches!(
            fmt,
            Some(
                FormatId::Json
                    | FormatId::Docx
                    | FormatId::Odt
                    | FormatId::Epub
                    | FormatId::Epub2
                    | FormatId::Epub3
                    | FormatId::Pdf
            )
        )
}

#[cold]
#[inline(never)]
fn inspect_text_source(
    source: &SourceInput<'_>,
    src_fmt: Option<FormatId>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    let raw = String::from_utf8_lossy(source.bytes);
    let scan = if is_html_format(src_fmt) {
        xml::scan_html_text(&raw, ctx.context)?
    } else if src_fmt != Some(FormatId::Plain)
        && let Some(doc) = parse_text_doc(source.format, &raw, ctx.context)
    {
        scan_pandoc_doc(&doc, true, false)
    } else {
        TextScan {
            body_text: raw.into_owned(),
            ..TextScan::default()
        }
    };
    let label = (!source.name.is_empty()).then_some(source.name);
    let has_structure = scan.image_count > 0
        || scan.math_count > 0
        || scan.table_count > 0
        || !scan.links.is_empty();

    let has_body_tokens = !TokenBag::build(&scan.body_text, BAG_TEXT).is_empty();
    let has_body_content = has_body_tokens || !scan.body_text.trim().is_empty();
    if has_body_content || !has_structure {
        let kept = if !has_body_content {
            true
        } else if !has_body_tokens {
            ctx.view.consume_punct(&scan.body_text)
        } else {
            ctx.view.consume_source_text(&scan.body_text)
                && (scan.fallback_punct.is_empty() || ctx.view.consume_punct(&scan.fallback_punct))
        };
        ctx.record_checked(
            "body",
            label,
            1,
            kept,
            Some(("source-body-lost", LossCategory::Element)),
        );
    }

    if expects_meta_output(ctx.standalone, ctx.view.format) {
        let mut any_meta = false;
        let mut any_lost = false;
        let mut any_unchecked = false;
        for i in 0..META_COUNT {
            let primary = scan.meta.get(i);
            let field = if !primary.trim().is_empty() {
                primary
            } else {
                scan.meta.get(i | META_ALT_BIT)
            };
            if field.trim().is_empty() {
                continue;
            }
            any_meta = true;
            if ctx.view.meta_roles_supported & (1 << i) == 0 {
                any_unchecked = true;
            } else if !ctx.view.has_meta_field(i, field) {
                any_lost = true;
            }
        }
        if any_meta {
            if any_lost {
                let ev = (!ctx.has_event("metadata-dropped"))
                    .then_some(("metadata-dropped", LossCategory::Element));
                ctx.record_checked("metadata", label, 1, false, ev);
            } else if any_unchecked {
                if ctx.has_event("metadata-dropped") {
                    ctx.record_checked("metadata", label, 1, false, None);
                } else {
                    ctx.push_item(
                        "metadata",
                        label,
                        InventoryState::NotChecked,
                        1,
                        detail_text(DETAIL_NOT_VERIFIED),
                    );
                }
            } else {
                ctx.record_checked("metadata", label, 1, true, None);
            }
        }
    }

    if !scan.links.is_empty() {
        let mut all_kept = true;
        for url in &scan.links {
            if !ctx.view.consume_link(url) {
                all_kept = false;
            }
        }
        let ev = (!ctx.has_event("link-destination-dropped"))
            .then_some(("link-destination-dropped", LossCategory::Element));
        ctx.record_checked("links", label, cap_u32(scan.links.len()), all_kept, ev);
    }

    if scan.image_count > 0 {
        ctx.record_media("images", label, scan.image_count, false);
    }

    if scan.math_count > 0 {
        ctx.record_math(label, scan.math_count, &scan.math_text);
    }

    if scan.table_count > 0 && expects_table_markup(ctx.view.format) {
        let count = cap_u32(scan.table_count);
        let kept = ctx.view.table_count >= scan.table_count;
        if kept && ctx.has_event("table-degraded") {
            ctx.push_item(
                "tables",
                label,
                InventoryState::Changed,
                count,
                detail_text(DETAIL_VERIFIED),
            );
        } else {
            ctx.record_checked(
                "tables",
                label,
                count,
                kept,
                Some(("source-table-lost", LossCategory::Table)),
            );
        }
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn add_event_inventory(items: &mut Vec<InventoryItem>, events: &[LossEvent]) {
    for event in events {
        let dropped = event.severity == LossSeverity::Dropped;
        let state = if dropped {
            InventoryState::Lost
        } else {
            InventoryState::Changed
        };
        let kind = event.category.as_str();
        let mut seen = false;
        for item in items.iter() {
            if item.state == state
                && (item.kind == kind
                    || (event.category == LossCategory::Comment && item.kind == "comments")
                    || (event.category == LossCategory::TrackedChange
                        && item.kind == "tracked-changes")
                    || (event.category == LossCategory::Note
                        && matches!(item.kind.as_str(), "footnotes" | "endnotes"))
                    || (event.category == LossCategory::Image
                        && matches!(item.kind.as_str(), "images" | "media"))
                    || (event.category == LossCategory::Math && item.kind == "math")
                    || (event.category == LossCategory::Table && item.kind == "tables")
                    || (event.code == "link-destination-dropped" && item.kind == "links")
                    || (event.code == "metadata-dropped" && item.kind == "metadata"))
            {
                seen = true;
                break;
            }
        }
        if seen {
            continue;
        }
        let mut count = 0u32;
        for e in events {
            if e.category == event.category && (e.severity == LossSeverity::Dropped) == dropped {
                count = count.saturating_add(e.count);
            }
        }
        items.push(InventoryItem {
            kind: kind.to_owned(),
            source: event.subject.clone(),
            state,
            count: count.max(1),
            detail: event.message.clone(),
        });
    }
}
