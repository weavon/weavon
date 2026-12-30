//! Measures the header of a figure file.

mod eps;
mod jpeg;
mod png;
mod tiff;

pub use eps::EpsFont;

use crate::error::{Budget, InspectError, Limits};
use crate::geometry::POINTS_PER_INCH;
use crate::pdf_inspect::ColorModel;

/// The format of a figure file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageFormat {
    /// TIFF and BigTIFF.
    Tiff,
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// Encapsulated PostScript.
    Eps,
}

/// What a figure file has.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageFacts {
    /// The format, from the first bytes of the file.
    pub format: ImageFormat,
    /// The size of the file.
    pub byte_len: u64,
    /// The pages of a TIFF file, without its thumbnails. Each other format has one item.
    pub pages: Vec<ImagePage>,
    /// The images that the file holds. It counts the pages of a TIFF file, the frames of an
    /// animated PNG and the pictures of a multi-picture JPEG.
    pub image_count: usize,
    /// The program that made the file.
    pub software: Option<String>,
    /// The fonts that an EPS file uses, or `None` when it selects a font by a name that this
    /// crate cannot tell. A raster image has no font.
    pub fonts: Option<Vec<EpsFont>>,
}

/// One page of a figure file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImagePage {
    /// The width and height in pixels. An EPS file has none.
    pub pixels: Option<(u32, u32)>,
    /// The horizontal and vertical resolution in dots per inch, when the file states it.
    pub dpi: Option<(f64, f64)>,
    /// The printed width and height in points, from the resolution or from `%%BoundingBox`.
    pub print_size: Option<(f64, f64)>,
    /// Bits in each color channel, when all channels have the same count.
    pub bits: Option<u32>,
    /// The color spaces, or `None` when the file uses one that this crate cannot tell.
    pub colors: Option<Vec<ColorModel>>,
    /// The compression, for example `none`, `lzw`, `zip`, `jpeg`, `packbits` or `ccitt`.
    pub compression: Option<String>,
    /// Whether the page has an alpha channel, or a color that is transparent.
    pub has_alpha: bool,
    /// Whether the page keeps the layers of an image editor.
    pub has_layers: bool,
}

impl ImagePage {
    fn raster(pixels: (u32, u32), dpi: Option<(f64, f64)>) -> Result<Self, InspectError> {
        let (width, height) = pixels;
        if width == 0 || height == 0 {
            return Err(InspectError::Damaged("the image has no pixels"));
        }
        let dpi = dpi.filter(|(x, y)| *x > 0.0 && *y > 0.0 && x.is_finite() && y.is_finite());
        Ok(Self {
            pixels: Some(pixels),
            dpi,
            print_size: dpi
                .map(|(x, y)| {
                    (
                        f64::from(width) * POINTS_PER_INCH / x,
                        f64::from(height) * POINTS_PER_INCH / y,
                    )
                })
                .filter(|(x, y)| x.is_finite() && y.is_finite()),
            ..Self::default()
        })
    }
}

/// Measures a TIFF, a PNG, a JPEG or an EPS file.
///
/// # Errors
///
/// Returns [`InspectError`] when the bytes have none of these formats, when the header is
/// damaged, or when it is over a limit.
pub fn inspect_image(bytes: &[u8], limits: Limits) -> Result<ImageFacts, InspectError> {
    inspect_with_budget(bytes, &Budget::new(limits))
}

pub(crate) fn inspect_with_budget(
    bytes: &[u8],
    budget: &Budget,
) -> Result<ImageFacts, InspectError> {
    let mut facts = if let Some(raster) = inspect_raster_inner(bytes, budget)? {
        raster
    } else {
        eps::inspect(bytes, budget)?
    };
    facts.byte_len = bytes.len() as u64;
    Ok(facts)
}

pub(crate) fn inspect_raster_with_budget(
    bytes: &[u8],
    budget: &Budget,
) -> Result<ImageFacts, InspectError> {
    let mut facts = inspect_raster_inner(bytes, budget)?.ok_or(InspectError::UnknownFormat)?;
    facts.byte_len = bytes.len() as u64;
    Ok(facts)
}

fn inspect_raster_inner(bytes: &[u8], budget: &Budget) -> Result<Option<ImageFacts>, InspectError> {
    if tiff::is_tiff(bytes) {
        tiff::inspect(bytes, budget).map(Some)
    } else if bytes.starts_with(png::SIGNATURE) {
        png::inspect(bytes, budget).map(Some)
    } else if bytes.starts_with(jpeg::SIGNATURE) {
        jpeg::inspect(bytes, budget).map(Some)
    } else {
        Ok(None)
    }
}

pub(crate) fn sniff_image_format(bytes: &[u8]) -> Option<&'static str> {
    if tiff::is_tiff(bytes) {
        Some("tiff")
    } else if bytes.starts_with(png::SIGNATURE) {
        Some("png")
    } else if bytes.starts_with(jpeg::SIGNATURE) {
        Some("jpeg")
    } else if bytes.starts_with(b"\xc5\xd0\xd3\xc6")
        || (bytes.starts_with(b"%!PS-Adobe-")
            && bytes
                .split(|b| matches!(*b, b'\r' | b'\n'))
                .next()
                .is_some_and(|line| line.windows(5).any(|w| w == b"EPSF-")))
    {
        Some("eps")
    } else {
        None
    }
}

/// The text of a header field up to its first zero byte, with a bound on its length.
fn header_text(bytes: &[u8]) -> Option<String> {
    let text = bytes.get(..256).unwrap_or(bytes);
    let text = text.split(|byte| *byte == 0).next()?;
    let text = String::from_utf8_lossy(text).trim().to_owned();
    (!text.is_empty()).then_some(text)
}
