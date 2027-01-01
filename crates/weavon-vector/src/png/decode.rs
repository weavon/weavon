//! Shared PNG header parsing, scanline unfiltering, and row decoding.

use std::io::Read;

use super::paeth_predictor;

/// Standard 8-byte PNG file signature.
pub const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

const ADAM7_PASSES: [[u8; 4]; 7] = [
    [0, 0, 8, 8],
    [4, 0, 8, 8],
    [0, 4, 4, 8],
    [2, 0, 4, 4],
    [0, 2, 2, 4],
    [1, 0, 2, 2],
    [0, 1, 1, 2],
];

const ONE_PASS: [[u8; 4]; 1] = [[0, 0, 1, 1]];

/// Validated fields from a PNG `IHDR` chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PngHeader {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Sample bit depth.
    pub depth: u8,
    /// PNG color type (`0`, `2`, `3`, `4`, or `6`).
    pub color_type: u8,
    /// Interlace method (`0` none or `1` Adam7).
    pub interlace: u8,
}

/// Reason a PNG `IHDR` chunk failed validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PngHeaderError {
    /// The `IHDR` chunk length is invalid.
    InvalidLength,
    /// The image width or height was zero.
    ZeroDimensions,
    /// Compression or filter method byte was non-zero.
    UnsupportedCompressionOrFilter,
    /// Interlace method byte was neither 0 nor 1.
    UnsupportedInterlace(u8),
    /// Color type and bit depth combination is invalid per the PNG spec.
    UnsupportedColorDepth {
        /// PNG color type byte.
        color_type: u8,
        /// PNG bit depth byte.
        depth: u8,
    },
}

struct Pass {
    first: usize,
    top: usize,
    step: usize,
    row_step: usize,
    width: usize,
    height: usize,
}

/// Decoded 8-bit samples for one pass row (or accumulated rows).
#[derive(Default)]
pub struct PngRow {
    /// Row index in the destination image.
    pub y: usize,
    /// Starting column in the destination image.
    pub first: usize,
    /// Column step in the destination image.
    pub step: usize,
    /// Decoded color channel samples (gray or RGB).
    pub color: Vec<u8>,
    /// Optional decoded alpha channel samples.
    pub alpha: Vec<u8>,
}

impl PngRow {
    /// Empties both sample buffers while keeping their capacity.
    pub fn clear(&mut self) {
        self.color.clear();
        self.alpha.clear();
    }
}

/// Failure encountered while streaming PNG scanlines.
#[derive(Debug)]
pub enum PngScanError<E> {
    /// The decompressed stream ended before all expected scanline bytes arrived.
    Truncated,
    /// The underlying stream returned an I/O or inflate error.
    Corrupt,
    /// A scanline started with an unknown PNG filter byte.
    UnknownFilter(u8),
    /// An indexed pixel referenced an entry outside the `PLTE` chunk.
    PaletteIndexOutOfRange,
    /// Error returned by the caller's cancellation callback.
    Caller(E),
}

impl PngHeader {
    /// Parses and validates a 13-byte PNG `IHDR` payload.
    pub fn parse(data: &[u8]) -> Result<Self, PngHeaderError> {
        let header: &[u8; 13] = data.try_into().map_err(|_| PngHeaderError::InvalidLength)?;
        let width = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let height = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
        if width == 0 || height == 0 {
            return Err(PngHeaderError::ZeroDimensions);
        }
        let (depth, color_type, compression, filter, interlace) =
            (header[8], header[9], header[10], header[11], header[12]);
        if compression != 0 || filter != 0 {
            return Err(PngHeaderError::UnsupportedCompressionOrFilter);
        }
        if interlace > 1 {
            return Err(PngHeaderError::UnsupportedInterlace(interlace));
        }
        let valid = match color_type {
            0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
            3 => matches!(depth, 1 | 2 | 4 | 8),
            2 | 4 | 6 => matches!(depth, 8 | 16),
            _ => false,
        };
        if !valid {
            return Err(PngHeaderError::UnsupportedColorDepth { color_type, depth });
        }
        Ok(Self {
            width,
            height,
            depth,
            color_type,
            interlace,
        })
    }

