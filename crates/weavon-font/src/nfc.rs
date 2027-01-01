//! Unicode NFC canonical composition backed by `weavon_core::shared::nfc`.

use std::borrow::Cow;
use std::ops::Range;

use weavon_ast::SortColdFn as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{
    canonical_decomposition, combining_class, compose_pair, is_nfc_quick, nfc,
};

/// Normalizes `text` into NFC canonical composition form.
///
/// Returns `Cow::Borrowed` without allocating when `text` is already in NFC.
pub fn normalize_nfc(text: &str) -> Cow<'_, str> {
    nfc(text)
}

/// Attaches byte spans of marks composed into `cluster[0]` onto touching
/// surviving spans in `cluster` so the emitted ranges cover the whole source
/// cluster without dropping composed marks or overlapping sibling ranges.
fn flush_composed_spans(cluster: &mut [(Range<usize>, char)], pending: &mut Vec<Range<usize>>) {
    if pending.is_empty() || cluster.is_empty() {
        pending.clear();
        return;
    }
    pending.sort_cold_fn(|a, b| (a.start, a.end).cmp(&(b.start, b.end)));
    pending.dedup_by(|next, last| {
        let touches = next.start <= last.end;
        if touches {
            last.end = last.end.max(next.end);
        }
        touches
    });
    for span in pending.drain(..) {
        if cluster
            .iter()
            .any(|(r, _)| r.start <= span.start && span.end <= r.end)
        {
            continue;
        }
        let touched = cluster
            .iter()
            .position(|(r, _)| r.start <= span.end && span.start <= r.end);
        if let Some((target, _)) = cluster.get_mut(touched.unwrap_or(0)) {
            target.start = target.start.min(span.start);
            target.end = target.end.max(span.end);
        }
    }
}

/// Returns NFC-composed characters together with their byte ranges in `text`.
pub(crate) fn nfc_clusters(text: &str) -> Vec<(Range<usize>, char)> {
    let raw: Vec<(Range<usize>, char)> = text
        .char_indices()
        .map(|(i, c)| (i..i + c.len_utf8(), c))
        .collect();
    if is_nfc_quick(text) {
        return raw;
    }
    let mut expanded: Vec<(Range<usize>, char, u8)> = Vec::with_capacity(raw.len());
    for (span, ch) in raw {
        if let Some(parts) = canonical_decomposition(ch) {
            for &part in parts {
                expanded.push((span.clone(), part, combining_class(part)));
            }
        } else {
            expanded.push((span, ch, combining_class(ch)));
        }
    }
    for marks in expanded.chunk_by_mut(|a, b| a.2 > 0 && b.2 > 0) {
        if !marks.is_sorted_by_key(|m| m.2) {
            marks.sort_cold_fn(|a, b| a.2.cmp(&b.2));
        }
    }
    let mut out: Vec<(Range<usize>, char)> = Vec::with_capacity(expanded.len());
    let mut pending: Vec<Range<usize>> = Vec::new();
    let mut starter_idx: Option<usize> = None;
    let mut last_ccc: u8 = 0;
    for (span, ch, ccc) in expanded {
        if let Some(si) = starter_idx
            && (last_ccc < ccc || last_ccc == 0)
            && let Some(composed) = compose_pair(out.at(si).1, ch)
        {
            out[si].1 = composed;
            pending.push(span);
            continue;
        }
        if ccc == 0 {
            if let Some(si) = starter_idx {
                flush_composed_spans(out.at_mut(si..), &mut pending);
            }
            starter_idx = Some(out.len());
            last_ccc = 0;
        } else {
            last_ccc = ccc;
        }
        out.push((span, ch));
    }
    if let Some(si) = starter_idx {
        flush_composed_spans(out.at_mut(si..), &mut pending);
    }
    out
}
