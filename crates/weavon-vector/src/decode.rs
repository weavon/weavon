use flate2::read::ZlibDecoder;

use crate::png::{PngHeader, PngRow, decode_scanlines, read_chunk};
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

fn decode_png(bytes: &[u8], max_bytes: usize) -> Option<Rgba8> {
    let (kind, header_bytes, mut pos) = read_chunk(bytes, 8)?;
    if kind != b"IHDR" {
        return None;
    }
    let header = PngHeader::parse(header_bytes).ok()?;
    let mut image = blank(header.width, header.height, max_bytes)?;
    let width = header.width as usize;

    let (mut palette, mut transparency, mut data) = (None, None, Vec::new());
    while let Some((kind, body, next)) = read_chunk(bytes, pos) {
        match kind {
            b"PLTE" => palette = Some(body),
            b"tRNS" => transparency = Some(body),
            b"IDAT" => data.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        pos = next;
    }
    let transparency = transparency.and_then(|body| header.valid_transparency(body));
    let out_channels = header.out_channels();
    let has_alpha = header.has_alpha(transparency.is_some());
    let mut reader = ZlibDecoder::new(data.as_slice());
    let mut row = PngRow::default();
    let mut ok = true;
    decode_scanlines(
        &header,
        palette,
        transparency,
        &mut reader,
        &mut row,
        &mut |row| {
            for (px, color) in row.color.chunks_exact(out_channels).enumerate() {
                let at = (row.y * width + row.first + px * row.step) * 4;
                let alpha = if has_alpha {
                    row.alpha.get(px).copied().unwrap_or(255)
                } else {
                    255
                };
                let pixel = match color {
                    [g] => [*g, *g, *g, alpha],
                    [r, g, b] => [*r, *g, *b, alpha],
                    _ => {
                        ok = false;
                        return;
                    }
                };
                if let Some(dst) = image.data.get_mut(at..at + 4) {
                    dst.copy_from_slice(&pixel);
                } else {
                    ok = false;
                }
            }
            row.clear();
        },
        &mut || Ok::<(), ()>(()),
    )
    .ok()?;
    ok.then_some(image)
}
