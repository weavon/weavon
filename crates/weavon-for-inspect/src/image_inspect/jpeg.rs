//! JPEG segments before the pixels.

use super::tiff::{Directory, NUMBER_OF_IMAGES};
use super::{ImageFacts, ImageFormat, ImagePage};
use crate::error::{Budget, InspectError};
use crate::pdf_inspect::ColorModel;

pub(super) const SIGNATURE: &[u8] = b"\xff\xd8\xff";
const CENTIMETERS_PER_INCH: f64 = 2.54;

fn number(bytes: &[u8], at: usize) -> Option<u16> {
    let bytes = bytes.get(at..)?.first_chunk::<2>()?;
    Some(u16::from_be_bytes(*bytes))
}

pub(super) fn inspect(bytes: &[u8], budget: &Budget) -> Result<ImageFacts, InspectError> {
    let mut rest = bytes.get(2..).unwrap_or_default();
    let mut dpi = None;
    let mut exif_dpi = None;
    let mut software = None;
    let mut image_count = 1;
    let mut header = None;
    loop {
        budget.item()?;
        // Fill bytes can come before a marker.
        while let [0xff, 0xff, ..] = rest {
            rest = rest.get(1..).unwrap_or_default();
        }
        let [0xff, marker, tail @ ..] = rest else {
            return Err(InspectError::Damaged("a JPEG segment has no marker"));
        };
        let segment = number(tail, 0)
            .and_then(|len| tail.get(2..usize::from(len)))
            .ok_or(InspectError::Damaged("a JPEG segment is outside the file"))?;
        match marker {
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                if header.replace(segment).is_some() {
                    return Err(InspectError::Damaged("duplicate JPEG frame"));
                }
            }
            0xda => {
                let page = frame(
                    header.ok_or(InspectError::Damaged("the JPEG file has no frame header"))?,
                    dpi.or(exif_dpi),
                )?;
                let data = tail.get(segment.len() + 2..).unwrap_or_default();
                if segment
                    .first()
                    .is_none_or(|n| *n == 0 || segment.len() != 4 + 2 * usize::from(*n))
                    || !data.windows(2).any(|w| w == [0xff, 0xd9])
                {
                    return Err(InspectError::Damaged("the JPEG scan is incomplete"));
                }
                return Ok(ImageFacts {
                    format: ImageFormat::Jpeg,
                    byte_len: 0,
                    pages: vec![page],
                    image_count,
                    software,
                    fonts: Some(Vec::new()),
                });
            }
            0xe0 => {
                if let Some([_, _, unit, density @ ..]) = segment.strip_prefix(b"JFIF\0") {
                    let scale = match unit {
                        1 => Some(1.0),
                        2 => Some(CENTIMETERS_PER_INCH),
                        _ => None,
                    };
                    dpi = number(density, 0)
                        .zip(number(density, 2))
                        .zip(scale)
                        .map(|((x, y), scale)| (f64::from(x) * scale, f64::from(y) * scale));
                }
            }
            0xe1 => {
                if let Some(data) = segment.strip_prefix(b"Exif\0\0")
                    && let Some(exif) = Directory::embedded(data, budget)?
                {
                    exif_dpi = exif.dpi();
                    software = exif.software();
                }
            }
            0xe2 => {
                if let Some(data) = segment.strip_prefix(b"MPF\0")
                    && let Some(index) = Directory::embedded(data, budget)?
                {
                    image_count = index
                        .integer(NUMBER_OF_IMAGES)
                        .and_then(|count| usize::try_from(count).ok())
                        .unwrap_or(1);
                }
            }
            _ => {}
        }
        rest = tail.get(segment.len() + 2..).unwrap_or_default();
    }
}

fn frame(segment: &[u8], dpi: Option<(f64, f64)>) -> Result<ImagePage, InspectError> {
    let (Some(bits), Some(height), Some(width), Some(channels)) = (
        segment.first(),
        number(segment, 1),
        number(segment, 3),
        segment.get(5),
    ) else {
        return Err(InspectError::Damaged("the JPEG frame header is too short"));
    };
    // The Adobe marker tells how the channels are stored, for example YCCK. The count of the
    // channels already tells the color space.
    if *bits == 0 || *bits > 16 || *channels == 0 || segment.len() != 6 + 3 * usize::from(*channels)
    {
        return Err(InspectError::Damaged("the JPEG frame dimensions"));
    }
    let model = match channels {
        1 => Some(ColorModel::Gray),
        3 => Some(ColorModel::Rgb),
        4 => Some(ColorModel::Cmyk),
        _ => None,
    };
    Ok(ImagePage {
        bits: Some(u32::from(*bits)),
        colors: model.map(|model| vec![model]),
        compression: Some("jpeg".to_owned()),
        ..ImagePage::raster((u32::from(width), u32::from(height)), dpi)?
    })
}
