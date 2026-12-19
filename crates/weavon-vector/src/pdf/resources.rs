//! The graphics states and tiling patterns that the PDF operators name.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::scene::{Item, Pattern, Transform};

use super::{
    Content, emit_items, is_valid_pdf_cm, scaled_pdf_num, write_cm, write_matrix, write_num,
    write_pt,
};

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

/// The tile content, the dictionary entries, and the content transform of
/// a tiling pattern. Uses with an equal key share one pattern.
type PatternKey = (Arc<[Item]>, String, Transform);

#[derive(Default)]
pub(super) struct ResourceTable {
    pub(super) resources: PdfResources,
    alphas: Vec<(u16, u16)>,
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
    /// paints `pattern` on a shape with `bounds`. `ctm` maps the user space
    /// of the shape to the default space of this stream. Returns `None` when
    /// the pattern paints nothing.
    pub(super) fn pattern(
        &mut self,
        pattern: &Pattern,
        ctm: Transform,
        bounds: Option<[f64; 4]>,
    ) -> Option<usize> {
        self.table.as_ref()?;
        let ([x, y, w, h], content) = pattern.place(bounds)?;
        let matrix = ctm.multiply(pattern.transform);
        if scaled_pdf_num(w) <= 0 || scaled_pdf_num(h) <= 0 || !is_valid_pdf_cm(matrix) {
            return None;
        }
        if !content.is_identity() && !is_valid_pdf_cm(content) {
            return None;
        }
        let mut entries = String::new();
        let mut dict = Content::new(&mut entries, usize::MAX, None, None);
        dict.push_str(" /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [");
        write_pt(&mut dict, x, y);
        dict.push(' ');
        write_pt(&mut dict, x + w, y + h);
        dict.push_str("] /XStep ");
        write_num(&mut dict, w);
        dict.push_str(" /YStep ");
        write_num(&mut dict, h);
        dict.push_str(" /Matrix [");
        write_matrix(&mut dict, matrix);
        dict.push(']');
        let key = (Arc::clone(&pattern.items), entries, content);
        if let Some(index) = self
            .table
            .as_ref()?
            .pattern_keys
            .iter()
            .position(|k| Arc::ptr_eq(&k.0, &key.0) && k.1 == key.1 && k.2 == key.2)
        {
            return Some(index + 1);
        }
        let mut cell = String::new();
        let budget = self.end - self.out.len();
        let mut inner = Content::new(&mut cell, budget, self.text.take(), self.table.take());
        if !content.is_identity() {
            write_cm(&mut inner, content);
        }
        emit_items(&mut inner, &pattern.items, content);
        let Content {
            exceeded,
            text,
            table,
            ..
        } = inner;
        (self.text, self.table) = (text, table);
        if exceeded {
            self.exceeded = true;
            return None;
        }
        self.end -= cell.len();
        let table = self.table.as_mut()?;
        let number = table.pattern_keys.len() + 1;
        table.resources.patterns.push(PdfPattern {
            name: weavon_ast::join_text!("P", number),
            entries: key.1.clone(),
            content: cell,
        });
        table.pattern_keys.push(key);
        Some(number)
    }
}
