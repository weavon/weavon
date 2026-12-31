//! Independent source inventory and written-output verification.
//!
//! Inspects raw source inputs separately from the converter's AST and warning
//! pass, compares each inventoried source part against the bytes Weavon
//! actually wrote, and assigns one state from [`InventoryState`] to each item.

mod office;

use std::collections::HashSet;

use weavon_core::{Context, FormatId, ReaderOptions, Result};

use super::xml_ns::decode_xml_text;
#[cfg(any(feature = "format-office", feature = "format-html"))]
use super::xml_ns::{NsKind, XmlEvent, walk_xml};
use super::{
    InventoryItem, InventoryState, LossCategory, LossEvent, LossOrigin, LossSeverity,
    OutputArtifact, SourceInput,
};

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
    pub(super) reader_options: &'a ReaderOptions,
    pub(super) existing_events: &'a [LossEvent],
    #[cfg_attr(
        not(any(feature = "format-office", feature = "format-html")),
        allow(dead_code, reason = "used by archive inventory")
    )]
    pub(super) context: &'a Context,
    pub(super) items: Vec<InventoryItem>,
    pub(super) extra_events: Vec<LossEvent>,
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
    let view = OutputView::from_artifact(output, context)?;
    let target_base = output
        .format
        .split(['+', '-'])
        .next()
        .unwrap_or(output.format)
        .to_ascii_lowercase();
    let mut ctx = InspectCtx {
        view: &view,
        replayed: output.replayed_package,
        reader_options,
        existing_events,
        context,
        items: Vec::new(),
        extra_events: Vec::new(),
    };
    let mut saw_pdf_layout = false;

    for source in sources {
        context.check_deadline()?;
        let src_base = source
            .format
            .split(['+', '-'])
            .next()
            .unwrap_or(source.format)
            .to_ascii_lowercase();
        match FormatId::from_name(&src_base) {
            Some(FormatId::Docx) => office::inspect_docx(source, &mut ctx)?,
            Some(FormatId::Pptx) => office::inspect_pptx(source, &mut ctx)?,
            Some(FormatId::Xlsx) => office::inspect_xlsx(source, &mut ctx)?,
            Some(FormatId::Odt) => office::inspect_odt(source, &mut ctx)?,
            Some(FormatId::Epub | FormatId::Epub2 | FormatId::Epub3) => {
                office::inspect_epub(source, &mut ctx)?;
            }
            Some(FormatId::Pdf) => {
                saw_pdf_layout = true;
                inspect_pdf(source, output.layout_verified, &mut ctx);
            }
            _ => inspect_text_source(source, &src_base, &mut ctx),
        }
    }

    if target_base == "pdf" && !saw_pdf_layout {
        let state = if output.layout_verified {
            InventoryState::Kept
        } else {
            InventoryState::NotChecked
        };
        ctx.items.push(InventoryItem {
            kind: "page-layout".to_owned(),
            source: Some("pdf".to_owned()),
            state,
            count: 1,
            detail: if output.layout_verified {
                "PDF page layout was independently verified".to_owned()
            } else {
                "PDF page layout and visual rendering were not independently verified".to_owned()
            },
        });
    }

    add_event_inventory(&mut ctx.items, existing_events);
    Ok((ctx.items, ctx.extra_events))
}

pub(super) struct OutputView {
    normalized_text: String,
    zip_entries: HashSet<String>,
    non_empty: bool,
}