    fn channels(&self) -> usize {
        match self.color_type {
            2 => 3,
            4 => 2,
            6 => 4,
            _ => 1,
        }
    }

    /// Number of decoded 8-bit color channels (`3` for RGB/indexed, `1` for gray).
    pub fn out_channels(&self) -> usize {
        if matches!(self.color_type, 2 | 3 | 6) {
            3
        } else {
            1
        }
    }

    /// Returns `true` when the decoded image carries an alpha channel.
    pub fn has_alpha(&self, has_transparency: bool) -> bool {
        matches!(self.color_type, 4 | 6) || has_transparency
    }

    pub(crate) fn valid_transparency<'a>(&self, data: &'a [u8]) -> Option<&'a [u8]> {
        match self.color_type {
            0 => (data.len() == 2).then_some(data),
            2 => (data.len() == 6).then_some(data),
            3 => Some(data),
            _ => None,
        }
    }

    fn row_stride(&self, width: usize) -> Option<usize> {
        let bits = self.channels() * usize::from(self.depth);
        width.checked_mul(bits)?.checked_add(7).map(|b| b / 8)
    }

    fn passes(&self) -> Vec<Pass> {
        let steps: &[[u8; 4]] = if self.interlace == 0 {
            &ONE_PASS
        } else {
            &ADAM7_PASSES
        };
        steps
            .iter()
            .filter_map(|entry| {
                let [first, top, step, row_step] = entry.map(usize::from);
                let width = (self.width as usize).saturating_sub(first).div_ceil(step);
                let height = (self.height as usize)
                    .saturating_sub(top)
                    .div_ceil(row_step);
                (width > 0 && height > 0).then_some(Pass {
                    first,
                    top,
                    step,
                    row_step,
                    width,
                    height,
                })
            })
            .collect()
    }

    /// Expected total decompressed bytes across all passes, including filter bytes.
    pub fn raw_len(&self) -> Option<usize> {
        let mut total = 0usize;
        for pass in self.passes() {
            let stride = self.row_stride(pass.width)?;
            total = stride
                .checked_add(1)?
                .checked_mul(pass.height)?
                .checked_add(total)?;
        }
        Some(total)
    }
}

fn unfilter_row(filter: u8, current: &mut [u8], previous: Option<&[u8]>, step: usize) -> bool {
    if filter == 0 {
        return true;
    }
    for i in 0..current.len() {
        let left = i.checked_sub(step);
        let a = left.map_or(0, |j| current[j]);
        let b = previous.and_then(|row| row.get(i)).copied().unwrap_or(0);
        let c = left
            .and_then(|j| previous.and_then(|row| row.get(j)))
            .copied()
            .unwrap_or(0);
        let predictor = match filter {
            1 => a,
            2 => b,
            3 => u16::midpoint(a.into(), b.into()) as u8,
            4 => paeth_predictor(a, b, c),
            _ => return false,
        };
        current[i] = current[i].wrapping_add(predictor);
    }
    true
}

fn sample(row: &[u8], index: usize, depth: u8) -> u16 {
    match depth {
        16 => u16::from_be_bytes([
            row.get(2 * index).copied().unwrap_or(0),
            row.get(2 * index + 1).copied().unwrap_or(0),
        ]),
        8 => u16::from(row.get(index).copied().unwrap_or(0)),
        _ => {
            let depth = usize::from(depth);
            let bit = index * depth;
            let shift = 8usize.saturating_sub(depth + bit % 8);
            u16::from((row.get(bit / 8).copied().unwrap_or(0) >> shift) & ((1u8 << depth) - 1))
        }
    }
}

fn to_8_bits(value: u16, depth: u8) -> u8 {
    match depth {
        16 => (value >> 8) as u8,
        8 => value as u8,
        _ => (u32::from(value) * 255)
            .checked_div((1u32 << depth.min(16)).saturating_sub(1))
            .unwrap_or(0) as u8,
    }
}

