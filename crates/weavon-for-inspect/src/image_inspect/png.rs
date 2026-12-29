//! PNG chunks before and after the pixels.

use super::tiff::Directory;
use super::{ImageFacts, ImageFormat, ImagePage, header_text};
use crate::error::{Budget, InspectError};
use crate::pdf_inspect::ColorModel;

pub(super) const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const METERS_PER_INCH: f64 = 0.0254;

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*bytes))
}

pub(super) fn inspect(bytes: &[u8], budget: &Budget) -> Result<ImageFacts, InspectError> {
    let mut rest = bytes.get(SIGNATURE.len()..).unwrap_or_default();
    let mut header = None;
    let mut dpi = None;
    let mut exif_dpi = None;
    let mut software = None;
    let mut has_transparent_color = false;
    let mut frames = None;
    let mut has_frame_before_pixels = false;
    let mut has_pixels = false;
    loop {
        budget.item()?;
        let len = number(rest, 0)
            .and_then(|len| usize::try_from(len).ok())
            .ok_or(InspectError::Damaged("the PNG file has no end"))?;
        let kind = rest.get(4..8).unwrap_or_default();
        let data = rest
            .get(8..)
            .and_then(|rest| rest.get(..len))
            .ok_or(InspectError::Damaged("a PNG chunk is outside the file"))?;
        let damaged = InspectError::Damaged("a PNG chunk");
        let end = len.checked_add(8).ok_or(damaged)?;
        let crc = number(rest, end).ok_or(damaged)?;
        if crate::crc32(rest.get(4..end).ok_or(damaged)?) != crc
            || (header.is_none() && kind != b"IHDR")
        {
            return Err(damaged);
        }
        match kind {
            b"IHDR" if header.is_none() && len == 13 => header = Some(data),
            b"IHDR" => return Err(damaged),
            b"pHYs" if data.get(8) == Some(&1) => {
                let axis = |at| number(data, at).map(|dots| f64::from(dots) * METERS_PER_INCH);
                dpi = axis(0).zip(axis(4));
            }
            b"eXIf" => exif_dpi = Directory::embedded(data, budget)?.and_then(|exif| exif.dpi()),
            b"tEXt" => {
                if let Some(text) = data.strip_prefix(b"Software\0") {
                    software = header_text(text);
                }
            }
            b"tRNS" => has_transparent_color = true,
            b"acTL" => {
                frames = number(data, 0).and_then(|count| usize::try_from(count).ok());
            }
            b"fcTL" => has_frame_before_pixels |= !has_pixels,
            b"IDAT" => has_pixels |= !data.is_empty(),
            b"IEND" if has_pixels && len == 0 => break,
            b"IEND" => return Err(damaged),
            _ => {}
        }
        rest = rest.get(len.saturating_add(12)..).unwrap_or_default();
    }
    let header = header.ok_or(InspectError::Damaged("the PNG file has no IHDR chunk"))?;
    let (Some(width), Some(height), Some([bits, color, ..])) =
        (number(header, 0), number(header, 4), header.get(8..))
    else {
        return Err(InspectError::Damaged("the IHDR chunk is too short"));
    };
    let valid_bits = match color {
        0 => matches!(bits, 1 | 2 | 4 | 8 | 16),
        3 => matches!(bits, 1 | 2 | 4 | 8),
        _ => matches!(bits, 8 | 16),
    };
    if !valid_bits
        || !matches!(header.get(10..), Some([0, 0, 0 | 1]))
        || width > i32::MAX as u32
        || height > i32::MAX as u32
    {
        return Err(InspectError::Damaged("the PNG image header"));
    }
    let model = match color {
        0 if *bits == 1 => ColorModel::Monochrome,
        0 | 4 => ColorModel::Gray,
        2 | 6 => ColorModel::Rgb,
        3 => ColorModel::Indexed,
        _ => {
            return Err(InspectError::Damaged(
                "the IHDR chunk has an unknown color type",
            ));
        }
    };
    // The image that a viewer without animation shows can be outside the animation.
    let outside = usize::from(!has_frame_before_pixels);
    let image_count = frames.map_or(1, |frames: usize| frames.saturating_add(outside));
    Ok(ImageFacts {
        format: ImageFormat::Png,
        byte_len: 0,
        pages: vec![ImagePage {
            bits: Some(u32::from(*bits)),
            colors: Some(vec![model]),
            compression: Some("zip".to_owned()),
            has_alpha: has_transparent_color || matches!(color, 4 | 6),
            ..ImagePage::raster((width, height), dpi.or(exif_dpi))?
        }],
        image_count,
        software,
        fonts: Some(Vec::new()),
    })
}
