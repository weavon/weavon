//! Hot JSON encoding, one-pass decoding, canonical validation, and Haskell formatting.

use std::io;

#[doc(hidden)]
pub mod decimal;
#[doc(hidden)]
pub mod encode;
#[doc(hidden)]
pub mod fast;
#[doc(hidden)]
pub mod haskell;
#[doc(hidden)]
pub mod swar;
#[doc(hidden)]
pub mod unescape;
#[doc(hidden)]
pub mod validate;

pub use haskell::{show_char, show_double, show_string};
pub use validate::{is_canonical_pandoc_json, rewrite_canonical_pandoc_json};

use crate::{Block, Pandoc};

/// Returns `true` for a `pandoc-api-version` that the reader accepts: 1.23 and 1.24.
#[doc(hidden)]
pub fn reads_api_version(version: &[i64]) -> bool {
    matches!(version, [1, 23 | 24, ..])
}

/// A type that the JSON writer can write: each type of the document model,
/// and a `Vec`, a slice or an [`OrderedMap`](crate::OrderedMap) of them.
pub trait ToJson: encode::Encode {}

impl<T: encode::Encode + ?Sized> ToJson for T {}

/// Estimates the serialized JSON byte size of one top-level block cheaply so
/// sparse documents (such as many `HorizontalRule` blocks) do not over-allocate
/// while rich documents avoid repeated buffer doublings.
fn estimate_block_bytes(block: &Block) -> usize {
    match block {
        Block::HorizontalRule => 24,
        Block::Plain(inlines) | Block::Para(inlines) => {
            24usize.saturating_add(inlines.len().saturating_mul(24))
        }
        Block::Header(b) => 48usize.saturating_add(b.2.len().saturating_mul(24)),
        Block::CodeBlock(b) => 48usize.saturating_add(b.1.len()),
        Block::RawBlock(b) => 48usize
            .saturating_add(b.0.0.len())
            .saturating_add(b.1.len()),
        Block::BulletList(items) => 32usize.saturating_add(items.len().saturating_mul(64)),
        Block::OrderedList(b) => 64usize.saturating_add(b.1.len().saturating_mul(64)),
        Block::BlockQuote(bs) => 32usize.saturating_add(bs.len().saturating_mul(64)),
        Block::Div(b) => 48usize.saturating_add(b.1.len().saturating_mul(64)),
        Block::Figure(b) => 96usize.saturating_add(b.2.len().saturating_mul(64)),
        Block::DefinitionList(items) => 32usize.saturating_add(items.len().saturating_mul(128)),
        Block::LineBlock(lines) => 32usize.saturating_add(lines.len().saturating_mul(64)),
        Block::Table(t) => {
            let rows = t
                .head
                .rows
                .len()
                .saturating_add(
                    t.bodies
                        .iter()
                        .map(|b| b.head.len().saturating_add(b.body.len()))
                        .sum::<usize>(),
                )
                .saturating_add(t.foot.rows.len());
            128usize.saturating_add(
                rows.saturating_mul(t.col_specs.len().max(1))
                    .saturating_mul(48),
            )
        }
    }
}

/// Estimates initial output buffer capacity for `doc` in O(1) time by sampling
/// up to 32 evenly spaced top-level blocks.
fn estimate_doc_capacity(doc: &Pandoc) -> usize {
    let n = doc.blocks.len();
    let base = 64usize.saturating_add(doc.meta.0.len().saturating_mul(64));
    if n == 0 {
        return base;
    }
    const SAMPLES: usize = 32;
    let body_est = if n <= SAMPLES {
        doc.blocks
            .iter()
            .map(estimate_block_bytes)
            .fold(0usize, usize::saturating_add)
    } else {
        let mut sum = 0usize;
        for s in 0..SAMPLES {
            let idx = s.saturating_mul(n) / SAMPLES;
            sum = sum.saturating_add(estimate_block_bytes(&doc.blocks[idx]));
        }
        let avg = (sum / SAMPLES).clamp(24, 512);
        n.saturating_mul(avg)
    };
    base.saturating_add(body_est)
        .min(n.saturating_mul(512).saturating_add(base))
}

/// Writes a document as JSON, with the same bytes as `pandoc -t json` and no final newline.
pub fn to_json(doc: &Pandoc) -> String {
    let mut out = Vec::with_capacity(estimate_doc_capacity(doc));
    encode::Encode::encode(doc, &mut out);
    String::from_utf8(out).unwrap_or_default()
}

/// Writes a document as Pandoc 1.22.2.1 JSON, downgrading every `Block::Figure`
/// across the entire document tree.
pub fn to_json_v1_22(doc: &Pandoc) -> String {
    let mut out = Vec::with_capacity(estimate_doc_capacity(doc));
    encode::encode_pandoc_v1_22(doc, &mut out);
    String::from_utf8(out).unwrap_or_default()
}

/// Writes a part of a document as JSON, for example one block for a filter.
pub fn value_to_json<T: ToJson + ?Sized>(value: &T) -> String {
    let mut out = Vec::new();
    value.encode(&mut out);
    String::from_utf8(out).unwrap_or_default()
}

/// Writes a document as JSON to `writer`.
pub fn write_json<W: io::Write>(doc: &Pandoc, mut writer: W) -> io::Result<()> {
    to_json_writer(doc, &mut writer)
}

/// Writes a document as JSON to `writer`, with the bytes of [`to_json`].
///
/// The encoder writes pieces of about 64 KiB, so the JSON text of a large
/// document is never in memory as a whole. Give a buffered writer only when
/// `writer` is slow for small writes; the pieces are already large.
pub fn to_json_writer<W: io::Write + ?Sized>(doc: &Pandoc, writer: &mut W) -> io::Result<()> {
    encode::encode_pandoc_to(doc, writer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Meta;

    #[test]
    fn sparse_horizontal_rules_do_not_overallocate_capacity() {
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::HorizontalRule; 100_000],
        };
        let out = to_json(&doc);
        assert!(
            out.capacity() <= out.len().saturating_mul(2),
            "sparse JSON retained {} bytes of capacity for {} bytes of output",
            out.capacity(),
            out.len()
        );
    }
}
