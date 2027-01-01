//! Pure-Rust TrueType/OpenType font parsing, subsetting, bidi, line breaking,
//! and minimal Arabic shaping for Weavon's embedded PDF engine and SVG renderer.
//!
//! The main types:
//!
//! - [`Face`] parses a font that borrows its bytes, and [`FaceData`] owns
//!   them.
//! - [`Collection`] lists the faces of a font collection (`.ttc`, `.otc`)
//!   and selects a face by [`FaceStyle`].
//! - [`Face::math`], [`Face::variations`], [`Face::color_glyph`],
//!   [`Face::glyph_bitmap`] and [`Face::embedding_rights`] read the optional
//!   tables of a font.
//! - [`subset`] writes a compact TrueType or CID-keyed CFF subset with the
//!   PDF `/ToUnicode` CMap and `/W` widths.
//! - [`reorder_bidi`], [`line_break_opportunities`] and [`shape`] prepare
//!   text for layout.
//! - The feature `shaper-harfrust` adds `shape_harfrust`, which applies all
//!   lookups of `GSUB` and `GPOS` for all scripts.
//!
//! All parsing checks its bounds. Damaged fonts give errors, never panics.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[macro_use(cold, text_id)]
extern crate weavon_data;

mod bidi;
mod bitmap;
mod cff;
mod cold_text;
mod collection;
mod color;
mod embedding;
mod emoji;
mod error;
mod face;
mod facedata;
mod fallback;
mod grapheme;
mod line_break;
mod math;
mod nfc;
mod otl;
mod properties;
mod reader;
mod runs;
mod script;
mod shape;
#[cfg(feature = "shaper-harfrust")]
mod shape_harfrust;
mod subset;
mod text;
mod variations;

pub use bitmap::GlyphBitmap;
pub use collection::{Collection, FaceStyle};
pub use color::{
    Affine, Color, ColorGlyph, ColorLine, ColorPalettes, ColorStop, CompositeMode, Extend, Fill,
    PaintOp, Point,
};
pub use embedding::{EmbeddingMethod, EmbeddingPermission, EmbeddingRights};
pub use error::{FontError, FontLimits};
pub use face::{
    CidSystemInfo, CoverageSummary, Face, GlyphId, OutlineFormat, PathSink, Rect, VMetrics,
    cubic_controls,
};
pub use facedata::FaceData;
pub use fallback::{
    FallbackChain, FallbackEntry, FallbackTier, ScriptId, grapheme_clusters, is_cluster_visible,
    picture_form, prefers_picture,
};
pub use math::{
    MathAssembly, MathConstants, MathConstruction, MathCorner, MathKern, MathPart, MathStretch,
    MathTable, MathVariant,
};
pub use nfc::normalize_nfc;
pub use shape::{
    FontStack, PlacedGlyph, PlacedRun, ShapedGlyph, ShapedRun, mirror_bidi_char, shape,
    shape_placed,
};
#[cfg(feature = "shaper-harfrust")]
pub use shape_harfrust::{
    FontFeature, PositionedGlyph, PositionedRun, ShapeOptions, shape_harfrust,
};
pub use subset::{
    GidMap, GlyphSet, SubsetFont, SubsetFormat, subset, to_unicode_cmap, to_unicode_cmap_of_bytes,
};
pub use text::{
    BidiRun, BreakOpportunity, Direction, LineBreakStrictness, WordBreak, is_indivisible_pair,
    is_no_line_end, is_no_line_start, line_break_opportunities, line_break_opportunities_with,
    needs_complex_shaper, paragraph_direction, reorder_bidi,
};
pub use variations::{
    NamedInstance, NormalizedCoordinate, VariationAxis, VariationSetting, Variations,
};

#[cfg(test)]
mod tests;