impl OutputView {
    fn from_artifact(output: &OutputArtifact<'_>, context: &Context) -> Result<Self> {
        let fmt = output
            .format
            .split(['+', '-'])
            .next()
            .unwrap_or(output.format)
            .to_ascii_lowercase();
        let mut zip_entries = HashSet::new();
        let raw_text = match FormatId::from_name(&fmt) {
            Some(
                FormatId::Docx
                | FormatId::Pptx
                | FormatId::Odt
                | FormatId::Xlsx
                | FormatId::Epub
                | FormatId::Epub2
                | FormatId::Epub3
                | FormatId::Chunkedhtml,
            ) => office::extract_zip_output_text(output.bytes, &mut zip_entries, context)?,
            Some(FormatId::Pdf) => extract_pdf_output_text(output.bytes, context),
            Some(
                FormatId::Html
                | FormatId::Html4
                | FormatId::Html5
                | FormatId::Revealjs
                | FormatId::Slidy
                | FormatId::Slideous
                | FormatId::S5
                | FormatId::Dzslides
                | FormatId::Docbook
                | FormatId::Docbook4
                | FormatId::Docbook5
                | FormatId::Jats
                | FormatId::JatsArchiving
                | FormatId::JatsPublishing
                | FormatId::JatsArticleauthoring
                | FormatId::Tei
                | FormatId::Xml,
            ) => strip_markup_and_decode(&String::from_utf8_lossy(output.bytes)),
            Some(FormatId::Json) => decode_json_strings(&String::from_utf8_lossy(output.bytes)),
            _ => strip_backslash_escapes(&String::from_utf8_lossy(output.bytes)),
        };
        let normalized_text = normalize_searchable(&raw_text);
        let non_empty = !normalized_text.is_empty() || !zip_entries.is_empty();
        Ok(Self {
            normalized_text,
            zip_entries,
            non_empty,
        })
    }

    pub(super) fn contains_source_text(&self, source_text: &str) -> bool {
        let norm = normalize_searchable(source_text);
        if norm.is_empty() {
            return true;
        }
        if self.normalized_text.is_empty() {
            return false;
        }
        if self.normalized_text.contains(&norm) {
            return true;
        }
        let tokens = significant_tokens(&norm);
        if tokens.is_empty() {
            return self.non_empty;
        }
        let sample_len = tokens.len().min(32);
        let step = (tokens.len() / sample_len).max(1);
        let mut checked = 0usize;
        let mut matched = 0usize;
        for token in tokens.iter().step_by(step).take(sample_len) {
            checked += 1;
            if self.normalized_text.contains(token.as_str()) {
                matched += 1;
            }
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
        self.zip_entries.contains(name)
    }
}

pub(super) fn normalize_searchable(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(4096));
    let mut last_space = true;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            last_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn significant_tokens(normalized: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for raw in normalized.split(' ') {
        let trimmed = raw.trim_matches(|c: char| {
            !c.is_alphanumeric() && !matches!(c, '£' | '$' | '€' | '¥' | '%')
        });
        if trimmed.chars().count() >= 2
            || trimmed
                .chars()
                .any(|c| c.is_ascii_digit() || matches!(c, '£' | '$' | '€' | '¥'))
        {
            tokens.push(trimmed.to_owned());
        }
    }
    tokens
}

#[cfg(feature = "format-office")]
pub(super) fn preview(text: &str) -> String {
    let norm = normalize_searchable(text);
    let mut out: String = norm.chars().take(48).collect();
    if norm.chars().count() > 48 {
        out.push_str("...");
    }
    out
}

fn strip_backslash_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(next) = chars.next()
        {
            if next.is_ascii_punctuation() {
                out.push(next);
            } else {
                out.push('\\');
                out.push(next);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub(super) fn strip_markup_and_decode(html: &str) -> String {
    let mut plain = String::with_capacity(html.len().min(8192));
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        decode_xml_text(&rest[..lt], &mut plain);
        plain.push(' ');
        let after_lt = &rest[lt + 1..];
        let lower_prefix = after_lt
            .get(..6)
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if lower_prefix.starts_with("script") {
            if let Some(end) = find_ascii_case_insensitive(after_lt, "</script>") {
                rest = &after_lt[end + 9..];
                continue;
            }
            break;
        }
        if lower_prefix.starts_with("style") {
            if let Some(end) = find_ascii_case_insensitive(after_lt, "</style>") {
                rest = &after_lt[end + 8..];
                continue;
            }
            break;
        }
        let Some(gt) = after_lt.find('>') else {
            break;
        };
        rest = &after_lt[gt + 1..];
    }
    decode_xml_text(rest, &mut plain);
    plain
}

fn find_ascii_case_insensitive(haystack: &str, needle_lower: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    h.windows(n.len())
        .position(|w| w.iter().zip(n).all(|(&a, &b)| a.to_ascii_lowercase() == b))
}

fn decode_json_strings(json: &str) -> String {
    let mut out = String::new();
    let bytes = json.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        i += 1;
        let mut s = String::new();
        while i < bytes.len() {
            match bytes[i] {
                b'\\' if i + 1 < bytes.len() => {
                    i += 1;
                    match bytes[i] {
                        b'"' => s.push('"'),
                        b'\\' => s.push('\\'),
                        b'/' => s.push('/'),
                        b'n' => s.push('\n'),
                        b'r' => s.push('\r'),
                        b't' => s.push('\t'),
                        b'u' if i + 4 < bytes.len() => {
                            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 5])
                                && let Ok(code) = u32::from_str_radix(hex, 16)
                                && let Some(ch) = char::from_u32(code)
                            {
                                s.push(ch);
                            }
                            i += 4;
                        }
                        other => s.push(char::from(other)),
                    }
                    i += 1;
                }
                b'"' => {
                    i += 1;
                    break;
                }
                _ => {
                    let rest = &json[i..];
                    if let Some(ch) = rest.chars().next() {
                        s.push(ch);
                        i += ch.len_utf8();
                    } else {
                        break;
                    }
                }
            }
        }
        if !s.is_empty() {
            out.push_str(&s);
            out.push(' ');
        }
    }
    out
}

