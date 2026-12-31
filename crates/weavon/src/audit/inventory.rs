//! Independent source inventory and written-output verification.

mod office;

#[cfg(feature = "format-office")]
pub(super) use office::{open_zip_sorted, read_utf8};

use weavon_core::{Context, FormatId, ReaderOptions, Result, TrackChanges};

use super::xml_ns::decode_xml_text;
use super::{
    InventoryItem, InventoryState, LossCategory, LossEvent, LossOrigin, LossSeverity,
    OutputArtifact, SourceInput, cold_word,
};

pub(super) fn detail_text(idx: usize) -> &'static str {
    cold_word(38, idx)
}
pub(super) const DETAIL_VERIFIED: usize = 0;
pub(super) const DETAIL_ABSENT: usize = 1;
pub(super) const DETAIL_NOT_VERIFIED: usize = 2;
#[cfg(feature = "format-office")]
pub(super) const DETAIL_EXCLUDED: usize = 3;

pub(super) struct InspectCtx<'a> {
    pub(super) view: &'a OutputView,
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
    pub(super) existing_events: &'a [LossEvent],
    #[cfg_attr(
        not(any(feature = "format-office", feature = "format-html")),
        allow(dead_code, reason = "used by archive inventory")
    )]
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

    #[cfg(feature = "format-office")]
    #[cold]
    #[inline(never)]
    pub(super) fn has_event(&self, code: &str) -> bool {
        self.existing_events.iter().any(|e| e.code == code)
    }

    #[cfg(feature = "format-office")]
    #[cold]
    #[inline(never)]
    pub(super) fn part_kept(&self, part: &str, text: &str) -> bool {
        (self.replayed && self.view.has_zip_entry(part))
            || text.trim().is_empty()
            || self.view.contains_source_text(text)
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
    ) {
        let kept = self.replayed || text.trim().is_empty() || self.view.contains_source_text(text);
        self.record_checked(
            kind,
            source,
            count,
            kept,
            Some((lost_code, LossCategory::Element)),
        );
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
        existing_events,
        context,
    )
}

