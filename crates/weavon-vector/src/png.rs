//! PNG chunks, scanline filters and encoding.

use std::io::Write as _;

use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::VectorError;
use crate::raster::Rgba8;

/// Standard 8-byte PNG file signature.
const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// Encodes an 8-bit straight RGBA image as a valid PNG byte stream (`IHDR`
/// color type 6, Paeth scanline filter, zlib-compressed `IDAT`, `IEND`).
///
/// # Errors
///
/// Returns [`VectorError::InvalidParameter`] if `image.width == 0`,
/// `image.height == 0`, or `image.data.len() != width * height * 4`, or
/// [`VectorError::Encoding`] if zlib compression fails.
pub fn encode_png(image: &Rgba8) -> Result<Vec<u8>, VectorError> {
    encode(image, Compression::default(), false)
}

/// Encode a PNG at maximum compression. Omit the alpha channel if all pixels are opaque.
///
/// # Errors
///
/// Returns the same errors as [`encode_png`].
pub fn encode_png_best(image: &Rgba8) -> Result<Vec<u8>, VectorError> {
    encode(image, Compression::best(), true)
}

fn encode(
    image: &Rgba8,
    compression: Compression,
    omit_opaque: bool,
) -> Result<Vec<u8>, VectorError> {
    if image.width == 0 || image.height == 0 {
        return Err(VectorError::InvalidParameter(
            "PNG image dimensions must be non-zero",
        ));
    }
    let row_bytes = (image.width as usize)
        .checked_mul(4)
        .ok_or(VectorError::InvalidParameter("PNG row size overflow"))?;
    let expected = row_bytes
        .checked_mul(image.height as usize)
        .ok_or(VectorError::InvalidParameter("PNG buffer size overflow"))?;
    if image.data.len() != expected {
        return Err(VectorError::InvalidParameter(
            "Rgba8 buffer length does not match width * height * 4",
        ));
    }

    let opaque = omit_opaque && image.data.as_chunks::<4>().0.iter().all(|px| px[3] == 255);
    let mut encoder = ZlibEncoder::new(Vec::new(), compression);
    let mut filtered = Vec::with_capacity(row_bytes + 1);
    let mut previous = &[][..];
    for row in image.data.chunks_exact(row_bytes) {
        filtered.clear();
        filtered.push(4);
        for (i, &byte) in row.iter().enumerate() {
            if opaque && i % 4 == 3 {
                continue;
            }
            let left = i.wrapping_sub(4);
            let a = row.get(left).copied().unwrap_or(0);
            let b = previous.get(i).copied().unwrap_or(0);
            let c = previous.get(left).copied().unwrap_or(0);
            filtered.push(byte.wrapping_sub(paeth_predictor(a, b, c)));
        }
        encoder
            .write_all(&filtered)
            .map_err(|_| VectorError::Encoding("zlib compression write failed"))?;
        previous = row;
    }
    let compressed = encoder
        .finish()
        .map_err(|_| VectorError::Encoding("zlib compression finish failed"))?;

    let mut out = Vec::with_capacity(8 + 25 + 12 + compressed.len() + 12);
    out.extend_from_slice(&PNG_SIGNATURE);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&image.width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&image.height.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = if opaque { 2 } else { 6 };
    write_chunk(&mut out, *b"IHDR", &ihdr)?;

    write_chunk(&mut out, *b"IDAT", &compressed)?;
    write_chunk(&mut out, *b"IEND", &[])?;
    Ok(out)
}

/// Returns the Paeth predictor of PNG filter type 4 for the left byte `a`, the
/// upper byte `b` and the upper-left byte `c`.
#[inline]
pub fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let a = i32::from(a);
    let b = i32::from(b);
    let c = i32::from(c);
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

fn write_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) -> Result<(), VectorError> {
    let len = u32::try_from(data.len())
        .map_err(|_| VectorError::Encoding("PNG chunk exceeds 4 GiB limit"))?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&chunk_type);
    out.extend_from_slice(data);
    let mut crc = flate2::Crc::new();
    crc.update(&chunk_type);
    crc.update(data);
    out.extend_from_slice(&crc.sum().to_be_bytes());
    Ok(())
}

/// Read a chunk type, its data and the next offset. Skip the checksum.
pub fn read_chunk(bytes: &[u8], pos: usize) -> Option<(&[u8], &[u8], usize)> {
    let chunk = bytes.get(pos..)?;
    let len = u32::from_be_bytes(*chunk.first_chunk()?);
    let data = chunk.get(8..)?.get(..len as usize)?;
    let next = (pos + 8 + data.len()).checked_add(4)?;
    (next <= bytes.len()).then_some((chunk.get(4..8)?, data, next))
}

/// Undo a PNG row filter. An unknown filter leaves the row intact and returns `None`.
pub fn unfilter_scanline(
    filter: u8,
    current: &mut [u8],
    previous: Option<&[u8]>,
    step: usize,
) -> Option<()> {
    let above = |index: usize| {
        previous
            .and_then(|row| row.get(index).copied())
            .unwrap_or(0)
    };
    match filter {
        0 => {}
        1 => {
            for index in step..current.len() {
                current[index] = current[index].wrapping_add(current[index - step]);
            }
        }
        2 => {
            if let Some(row) = previous {
                for (value, up) in current.iter_mut().zip(row) {
                    *value = value.wrapping_add(*up);
                }
            }
        }
        3 => {
            for index in 0..current.len() {
                let left = if index >= step {
                    current[index - step]
                } else {
                    0
                };
                let mean = (u16::from(left) + u16::from(above(index))) / 2;
                current[index] = current[index].wrapping_add(mean as u8);
            }
        }
        4 => {
            for index in 0..current.len() {
                let (left, corner) = if index >= step {
                    (current[index - step], above(index - step))
                } else {
                    (0, 0)
                };
                current[index] =
                    current[index].wrapping_add(paeth_predictor(left, above(index), corner));
            }
        }
        _ => return None,
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    #[test]
    fn maximum_compression_omits_only_a_fully_opaque_alpha_channel() {
        let mut image = Rgba8 {
            width: 2,
            height: 2,
            data: vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255],
        };
        for (alpha, color_type, channels) in [(255, 2, 3), (254, 6, 4)] {
            image.data[15] = alpha;
            let png = encode_png_best(&image).unwrap();
            let (_, header, next) = read_chunk(&png, 8).unwrap();
            assert_eq!(header[9], color_type);
            let (kind, data, _) = read_chunk(&png, next).unwrap();
            assert_eq!(kind, b"IDAT");
            let mut rows = Vec::new();
            flate2::read::ZlibDecoder::new(data)
                .read_to_end(&mut rows)
                .unwrap();
            let (first, second) = rows.split_at_mut(1 + 2 * channels);
            let (filter, top) = first.split_first_mut().unwrap();
            unfilter_scanline(*filter, top, None, channels).unwrap();
            let (filter, bottom) = second.split_first_mut().unwrap();
            unfilter_scanline(*filter, bottom, Some(top), channels).unwrap();
            for (pixel, original) in top
                .chunks_exact(channels)
                .chain(bottom.chunks_exact(channels))
                .zip(image.data.as_chunks::<4>().0)
            {
                assert_eq!(pixel, &original[..channels]);
            }
            assert_eq!(bottom.len(), 2 * channels);
        }
    }
}