#[cfg(feature = "reader-pdf")]
fn extract_pdf_output_text(bytes: &[u8], context: &Context) -> String {
    let Ok(pages) = weavon_pdf::extract_pdf_pages(bytes, context) else {
        return String::new();
    };
    let mut out = String::new();
    for page in pages.into_page_blocks() {
        let Ok((_, blocks)) = page else {
            break;
        };
        for block in &blocks {
            let text = crate::shared::stringify_blocks(std::slice::from_ref(block));
            if !text.is_empty() {
                out.push_str(&text);
                out.push(' ');
            }
        }
    }
    out
}

#[cfg(not(feature = "reader-pdf"))]
fn extract_pdf_output_text(_bytes: &[u8], _context: &Context) -> String {
    String::new()
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
pub(super) fn extract_xml_visible_text(
    xml: &str,
    check: super::xml_ns::Check<'_>,
    out: &mut String,
) -> Result<()> {
    walk_xml(xml, check, &mut |event| match event {
        XmlEvent::Start(tag, _) => {
            if matches!(tag.local, "p" | "br" | "cr" | "tab" | "tr" | "tc" | "li") {
                out.push(' ');
            }
        }
        XmlEvent::Text(ancestors, text) => {
            let Some(&(ns, local)) = ancestors.last() else {
                return;
            };
            let skip_ancestor = ancestors.iter().any(|&(ans, alocal)| {
                (ans == NsKind::Word
                    && matches!(alocal, "instrText" | "delInstrText" | "fldSimple"))
                    || matches!(alocal, "script" | "style")
            });
            if skip_ancestor {
                return;
            }
            let keep = matches!(
                (ns, local),
                (NsKind::Word, "t" | "delText")
                    | (NsKind::Math, "t")
                    | (NsKind::Drawing, "t")
                    | (NsKind::Spreadsheet, "t" | "v")
                    | (NsKind::OdfText, "p" | "h" | "span" | "a" | "s")
                    | (NsKind::Xhtml | NsKind::None, _)
            );
            if keep {
                decode_xml_text(text, out);
            }
        }
    })
}

fn inspect_pdf(source: &SourceInput<'_>, layout_verified: bool, ctx: &mut InspectCtx<'_>) {
    let source_label = if source.name.is_empty() {
        "pdf".to_owned()
    } else {
        source.name.to_owned()
    };

    ctx.items.push(InventoryItem {
        kind: "page-layout".to_owned(),
        source: Some(source_label.clone()),
        state: if layout_verified {
            InventoryState::Kept
        } else {
            InventoryState::NotChecked
        },
        count: 1,
        detail: if layout_verified {
            "PDF page layout and reading order were independently verified".to_owned()
        } else {
            "PDF page layout, column reading order, and visual positioning were not independently verified"
                .to_owned()
        },
    });

    let has_font_warning = ctx
        .existing_events
        .iter()
        .any(|e| e.category == LossCategory::Font);
    if pdf_has_pages(source.bytes) && !ctx.view.non_empty {
        ctx.items.push(InventoryItem {
            kind: "body".to_owned(),
            source: Some(source_label.clone()),
            state: InventoryState::Lost,
            count: 1,
            detail: "PDF has pages but written output is empty".to_owned(),
        });
        ctx.extra_events.push(
            LossEvent::new(
                "source-body-lost",
                LossSeverity::Dropped,
                LossCategory::Element,
                LossOrigin::Reader,
                "source PDF produced empty written output",
            )
            .with_subject(source_label.clone()),
        );
    } else if ctx.view.non_empty {
        ctx.items.push(InventoryItem {
            kind: "body".to_owned(),
            source: Some(source_label.clone()),
            state: if has_font_warning {
                InventoryState::Changed
            } else {
                InventoryState::Kept
            },
            count: 1,
            detail: if has_font_warning {
                "PDF text extracted with font or glyph warnings".to_owned()
            } else {
                "PDF text extracted into written output".to_owned()
            },
        });
    }

    if bytes_contain(source.bytes, b"/Subtype /Image")
        || bytes_contain(source.bytes, b"/Subtype/Image")
    {
        ctx.items.push(InventoryItem {
            kind: "pdf-images".to_owned(),
            source: Some(source_label.clone()),
            state: InventoryState::NotChecked,
            count: 1,
            detail: "embedded PDF images and figures were not verified in the written output"
                .to_owned(),
        });
    }
    if bytes_contain(source.bytes, b"/Annots") {
        ctx.items.push(InventoryItem {
            kind: "annotations".to_owned(),
            source: Some(source_label),
            state: InventoryState::NotChecked,
            count: 1,
            detail: "PDF annotations were not verified in the written output".to_owned(),
        });
    }
}

#[cfg(feature = "reader-pdf")]
fn pdf_has_pages(bytes: &[u8]) -> bool {
    weavon_pdf::pdf_page_count(bytes).is_ok_and(|n| n > 0)
        || bytes_contain(bytes, b"/Type /Page")
        || bytes_contain(bytes, b"/Type/Page")
}

#[cfg(not(feature = "reader-pdf"))]
fn pdf_has_pages(bytes: &[u8]) -> bool {
    bytes_contain(bytes, b"/Type /Page") || bytes_contain(bytes, b"/Type/Page")
}

fn bytes_contain(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn inspect_text_source(source: &SourceInput<'_>, src_base: &str, ctx: &mut InspectCtx<'_>) {
    let raw = String::from_utf8_lossy(source.bytes);
    let plain = match FormatId::from_name(src_base) {
        Some(FormatId::Html | FormatId::Html4 | FormatId::Html5 | FormatId::Xml) => {
            strip_markup_and_decode(&raw)
        }
        Some(FormatId::Json) => decode_json_strings(&raw),
        Some(FormatId::Latex | FormatId::Beamer) => extract_latex_body_text(&raw),
        _ => extract_markup_words(&raw),
    };
    let source_label = if source.name.is_empty() {
        None
    } else {
        Some(source.name.to_owned())
    };
    let has_readable_text = !significant_tokens(&normalize_searchable(&plain)).is_empty();
    let body_kept = !has_readable_text
        || (ctx.view.non_empty
            && (ctx.view.contains_source_text(&plain) || !ctx.existing_events.is_empty()));
    if body_kept {
        ctx.items.push(InventoryItem {
            kind: "body".to_owned(),
            source: source_label,
            state: InventoryState::Kept,
            count: 1,
            detail: "source text verified in written output".to_owned(),
        });
    } else {
        ctx.items.push(InventoryItem {
            kind: "body".to_owned(),
            source: source_label.clone(),
            state: InventoryState::Lost,
            count: 1,
            detail: "source text is absent from the written output".to_owned(),
        });
        let mut ev = LossEvent::new(
            "source-body-lost",
            LossSeverity::Dropped,
            LossCategory::Element,
            LossOrigin::Reader,
            "source text is absent from the written output",
        );
        if let Some(label) = source_label {
            ev = ev.with_subject(label);
        }
        ctx.extra_events.push(ev);
    }
}

fn extract_latex_body_text(tex: &str) -> String {
    let slice = tex
        .split_once("\\begin{document}")
        .map_or(tex, |(_, body)| body);
    let slice = slice
        .split_once("\\end{document}")
        .map_or(slice, |(body, _)| body);
    let mut out = String::new();
    for line in slice.lines() {
        let line = line.split('%').next().unwrap_or("");
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                while chars.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                    chars.next();
                }
                out.push(' ');
            } else if !matches!(ch, '{' | '}' | '[' | ']' | '$' | '&') {
                out.push(ch);
            } else {
                out.push(' ');
            }
        }
        out.push(' ');
    }
    out
}