fn convert_row(
    row: &[u8],
    header: &PngHeader,
    row_width: usize,
    palette: Option<&[u8]>,
    transparency: Option<&[u8]>,
    color: &mut Vec<u8>,
    mut alpha: Option<&mut Vec<u8>>,
) -> bool {
    let depth = header.depth;
    let channels = header.channels();
    let gray_key = transparency
        .and_then(|data| <[u8; 2]>::try_from(data).ok())
        .map(u16::from_be_bytes);
    let rgb_key = transparency
        .and_then(|data| <[u8; 6]>::try_from(data).ok())
        .map(|bytes| {
            [
                u16::from_be_bytes([bytes[0], bytes[1]]),
                u16::from_be_bytes([bytes[2], bytes[3]]),
                u16::from_be_bytes([bytes[4], bytes[5]]),
            ]
        });
    for x in 0..row_width {
        let base = x * channels;
        let opacity = match header.color_type {
            0 => {
                let gray = sample(row, base, depth);
                color.push(to_8_bits(gray, depth));
                if gray_key == Some(gray) { 0 } else { 255 }
            }
            2 => {
                let rgb = [0, 1, 2].map(|channel| sample(row, base + channel, depth));
                color.extend(rgb.map(|value| to_8_bits(value, depth)));
                if rgb_key == Some(rgb) { 0 } else { 255 }
            }
            3 => {
                let index = usize::from(sample(row, base, depth));
                let Some(entry) = palette.unwrap_or_default().get(index * 3..index * 3 + 3) else {
                    return false;
                };
                color.extend_from_slice(entry);
                transparency
                    .and_then(|table| table.get(index).copied())
                    .unwrap_or(255)
            }
            4 => {
                color.push(to_8_bits(sample(row, base, depth), depth));
                to_8_bits(sample(row, base + 1, depth), depth)
            }
            _ => {
                let rgb = [0, 1, 2].map(|channel| sample(row, base + channel, depth));
                color.extend(rgb.map(|value| to_8_bits(value, depth)));
                to_8_bits(sample(row, base + 3, depth), depth)
            }
        };
        if let Some(alpha) = alpha.as_deref_mut() {
            alpha.push(opacity);
        }
    }
    true
}

