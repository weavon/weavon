//! The graphics states and tiling patterns that the PDF operators name.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::scene::{Item, PathSeg, Pattern, Transform};
use crate::svg_path::path_bounds;

use super::{Content, emit_items, is_valid_pdf_cm, scaled_pdf_num, write_cm, write_nums};

/// A PDF graphics-state resource entry referenced by `/GSn gs` operators
/// emitted by [`emit_pdf_with_resources`](crate::emit_pdf_with_resources).
#[derive(Clone, Debug, PartialEq)]
pub struct PdfExtGState {
    /// Resource dictionary key name without leading slash (for example `"GS1"`).
    pub name: String,
    /// Non-stroking (fill) alpha in `[0.0, 1.0]` (`/ca`).
    pub fill_alpha: f32,
    /// Stroking alpha in `[0.0, 1.0]` (`/CA`).
    pub stroke_alpha: f32,
}

/// A colored tiling pattern referenced by `/Pn scn` and `/Pn SCN` operators
/// emitted by [`emit_pdf_with_resources`](crate::emit_pdf_with_resources).
#[derive(Clone, Debug, PartialEq)]
pub struct PdfPattern {
    /// Resource dictionary key name without leading slash (for example `"P1"`).
    pub name: String,
    /// The entries of the pattern stream dictionary, without `/Resources`
    /// and `/Length`. Each entry starts with a space.
    pub entries: String,
    /// The content stream of one pattern cell. It names the same resources
    /// as the stream that uses the pattern.
    pub content: String,
}

/// The resources that the operators of [`emit_pdf_with_resources`](crate::emit_pdf_with_resources) name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfResources {
    /// Entries of `/Resources /ExtGState`.
    pub gstates: Vec<PdfExtGState>,
    /// Entries of `/Resources /Pattern`.
    pub patterns: Vec<PdfPattern>,
}

/// The tile content and the content transform of a tiling pattern. Uses with
/// an equal key and equal [`PdfPattern::entries`] share one pattern.
type PatternKey = (Arc<[Item]>, Transform);

#[derive(Default)]
pub(super) struct ResourceTable {
    pub(super) resources: PdfResources,
    alphas: Vec<(u16, u16)>,
    /// The key of each entry of `resources.patterns`.
    pattern_keys: Vec<PatternKey>,
}

pub(super) fn quantize_alpha(alpha: f32) -> u16 {
    let clamped = if alpha.is_finite() {
        alpha.clamp(0.0, 1.0)
    } else {
        1.0
    };
    (clamped * 10_000.0).round() as u16
}

impl Content<'_, '_> {
    /// Selects a graphics state with these alphas, unless both are opaque.
    pub(super) fn alpha(&mut self, fill: f32, stroke: f32) {
        let (fill, stroke) = (quantize_alpha(fill), quantize_alpha(stroke));
        if fill < 10_000 || stroke < 10_000 {
            self.quantized_alpha(fill, stroke);
        }
    }

    pub(super) fn quantized_alpha(&mut self, fill: u16, stroke: u16) {
        let Some(table) = self.table.as_mut() else {
            return;
        };
        let index = table.alphas.iter().position(|&k| k == (fill, stroke));
        let index = index.unwrap_or_else(|| {
            let index = table.alphas.len();
            table.alphas.push((fill, stroke));
            table.resources.gstates.push(PdfExtGState {
                name: weavon_ast::join_text!("GS", index + 1),
                fill_alpha: f32::from(fill) / 10_000.0,
                stroke_alpha: f32::from(stroke) / 10_000.0,
            });
            index
        });
        let _ = writeln!(self, "/GS{} gs", index + 1);
    }

    /// Returns the number `n` of the resource `/Pn`, a tiling pattern that
    /// paints `pattern` on the shape `segs`. `ctm` maps the user space
    /// of the shape to the default space of this stream. Returns `None` when
    /// the pattern paints nothing.
    pub(super) fn pattern(
        &mut self,
        pattern: &Pattern,
        ctm: Transform,
        segs: &[PathSeg],
    ) -> Option<usize> {
        self.table.as_ref()?;
        let ([x, y, w, h], content) = pattern.place(path_bounds(segs))?;
        let matrix = ctm.multiply(pattern.transform);
        if scaled_pdf_num(w) <= 0
            || scaled_pdf_num(h) <= 0
            || !is_valid_pdf_cm(matrix)
            || !is_valid_pdf_cm(content)
        {
            return None;
        }
        let mut entries = String::new();
        let mut dict = Content::new(&mut entries, usize::MAX, None, None);
        dict.push_str(" /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [");
        write_nums(&mut dict, &[x, y, x + w, y + h], "] /XStep ");
        write_nums(&mut dict, &[w], " /YStep ");
        write_nums(&mut dict, &[h], " /Matrix [");
        write_nums(&mut dict, &matrix.0, "]");
        let table = self.table.as_ref()?;
        let mut known = table.pattern_keys.iter().zip(&table.resources.patterns);
        if let Some(index) = known.position(|((items, transform), known)| {
            Arc::ptr_eq(items, &pattern.items) && *transform == content && known.entries == entries
        }) {
            return Some(index + 1);
        }
        let mut cell = String::new();
        let budget = self.end - self.out.len();
        let mut inner = Content::new(&mut cell, budget, self.text.take(), self.table.take());
        write_cm(&mut inner, content);
        emit_items(&mut inner, &pattern.items, content);
        let Content {
            exceeded,
            text,
            table,
            end,
            ..
        } = inner;
        (self.text, self.table) = (text, table);
        if exceeded {
            self.exceeded = true;
            return None;
        }
        let nested = budget - end;
        self.end -= nested + cell.len();
        let table = self.table.as_mut()?;
        let number = table.pattern_keys.len() + 1;
        table.resources.patterns.push(PdfPattern {
            name: weavon_ast::join_text!("P", number),
            entries,
            content: cell,
        });
        table
            .pattern_keys
            .push((Arc::clone(&pattern.items), content));
        Some(number)
    }
}
