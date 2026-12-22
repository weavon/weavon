//! The graphics states and tiling patterns that the PDF operators name.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::raster::{Drawn, FlattenBudget};
use crate::scene::{Bounds, Item, PathSeg, Pattern, Scene, Transform, rect_bounds};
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
pub(super) struct ResourceTable<'a> {
    pub(super) resources: PdfResources,
    alphas: Vec<(u16, u16)>,
    /// The key of each entry of `resources.patterns`.
    pattern_keys: Vec<PatternKey>,
    pub(super) effects: Option<EffectState<'a>>,
}

impl<'a> ResourceTable<'a> {
    pub(super) fn with_effects(scene: &Scene, keep_going: &'a dyn Fn() -> bool) -> Self {
        let view = scene.view_box_transform();
        let [a, b, c, d, ..] = view.0;
        let scale = FILTER_SCALE * (a * d - b * c).abs().sqrt();
        let canvas = view.inverse().and_then(|scene_from_canvas| {
            rect_bounds([0.0, 0.0, scene.width, scene.height], scene_from_canvas)
        });
        let canvas = canvas.unwrap_or_default();
        let mut raster = FlattenBudget::until(keep_going);
        let pixels = Transform::scale(scale, scale);
        let drawn = Drawn {
            times: 0.0,
            in_stream: true,
        };
        raster.share_layers(&scene.items, pixels, canvas.map(|v| v * scale), drawn);
        Self {
            effects: Some(EffectState {
                raster,
                image_bytes: 0,
                scale,
                canvas,
            }),
            ..Self::default()
        }
    }
}

pub(super) struct EffectState<'a> {
    pub(super) raster: FlattenBudget<'a>,
    pub(super) image_bytes: usize,
    /// The pixels of a filter result for each unit of the scene.
    pub(super) scale: f64,
    /// The part of the scene, or of the pattern tile, that the stream shows.
    pub(super) canvas: Bounds,
}

/// Pixels for each unit of the stream in a filter result. A unit is 1/96 inch
/// at the natural size of an SVG image, so this is 300 pixels for each inch.
const FILTER_SCALE: f64 = 3.125;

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

    pub(super) fn is_stopped(&self) -> bool {
        let effects = self.table.as_ref().and_then(|table| table.effects.as_ref());
        effects.is_some_and(|state| state.raster.check_deadline().is_err())
    }

    /// Sets the part of the scene that filter results show, and returns the old one.
    fn replace_canvas(&mut self, canvas: Option<Bounds>) -> Option<Bounds> {
        let state = self.table.as_mut()?.effects.as_mut()?;
        Some(std::mem::replace(&mut state.canvas, canvas?))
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
        let tile = content
            .inverse()
            .and_then(|inverse| rect_bounds([x, y, w, h], inverse));
        let canvas = self.replace_canvas(tile);
        let cell = self.nested(|inner| {
            write_cm(inner, content);
            emit_items(inner, &pattern.items, content);
        });
        self.replace_canvas(canvas);
        let cell = cell?;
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
