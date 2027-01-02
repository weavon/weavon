//! Pure-Rust vector graphics IR, SVG subset parser, PDF vector emitter,
//! signed-area anti-aliased rasterizer, PNG encoder, and barcode encoders for Weavon.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod barcode;
mod decode;
pub mod font_bridge;
pub mod pdf;
pub mod png;
pub mod raster;
pub mod scene;
mod stroke_font;
pub mod svg;
mod svg_path;
#[cfg(test)]
mod tests;

use std::fmt;

pub use decode::{JpegSamples, decode_jpeg};
pub use font_bridge::FontOutliner;
pub use pdf::{
    MAX_PDF_OPS_BYTES, PdfDirectResource, PdfExtGState, PdfPattern, PdfResources, PdfSoftMask,
    PdfTextEmitter, PdfXObject, PdfXObjectData, emit_pdf, emit_pdf_with_effects,
    emit_pdf_with_resources,
};
pub use png::encode_png;
pub use raster::{GlyphOutliner, Rgba8, render};
pub use scene::{
    ClipPath, Color, CompositeOperator, Fill, FillRule, Filter, FilterEffect, FilterInput,
    FilterPrimitive, GradientStop, GradientUnits, Group, Item, LineCap, LineJoin, LinearGradient,
    Mask, MaskKind, Paint, PathSeg, Pattern, RadialGradient, Scene, SpreadMethod, Stroke,
    TextAnchor, TextChunk, TextItem, TextSpan, Transform, sample_gradient_stops,
};
pub use svg::{parse_svg, parse_svg_with_effects};

/// Resource limits enforced on untrusted SVG input and raster outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SvgLimits {
    /// Maximum accepted SVG input byte length (default: 16 MiB).
    pub max_bytes: usize,
    /// Maximum total DOM elements allowed in an SVG document (default: 50,000).
    pub max_elements: usize,
    /// Maximum element and `<use>` nesting depth (default: 64).
    pub max_depth: usize,
    /// Maximum total path segments across the entire scene (default: 200,000).
    pub max_path_segments: usize,
    /// Maximum `<use>` element expansions allowed (default: 1,024).
    pub max_use_expansions: usize,
    /// Maximum output pixel width or height for rasterization (default: 4,096).
    pub max_raster_dim: u32,
}

impl Default for SvgLimits {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024 * 1024,
            max_elements: 50_000,
            max_depth: 64,
            max_path_segments: 200_000,
            max_use_expansions: 1_024,
            max_raster_dim: 4_096,
        }
    }
}

/// Non-fatal record of an SVG feature encountered during parsing that is not
/// rendered by this subset engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedFeature {
    /// Feature name (for example `"filter"`, `"mask"`, `"foreignObject"`,
    /// `"image"`, or `"@font-face"`).
    pub feature: String,
    /// Human-readable description or source detail.
    pub detail: String,
}

/// Returns the warning for the features of the image `source` that the
/// rasterizer skipped, or `None` when it drew them all.
pub fn skipped_features_warning(
    source: &str,
    unsupported: &[UnsupportedFeature],
) -> Option<weavon_core::Diagnostic> {
    let mut features: Vec<&str> = Vec::new();
    for unsupported in unsupported {
        if !features.contains(&unsupported.feature.as_str()) {
            features.push(&unsupported.feature);
        }
    }
    (!features.is_empty()).then(|| {
        weavon_core::Diagnostic::warning(
            "W_SVG_FEATURE_UNSUPPORTED",
            weavon_ast::join_text!(
                "SVG '",
                source,
                "' uses unsupported feature(s) skipped during rasterization: ",
                features.join(", ")
            ),
        )
    })
}

/// Errors returned by SVG parsing, rasterization, or PNG encoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VectorError {
    /// Input bytes were not valid UTF-8.
    InvalidUtf8,
    /// Input was not a valid SVG document.
    InvalidSvg(String),
    /// A configured [`SvgLimits`] ceiling was exceeded.
    LimitExceeded(&'static str),
    /// A cyclic `<use>` reference was detected.
    UseCycle(String),
    /// Caller supplied an invalid parameter (such as non-positive scale or dimensions).
    InvalidParameter(&'static str),
    /// PNG or zlib encoding failed.
    Encoding(&'static str),
}

impl fmt::Display for VectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VectorError::InvalidUtf8 => f.write_str("SVG input is not valid UTF-8"),
            VectorError::InvalidSvg(msg) => write!(f, "invalid SVG: {msg}"),
            VectorError::LimitExceeded(limit) => write!(f, "SVG resource limit exceeded: {limit}"),
            VectorError::UseCycle(id) => write!(f, "cyclic <use> reference to #{id}"),
            VectorError::InvalidParameter(msg) => write!(f, "invalid vector parameter: {msg}"),
            VectorError::Encoding(msg) => write!(f, "vector encoding error: {msg}"),
        }
    }
}

impl std::error::Error for VectorError {}

/// Compact 8-byte boxed error for internal vector parser/rasterizer functions.
#[derive(Debug)]
pub(crate) struct BoxVecErr(pub(crate) Box<VectorError>);

pub(crate) type VecResult<T> = Result<T, BoxVecErr>;

#[cold]
#[inline(never)]
pub(crate) fn limit_err(limit: &'static str) -> BoxVecErr {
    BoxVecErr(Box::new(VectorError::LimitExceeded(limit)))
}

impl From<VectorError> for BoxVecErr {
    #[cold]
    #[inline(never)]
    fn from(err: VectorError) -> Self {
        Self(Box::new(err))
    }
}

impl From<BoxVecErr> for VectorError {
    #[cold]
    #[inline(never)]
    fn from(err: BoxVecErr) -> Self {
        *err.0
    }
}

/// Parses an SVG byte slice, rasterizes it at `scale` using the built-in
/// fallback stroke font for text, and encodes the result as PNG bytes.
///
/// Returns `(png_bytes, width, height, unsupported_features)`.
///
/// # Errors
///
/// Propagates any [`VectorError`] from [`parse_svg_with_effects`], [`render`],
/// or [`encode_png`].
pub fn svg_to_png(
    svg_bytes: &[u8],
    scale: f64,
    limits: &SvgLimits,
) -> Result<(Vec<u8>, u32, u32, Vec<UnsupportedFeature>), VectorError> {
    svg_to_png_with_outliner(svg_bytes, scale, limits, None)
}

/// Parses an SVG byte slice, rasterizes it at `scale` using an optional
/// [`GlyphOutliner`] for text, and encodes the result as PNG bytes.
///
/// Returns `(png_bytes, width, height, unsupported_features)`.
///
/// # Errors
///
/// Propagates any [`VectorError`] from [`parse_svg_with_effects`], [`render`],
/// or [`encode_png`].
pub fn svg_to_png_with_outliner(
    svg_bytes: &[u8],
    scale: f64,
    limits: &SvgLimits,
    outliner: Option<&dyn GlyphOutliner>,
) -> Result<(Vec<u8>, u32, u32, Vec<UnsupportedFeature>), VectorError> {
    let (scene, unsupported) = parse_svg_with_effects(svg_bytes, limits)?;
    let rgba = render(&scene, scale, limits, outliner)?;
    let png = encode_png(&rgba)?;
    Ok((png, rgba.width, rgba.height, unsupported))
}