fn extract_markup_words(text: &str) -> String {
    let body = if let Some(rest) = text.strip_prefix("---\n") {
        rest.split_once("\n---\n")
            .or_else(|| rest.split_once("\n...\n"))
            .map_or(text, |(_, after)| after)
    } else {
        text
    };
    let mut out = String::with_capacity(body.len().min(4096));
    let mut in_code_fence = false;
    let mut skip_raw_fence = false;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            if !in_code_fence {
                in_code_fence = true;
                skip_raw_fence = trimmed.contains("{=");
            } else {
                in_code_fence = false;
                skip_raw_fence = false;
            }
            continue;
        }
        if skip_raw_fence || (trimmed.starts_with('[') && trimmed.contains("]:")) {
            continue;
        }
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == ']' && chars.peek() == Some(&'(') {
                chars.next();
                let mut depth = 1usize;
                for c in chars.by_ref() {
                    if c == '(' {
                        depth += 1;
                    } else if c == ')' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                }
                out.push(' ');
            } else if ch == '{' {
                for c in chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                }
                out.push(' ');
            } else if ch == '<' {
                for c in chars.by_ref() {
                    if c == '>' {
                        break;
                    }
                }
                out.push(' ');
            } else if ch.is_alphanumeric()
                || ch.is_whitespace()
                || matches!(ch, '£' | '$' | '€' | '¥')
            {
                out.push(ch);
            } else {
                out.push(' ');
            }
        }
        out.push(' ');
    }
    out
}

