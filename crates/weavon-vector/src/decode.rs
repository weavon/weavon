use std::io::Read as _;

use flate2::read::ZlibDecoder;

use crate::png::{paeth_predictor, read_chunk};
use crate::raster::Rgba8;

mod jpeg;

pub use jpeg::{JpegSamples, decode_jpeg};

pub(crate) fn decode_image(bytes: &[u8], max_bytes: usize) -> Option<Rgba8> {
    match bytes {
        [0xFF, 0xD8, ..] => jpeg::decode(
            bytes,
            &jpeg::Request {
                max_output: max_bytes,
                max_peak: max_bytes.saturating_mul(2),
                rgba: true,
                keep_going: &|| true,
            },
        )
        .map(|samples| Rgba8 {
            width: samples.width,
            height: samples.height,
            data: samples.data,
        }),
        [137, b'P', b'N', b'G', 13, 10, 26, 10, ..] => decode_png(bytes, max_bytes),
        _ => None,
    }
}

fn blank(width: u32, height: u32, max_bytes: usize) -> Option<Rgba8> {
    let bytes = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    (bytes > 0 && bytes <= max_bytes).then(|| Rgba8 {
        width,
        height,
        data: vec![0; bytes],
    })
}

const ADAM7: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

fn decode_png(bytes: &[u8], max_bytes: usize) -> Option<Rgba8> {
    let (kind, header, mut pos) = read_chunk(bytes, 8)?;
    let header: &[u8; 13] = header.try_into().ok()?;
    let [
        w0,
        w1,
        w2,
        w3,
        h0,
        h1,
        h2,
        h3,
        depth,
        color,
        0,
        0,
        interlace,
    ] = *header
    else {
        return None;
    };
    let channels = match (color, depth) {
        (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
        (2, 8 | 16) => 3,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return None,
    };
    if kind != b"IHDR" || interlace > 1 {
        return None;
    }
    let width = u32::from_be_bytes([w0, w1, w2, w3]);
    let height = u32::from_be_bytes([h0, h1, h2, h3]);
    let mut image = blank(width, height, max_bytes)?;
    let (width, height) = (width as usize, height as usize);

    let (mut palette, mut clear, mut data) = (&[][..], &[][..], Vec::new());
    while let Some((kind, body, next)) = read_chunk(bytes, pos) {
        match kind {
            b"PLTE" => palette = body,
            b"tRNS" => clear = body,
            b"IDAT" => data.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        pos = next;
    }
    let colors = Colors {
        depth,
        color,
        palette: palette.as_chunks::<3>().0,
        clear,
    };
    let mut rows = ZlibDecoder::new(data.as_slice());
    let bits = channels * usize::from(depth);
    let pixel_bytes = bits.div_ceil(8);
    let passes = match interlace {
        0 => &[(0, 0, 1, 1)][..],
        _ => &ADAM7[..],
    };
    for &(x0, y0, dx, dy) in passes {
        let columns = width.saturating_sub(x0).div_ceil(dx);
        if columns == 0 {
            continue;
        }
        let mut row = vec![0; (columns * bits).div_ceil(8)];
        let mut above = row.clone();
        for y in (y0..height).step_by(dy) {
            let mut filter = [0];
            rows.read_exact(&mut filter).ok()?;
            rows.read_exact(&mut row).ok()?;
            unfilter(filter, &mut row, &above, pixel_bytes)?;
            for column in 0..columns {
                let at = (y * width + x0 + column * dx) * 4;
                let pixel = colors.pixel(&row, column * channels)?;
                image.data.get_mut(at..at + 4)?.copy_from_slice(&pixel);
            }
            std::mem::swap(&mut row, &mut above);
        }
    }
    Some(image)
}

fn unfilter([filter]: [u8; 1], row: &mut [u8], above: &[u8], pixel_bytes: usize) -> Option<()> {
    for i in 0..row.len() {
        let left = i.checked_sub(pixel_bytes);
        let at = |line: &[u8], i: Option<usize>| i.and_then(|i| line.get(i)).copied().unwrap_or(0);
        let (a, b, c) = (at(row, left), at(above, Some(i)), at(above, left));
        let predictor = match filter {
            0 => return Some(()),
            1 => a,
            2 => b,
            3 => u16::midpoint(a.into(), b.into()) as u8,
            4 => paeth_predictor(a, b, c),
            _ => return None,
        };
        let byte = row.get_mut(i)?;
        *byte = byte.wrapping_add(predictor);
    }
    Some(())
}

struct Colors<'a> {
    depth: u8,
    color: u8,
    palette: &'a [[u8; 3]],
    clear: &'a [u8],
}

impl Colors<'_> {
    fn pixel(&self, row: &[u8], first: usize) -> Option<[u8; 4]> {
        let sample = |index: usize| -> Option<u16> {
            let index = first + index;
            Some(match self.depth {
                16 => u16::from_be_bytes([*row.get(2 * index)?, *row.get(2 * index + 1)?]),
                8 => (*row.get(index)?).into(),
                depth => {
                    let bit = index * usize::from(depth);
                    let shift = 8 - usize::from(depth) - bit % 8;
                    u16::from(*row.get(bit / 8)? >> shift) & ((1 << depth) - 1)
                }
            })
        };
        let byte = |sample: u16| match self.depth {
            16 => (sample >> 8) as u8,
            depth => (sample * 255 / ((1 << depth) - 1)) as u8,
        };
        let alpha = |samples: &[u16]| {
            let (key, _) = self.clear.as_chunks::<2>();
            let is_clear = key.len() == samples.len()
                && key
                    .iter()
                    .zip(samples)
                    .all(|(key, s)| u16::from_be_bytes(*key) == *s);
            if is_clear { 0 } else { 255 }
        };
        Some(match self.color {
            0 => {
                let gray = sample(0)?;
                let level = byte(gray);
                [level, level, level, alpha(&[gray])]
            }
            2 => {
                let rgb = [sample(0)?, sample(1)?, sample(2)?];
                let [r, g, b] = rgb.map(byte);
                [r, g, b, alpha(&rgb)]
            }
            3 => {
                let index = usize::from(sample(0)?);
                let [r, g, b] = *self.palette.get(index)?;
                [r, g, b, self.clear.get(index).copied().unwrap_or(255)]
            }
            4 => {
                let level = byte(sample(0)?);
                [level, level, level, byte(sample(1)?)]
            }
            _ => [
                byte(sample(0)?),
                byte(sample(1)?),
                byte(sample(2)?),
                byte(sample(3)?),
            ],
        })
    }
}