/// Lightweight entry point avoiding `ReaderOptions` cloning in the CLI pipeline.
#[cold]
#[inline(never)]
pub fn inspect_conversion_flags(
    sources: &[SourceInput<'_>],
    output: &OutputArtifact<'_>,
    track_changes: TrackChanges,
    include_hidden: bool,
    include_notes: bool,
    existing_events: &[LossEvent],
    context: &Context,
) -> Result<(Vec<InventoryItem>, Vec<LossEvent>)> {
    let target_fmt = parse_format(output.format);
    let view = OutputView::from_artifact(output, target_fmt, context)?;
    let mut ctx = InspectCtx {
        view: &view,
        replayed: output.replayed_package,
        track_changes,
        include_hidden,
        include_notes,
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
            _ => inspect_text_source(source, src_fmt, &mut ctx),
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
    normalized_text: String,
    zip_entries: Vec<String>,
    non_empty: bool,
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
        let raw_text = match fmt {
            Some(f) if is_zip_format(f) => {
                office::extract_zip_output_text(output.bytes, &mut zip_entries, context)?
            }
            Some(FormatId::Pdf) => extract_pdf_output_text(output.bytes, context),
            _ => {
                let s = String::from_utf8_lossy(output.bytes);
                if s.trim_start().starts_with('<') {
                    strip_tags(&s)
                } else {
                    plain_source_text(&s, 0)
                }
            }
        };
        let normalized_text = normalize_searchable(&raw_text);
        let non_empty = !normalized_text.is_empty() || !zip_entries.is_empty();
        Ok(Self {
            normalized_text,
            zip_entries,
            non_empty,
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn contains_source_text(&self, source_text: &str) -> bool {
        let norm = normalize_searchable(source_text);
        if norm.is_empty() {
            return true;
        }
        let (mut checked, mut matched) = (0usize, 0usize);
        let mut any_token = false;
        for w in norm.split(' ') {
            if w.len() >= 2 || w.bytes().any(|b| b.is_ascii_digit()) {
                any_token = true;
                if self.normalized_text.is_empty() {
                    return false;
                }
                checked += 1;
                matched += usize::from(self.normalized_text.contains(w));
                if checked >= 32 {
                    break;
                }
            }
        }
        if !any_token || self.normalized_text.contains(&norm) {
            return true;
        }
        if checked <= 6 {
            matched == checked
        } else {
            matched * 4 >= checked * 3
        }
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
fn normalize_searchable(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::with_capacity(lower.len().min(4096));
    let mut space = true;
    for ch in lower.chars() {
        if ch.is_alphanumeric() || matches!(ch, '£' | '€' | '¥' | '%') {
            out.push(ch);
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

#[cold]
#[inline(never)]
fn strip_tags(text: &str) -> String {
    let mut plain = String::with_capacity(text.len().min(4096));
    let mut rest = text;
    while let Some(lt) = rest.find('<') {
        decode_xml_text(&rest[..lt], &mut plain);
        plain.push(' ');
        let Some(gt) = rest[lt + 1..].find('>') else {
            break;
        };
        rest = &rest[lt + 2 + gt..];
    }
    decode_xml_text(rest, &mut plain);
    plain
}

#[cold]
#[inline(never)]
fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn skip_to(b: &[u8], mut i: usize, ch: u8) -> usize {
    while i < b.len() && b[i] != ch {
        i += 1;
    }
    i
}

/// Extracts searchable words from `text` (`mode`: 0 = plain, 1 = Markdown, 2 = LaTeX).
#[cold]
#[inline(never)]
fn plain_source_text(text: &str, mode: u8) -> String {
    let body = if mode == 1 {
        if let Some(rest) = text
            .strip_prefix("---\n")
            .or_else(|| text.strip_prefix("---\r\n"))
        {
            rest.find("\n---")
                .or_else(|| rest.find("\n..."))
                .map_or(text, |end| {
                    let after = &rest[end + 4..];
                    after.find('\n').map_or("", |nl| &after[nl + 1..])
                })
        } else {
            text
        }
    } else if mode == 2 {
        let s = text
            .split_once("\\begin{document}")
            .map_or(text, |(_, b)| b);
        s.split_once("\\end{document}").map_or(s, |(b, _)| b)
    } else {
        text
    };
    let b = body.as_bytes();
    let mut out = Vec::with_capacity(b.len().min(4096));
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'\\' && i + 1 < b.len() {
            i += 1;
            if mode == 2 {
                let cmd_start = i;
                while i < b.len() && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let cmd = &b[cmd_start..i];
                if (cmd == b"begin" || cmd == b"end") && b.get(i) == Some(&b'{') {
                    let end = skip_to(b, i + 1, b'}');
                    let env = &b[i + 1..end];
                    i = (end + 1).min(b.len());
                    if cmd == b"begin"
                        && (env == b"tabular" || env == b"array")
                        && b.get(i) == Some(&b'{')
                    {
                        i = (skip_to(b, i + 1, b'}') + 1).min(b.len());
                    }
                }
                out.push(b' ');
            } else {
                out.push(if matches!(b[i], b'n' | b'r' | b't') {
                    b' '
                } else {
                    b[i]
                });
                i += 1;
            }
        } else if mode == 2 && c == b'%' {
            i = skip_to(b, i, b'\n');
        } else if mode == 1
            && (c == b'`' || c == b'~')
            && (i == 0 || b[i - 1] == b'\n')
            && i + 2 < b.len()
            && b[i + 1] == c
            && b[i + 2] == c
        {
            let nl = skip_to(b, i, b'\n');
            let is_raw = find_bytes(&b[i..nl], b"{=").is_some();
            i = (nl + 1).min(b.len());
            if is_raw {
                let needle: &[u8] = if c == b'`' { b"\n```" } else { b"\n~~~" };
                i = find_bytes(&b[i..], needle).map_or(b.len(), |p| (i + p + 4).min(b.len()));
            }
        } else if mode == 1
            && ((c == b']' && i + 1 < b.len() && b[i + 1] == b'(') || c == b'{' || c == b'<')
        {
            let close = match c {
                b']' => b')',
                b'{' => b'}',
                _ => b'>',
            };
            i = (skip_to(b, i + 1, close) + 1).min(b.len());
            out.push(b' ');
        } else {
            out.push(c);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(feature = "reader-pdf")]
#[cold]
#[inline(never)]
fn extract_pdf_output_text(bytes: &[u8], context: &Context) -> String {
    let mut scratch = Context::pure();
    scratch.limits = context.limits;
    let Ok(doc) = weavon_pdf::read_pdf(bytes, &ReaderOptions::default(), &mut scratch) else {
        return String::new();
    };
    crate::shared::stringify_blocks(&doc.blocks).into_string()
}

#[cfg(not(feature = "reader-pdf"))]
fn extract_pdf_output_text(_: &[u8], _: &Context) -> String {
    String::new()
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
    if has_pages && !ctx.view.non_empty {
        ctx.record_checked(
            "body",
            Some(label),
            1,
            false,
            Some(("source-body-lost", LossCategory::Element)),
        );
    } else if ctx.view.non_empty {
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

#[cold]
#[inline(never)]
fn json_str_text(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(pos) = rest.find("\"Str\"") {
        rest = &rest[pos + 5..];
        let Some(c_pos) = rest.find("\"c\"") else {
            break;
        };
        if rest[..c_pos].contains('}') {
            continue;
        }
        rest = &rest[c_pos + 3..];
        let Some(q) = rest.find('"') else {
            break;
        };
        rest = &rest[q + 1..];
        let b = rest.as_bytes();
        let mut i = 0;
        while i < b.len() && b[i] != b'"' {
            if b[i] == b'\\' && i + 1 < b.len() {
                i += 2;
            } else {
                i += 1;
            }
        }
        out.push_str(&rest[..i]);
        out.push(' ');
        rest = &rest[(i + 1).min(rest.len())..];
    }
    out
}

#[cold]
#[inline(never)]
fn inspect_text_source(
    source: &SourceInput<'_>,
    src_fmt: Option<FormatId>,
    ctx: &mut InspectCtx<'_>,
) {
    let raw = String::from_utf8_lossy(source.bytes);
    let plain = match src_fmt {
        Some(FormatId::Html | FormatId::Html4 | FormatId::Html5 | FormatId::Xml) => {
            strip_tags(&raw)
        }
        Some(FormatId::Json) => json_str_text(&raw),
        Some(FormatId::Latex | FormatId::Beamer) => plain_source_text(&raw, 2),
        _ => plain_source_text(&raw, 1),
    };
    let label = (!source.name.is_empty()).then_some(source.name);
    let kept = ctx.view.contains_source_text(&plain);
    ctx.record_checked(
        "body",
        label,
        1,
        kept,
        Some(("source-body-lost", LossCategory::Element)),
    );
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
                        && matches!(item.kind.as_str(), "footnotes" | "endnotes")))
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