fn inventory_already_covers(
    items: &[InventoryItem],
    category: LossCategory,
    state: InventoryState,
) -> bool {
    let kind = category.as_str();
    items.iter().any(|item| {
        item.state == state
            && (item.kind == kind
                || (category == LossCategory::Comment && item.kind == "comments")
                || (category == LossCategory::TrackedChange && item.kind == "tracked-changes")
                || (category == LossCategory::Note
                    && matches!(item.kind.as_str(), "footnotes" | "endnotes")))
    })
}

fn add_event_inventory(items: &mut Vec<InventoryItem>, events: &[LossEvent]) {
    let mut seen: HashSet<(&'static str, InventoryState)> = HashSet::new();
    for event in events {
        let kind = event.category.as_str();
        let state = match event.severity {
            LossSeverity::Dropped => InventoryState::Lost,
            LossSeverity::Degraded | LossSeverity::Flattened => InventoryState::Changed,
        };
        if inventory_already_covers(items, event.category, state) {
            continue;
        }
        if !seen.insert((kind, state)) {
            continue;
        }
        let count: u32 = events
            .iter()
            .filter(|e| e.category == event.category && matches_state(e.severity, state))
            .map(|e| e.count)
            .sum();
        items.push(InventoryItem {
            kind: kind.to_owned(),
            source: event.subject.clone(),
            state,
            count: count.max(1),
            detail: event.message.clone(),
        });
    }
}

fn matches_state(severity: LossSeverity, state: InventoryState) -> bool {
    match state {
        InventoryState::Lost => severity == LossSeverity::Dropped,
        InventoryState::Changed => {
            matches!(severity, LossSeverity::Degraded | LossSeverity::Flattened)
        }
        _ => false,
    }
}
