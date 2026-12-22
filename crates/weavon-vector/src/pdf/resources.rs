//! The graphics states and tiling patterns that the PDF operators name.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::raster::FlattenBudget;
use crate::scene::{Item, PathSeg, Pattern, Scene, Transform};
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

/// A resource whose value is one dictionary that refers to no other object.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfDirectResource {
    /// Resource dictionary key name without leading slash (for example `"Sh1"`).
    pub name: String,
    /// The complete dictionary, with its `<<` and `>>`.
    pub dict: String,
}

/// A form or an image that a `/Xn Do` operator or another resource paints.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfXObject {
    /// Resource dictionary key name without leading slash (for example `"X1"`).
    pub name: String,
    /// The entries of the stream dictionary, without `/Resources`, `/SMask`,
    /// `/Filter` and `/Length`. Each entry starts with a space.
    pub entries: String,
    /// The stream data.
    pub data: PdfXObjectData,
    /// The index in [`PdfResources::xobjects`] of the image that the `/SMask`
    /// entry of this image names.
    pub soft_mask: Option<usize>,
}

/// The uncompressed stream data of a [`PdfXObject`].
#[derive(Clone, Debug, PartialEq)]
pub enum PdfXObjectData {
    /// The content stream of a form. It names the same resources as the
    /// stream that uses the form, so the form needs their `/Resources` entry.
    Form(String),
    /// The samples of an image.
    Image(Vec<u8>),
}

/// A graphics state that `/SMn gs` operators select, for example
/// `<< /Type /ExtGState /SMask << /Type /Mask /S /Luminosity /G 7 0 R >> >>`.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfSoftMask {
    /// Resource dictionary key name without leading slash (for example `"SM1"`).
    pub name: String,
    /// The value of `/S`, which is `"Luminosity"` or `"Alpha"`.
    pub subtype: &'static str,
    /// The index in [`PdfResources::xobjects`] of the form that `/G` names.
    pub group: usize,
}

/// The resources that the operators of [`emit_pdf_with_resources`](crate::emit_pdf_with_resources)
/// and [`emit_pdf_with_effects`](crate::emit_pdf_with_effects) name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfResources {
    /// Entries of `/Resources /ExtGState`.
    pub gstates: Vec<PdfExtGState>,
    /// Entries of `/Resources /Pattern`.
    pub patterns: Vec<PdfPattern>,
    /// Entries of `/Resources /Shading`, which `/Shn sh` operators paint.
    /// Only `emit_pdf_with_effects` adds them.
    pub shadings: Vec<PdfDirectResource>,
    /// More entries of `/Resources /Pattern`, which `/SPn SCN` operators use for
    /// strokes. Only `emit_pdf_with_effects` adds them.
    pub shading_patterns: Vec<PdfDirectResource>,
    /// Entries of `/Resources /XObject`. Only `emit_pdf_with_effects` adds them.
    pub xobjects: Vec<PdfXObject>,
    /// More entries of `/Resources /ExtGState`. Only `emit_pdf_with_effects` adds them.
    pub soft_masks: Vec<PdfSoftMask>,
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
    pub(super) effects: Option<EffectState>,
}

impl ResourceTable {
    pub(super) fn with_effects(scene: &Scene) -> Self {
        let [a, b, c, d, ..] = scene.view_box_transform().0;
        Self {
            effects: Some(EffectState {
                raster: FlattenBudget::default(),
                image_bytes: 0,
                scale: (a * d - b * c).abs().sqrt(),
            }),
            ..Self::default()
        }
    }
}

pub(super) struct EffectState {
    pub(super) raster: FlattenBudget,
    pub(super) image_bytes: usize,
    pub(super) scale: f64,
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
    pub(super) fn has_effects(&self) -> bool {
        self.table
            .as_ref()
            .is_some_and(|table| table.effects.is_some())
    }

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
        let cell = self.nested(|inner| {
            write_cm(inner, content);
            emit_items(inner, &pattern.items, content);
        })?;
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

    pub(super) fn nested(&mut self, write: impl FnOnce(&mut Content<'_, '_>)) -> Option<String> {
        let mut stream = String::new();
        let budget = self.end - self.out.len();
        let mut inner = Content::new(&mut stream, budget, self.text.take(), self.table.take());
        write(&mut inner);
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
        self.end -= budget - end + stream.len();
        Some(stream)
    }
}