/// Streams all passes of a decompressed PNG byte stream, calling `visit` after
/// each unfiltered and converted row.
pub fn decode_scanlines<E>(
    header: &PngHeader,
    palette: Option<&[u8]>,
    transparency: Option<&[u8]>,
    reader: &mut dyn Read,
    row: &mut PngRow,
    visit: &mut dyn FnMut(&mut PngRow),
    check_cancel: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(), PngScanError<E>> {
    let has_alpha = header.has_alpha(transparency.is_some());
    let filter_step = (header.channels() * usize::from(header.depth) / 8).max(1);
    for pass in header.passes() {
        (row.first, row.step) = (pass.first, pass.step);
        let Some(stride) = header.row_stride(pass.width) else {
            return Err(PngScanError::Corrupt);
        };
        let mut scanline = vec![0u8; stride + 1];
        let mut previous = vec![0u8; stride];
        for y in 0..pass.height {
            if y % 64 == 0 {
                check_cancel().map_err(PngScanError::Caller)?;
            }
            let mut filled = 0;
            while filled < scanline.len() {
                match reader.read(&mut scanline[filled..]) {
                    Ok(0) => return Err(PngScanError::Truncated),
                    Ok(n) => filled += n,
                    Err(_) => return Err(PngScanError::Corrupt),
                }
            }
            let filter = scanline[0];
            let current = &mut scanline[1..];
            let above = (y > 0).then_some(previous.as_slice());
            if !unfilter_row(filter, current, above, filter_step) {
                return Err(PngScanError::UnknownFilter(filter));
            }
            if !convert_row(
                current,
                header,
                pass.width,
                palette,
                transparency,
                &mut row.color,
                has_alpha.then_some(&mut row.alpha),
            ) {
                return Err(PngScanError::PaletteIndexOutOfRange);
            }
            previous.copy_from_slice(current);
            row.y = pass.top + y * pass.row_step;
            visit(row);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        PngHeader, PngHeaderError, PngRow, decode_scanlines, sample, to_8_bits, unfilter_row,
    };

    #[test]
    fn unfilters_each_png_filter_type() {
        let previous = [10u8, 20, 30, 40];
        let mut sub = [1u8, 2, 3, 4];
        assert!(unfilter_row(1, &mut sub, Some(&previous), 1));
        assert_eq!(sub, [1, 3, 6, 10]);
        let mut up = [1u8, 2, 3, 4];
        assert!(unfilter_row(2, &mut up, Some(&previous), 1));
        assert_eq!(up, [11, 22, 33, 44]);
        let mut average = [1u8, 2, 3, 4];
        assert!(unfilter_row(3, &mut average, Some(&previous), 1));
        assert_eq!(average, [6, 15, 25, 36]);
        let mut paeth_row = [1u8, 2, 3, 4];
        assert!(unfilter_row(4, &mut paeth_row, Some(&previous), 1));
        assert_eq!(paeth_row, [11, 22, 33, 44]);
        assert!(!unfilter_row(5, &mut [0u8], None, 1));
    }

    #[test]
    fn reads_samples_at_each_depth() {
        assert_eq!(sample(&[0b1011_0000], 2, 1), 1);
        assert_eq!(sample(&[0b1110_0100], 1, 2), 2);
        assert_eq!(sample(&[0xAB], 1, 4), 0xB);
        assert_eq!(sample(&[0x12, 0x34], 0, 16), 0x1234);
        assert_eq!(to_8_bits(1, 1), 255);
        assert_eq!(to_8_bits(2, 2), 170);
        assert_eq!(to_8_bits(0xABCD, 16), 0xAB);
    }

    fn ihdr(width: u32, height: u32, depth: u8, color_type: u8) -> [u8; 13] {
        let mut data = [0u8; 13];
        data[0..4].copy_from_slice(&width.to_be_bytes());
        data[4..8].copy_from_slice(&height.to_be_bytes());
        data[8] = depth;
        data[9] = color_type;
        data
    }

    #[test]
    fn parse_rejects_zero_dimensions() {
        for (width, height) in [(0, 9), (11, 0), (0, 0)] {
            assert_eq!(
                PngHeader::parse(&ihdr(width, height, 8, 2)),
                Err(PngHeaderError::ZeroDimensions),
                "{width}x{height} should fail"
            );
        }
    }

    #[test]
    fn trns_key_requires_exact_length_for_gray_and_rgb() {
        let decode_alpha = |color_type: u8, raw: &[u8], trns: &[u8]| -> Vec<u8> {
            let header = PngHeader::parse(&ihdr(2, 1, 8, color_type)).unwrap();
            let mut reader = raw;
            let mut row = PngRow::default();
            let mut alpha = Vec::new();
            decode_scanlines(
                &header,
                None,
                Some(trns),
                &mut reader,
                &mut row,
                &mut |row| {
                    alpha.extend_from_slice(&row.alpha);
                    row.clear();
                },
                &mut || Ok::<(), ()>(()),
            )
            .unwrap();
            alpha
        };

        assert_eq!(decode_alpha(0, &[0, 0, 5], &[0, 0]), [0, 255]);
        assert_eq!(decode_alpha(0, &[0, 0, 5], &[0, 0, 0, 1]), [255, 255]);
        assert_eq!(
            decode_alpha(2, &[0, 0, 0, 0, 1, 2, 3], &[0, 0, 0, 0, 0, 0]),
            [0, 255]
        );
        assert_eq!(decode_alpha(2, &[0, 0, 0, 0, 1, 2, 3], &[0; 8]), [255, 255]);
    }
}
