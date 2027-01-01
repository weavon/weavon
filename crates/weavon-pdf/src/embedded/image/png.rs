use super::*;
use weavon_ast::slicing::CopyExt as _;
use weavon_vector::png::{
    self as vec_png, PngHeader, PngHeaderError, PngRow, PngScanError, decode_scanlines,
};

pub(super) const PNG_SIGNATURE: &[u8] = vec_png::PNG_SIGNATURE;

/// The buffer sizes of a PNG image, from its header.
pub(super) struct PngLayout {
    /// Expected total decompressed bytes across all scanlines (with filter bytes).
    pub(super) raw_len: usize,
    pub(super) dst_w: u32,
    pub(super) dst_h: u32,
    pub(super) out_channels: usize,
    pub(super) has_alpha: bool,
    pub(super) color_len: usize,
    pub(super) alpha_len: usize,
    /// The decoded bytes that the work limit counts: the scanlines and the
    /// samples.
    pub(super) work_cost: u64,
}

impl PngLayout {
    pub(super) fn new(
        header: &PngHeader,
        transparency: bool,
        budget: Budget,
    ) -> std::result::Result<Self, Failure> {
        let too_large = || {
            skip_str(say!(
                "the decoded image needs more than {} bytes",
                MAX_IMAGE_BYTES
            ))
        };
        let raw_len = header.raw_len().ok_or_else(too_large)?;
        let out_channels = header.out_channels();
        let has_alpha = header.has_alpha(transparency);
        let downscale_cap = if header.interlace == 1 {
            // Interlaced downscaling uses u64 accumulators (8x bytes per channel + count).
            MAX_IMAGE_BYTES / 10
        } else {
            MAX_IMAGE_BYTES
        };
        let (dst_w, dst_h) = target_dimensions(
            header.width,
            header.height,
            out_channels,
            has_alpha,
            downscale_cap,
        )?;
        let out_pixels = (dst_w as usize)
            .checked_mul(dst_h as usize)
            .ok_or_else(too_large)?;
        let color_len = out_pixels.checked_mul(out_channels).ok_or_else(too_large)?;
        let alpha_len = if has_alpha { out_pixels } else { 0 };
        let cost = color_len.checked_add(alpha_len).ok_or_else(too_large)?;
        let work_cost = (cost as u64).saturating_add(raw_len as u64);
        budget.decode(work_cost, color_len as u64)?;
        Ok(PngLayout {
            raw_len,
            dst_w,
            dst_h,
            out_channels,
            has_alpha,
            color_len,
            alpha_len,
            work_cost,
        })
    }

    /// The largest compressed size: stored deflate blocks add 5 bytes for
    /// each 65535 bytes, and zlib adds 6 bytes.
    pub(super) fn max_compressed(&self) -> usize {
        self.raw_len + self.raw_len / 1024 + 1024
    }
}

/// Reads the PNG chunk at `pos`. Returns its type, its data and the
/// position of the next chunk.
pub(super) fn png_chunk(
    bytes: &[u8],
    pos: usize,
) -> std::result::Result<(&[u8], &[u8], usize), Failure> {
    vec_png::read_chunk(bytes, pos)
        .ok_or_else(|| skip_str(cold!("the PNG file has a truncated chunk").into()))
}

/// Decodes a non-interlaced or Adam7-interlaced PNG file to 8-bit color and
/// alpha samples, streaming scanlines and safely downscaling oversized images.
#[inline(never)]
pub(super) fn decode_png(
    bytes: &[u8],
    context: &Context,
    budget: Budget,
    work: &mut u64,
) -> std::result::Result<(Image, u32, u32), Failure> {
    let (kind, data, pos) = png_chunk(bytes, PNG_SIGNATURE.len())?;
    if kind != b"IHDR" {
        return skip(note!("the PNG file does not start with a header chunk"));
    }
    if data.len() != 13 {
        return skip(note!("the PNG file has an invalid header chunk"));
    }
    let header = parse_png_header(data)?;
    let PngChunks {
        palette,
        transparency,
        layout,
        compressed,
    } = read_png_chunks(bytes, pos, &header, context, budget, work)?;
    let Some(layout) = layout else {
        return skip(note!("the PNG file has no image data"));
    };
    if header.color_type == 3 && palette.is_none() {
        return skip(note!("the indexed PNG file has no palette"));
    }
    let PngLayout {
        raw_len,
        dst_w,
        dst_h,
        out_channels,
        has_alpha,
        color_len,
        alpha_len,
        ..
    } = layout;
    let width = header.width as usize;
    let height = header.height as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;

    let limit = u64::try_from(raw_len).unwrap_or(u64::MAX).saturating_add(1);
    let mut reader = ZlibDecoder::new(compressed.as_slice()).take(limit);
    let _reserve_hint = inflate_reserve(compressed.len(), raw_len);

    let rows = PngRows {
        header: &header,
        palette,
        transparency,
        width,
        height,
        dw,
        dh,
        out_channels,
        has_alpha,
        color_len,
        alpha_len,
    };
    let (color, alpha) = rows.decode(&mut reader, context)?;

    let mut extra = [0u8; 1];
    match reader.read(&mut extra) {
        Ok(0) => {}
        Ok(_) => return skip(note!("the PNG image data is longer than the header allows")),
        Err(_) => return skip(note!("the PNG image data is corrupt")),
    }
    drop(compressed);
    context.check_deadline()?;
    let opaque = alpha.iter().all(|&value| value == 255);
    let alpha = if has_alpha && !opaque {
        Some(zlib(&alpha)?)
    } else {
        None
    };
    let image = Image {
        width: dst_w,
        height: dst_h,
        color: if out_channels == 3 {
            ColorSpace::Rgb
        } else {
            ColorSpace::Gray
        },
        filter: Filter::Flate,
        data: zlib(&color)?,
        inverted: false,
        alpha,
        natural: (0.0, 0.0),
        form: None,
        baseline: None,
    };
    Ok((image, header.width, header.height))
}

struct PngChunks<'a> {
    palette: Option<&'a [u8]>,
    transparency: Option<&'a [u8]>,
    layout: Option<PngLayout>,
    compressed: Vec<u8>,
}

fn read_png_chunks<'a>(
    bytes: &'a [u8],
    mut pos: usize,
    header: &PngHeader,
    context: &Context,
    budget: Budget,
    work: &mut u64,
) -> std::result::Result<PngChunks<'a>, Failure> {
    let mut palette: Option<&[u8]> = None;
    let mut transparency: Option<&[u8]> = None;
    let mut layout: Option<PngLayout> = None;
    let mut compressed: Vec<u8> = Vec::new();
    let mut chunks = 0usize;
    while pos < bytes.len() {
        if chunks.is_multiple_of(1024) {
            context.check_deadline()?;
        }
        chunks += 1;
        let (kind, data, next) = png_chunk(bytes, pos)?;
        match kind {
            b"IHDR" => return skip(note!("the PNG file has more than one header chunk")),
            b"PLTE" | b"tRNS" if layout.is_some() => {
                return skip(note!(
                    "the PNG file has a palette or transparency chunk after the image data"
                ));
            }
            b"PLTE" => {
                if data.is_empty() || !data.len().is_multiple_of(3) || data.len() > 768 {
                    return skip(note!("the PNG file has an invalid palette"));
                }
                palette = Some(data);
            }
            b"tRNS" => transparency = Some(data),
            b"IDAT" => {
                let layout = match &mut layout {
                    Some(layout) => layout,
                    None => {
                        let new = PngLayout::new(header, transparency.is_some(), budget)?;
                        *work = work.saturating_add(new.work_cost);
                        layout.insert(new)
                    }
                };
                if compressed.len() + data.len() > layout.max_compressed() {
                    return skip(note!("the PNG image data is longer than the header allows"));
                }
                compressed.extend_from_slice(data);
            }
            b"IEND" => break,
            _ if kind.first().is_some_and(|b| b & 0x20 == 0) => {
                return skip(say!(
                    "the PNG file has the unknown critical chunk {}",
                    String::from_utf8_lossy(kind)
                ));
            }
            _ => {}
        }
        pos = next;
    }
    Ok(PngChunks {
        palette,
        transparency,
        layout,
        compressed,
    })
}

struct PngRows<'a> {
    header: &'a PngHeader,
    palette: Option<&'a [u8]>,
    transparency: Option<&'a [u8]>,
    width: usize,
    height: usize,
    dw: usize,
    dh: usize,
    out_channels: usize,
    has_alpha: bool,
    color_len: usize,
    alpha_len: usize,
}

type Planes = (Vec<u8>, Vec<u8>);

/// The sums of the pixels that fall in each pixel of a smaller image.
struct Sums {
    color: Vec<u64>,
    alpha: Vec<u64>,
    count: Vec<u64>,
    channels: usize,
}

impl Sums {
    fn new(pixels: usize, channels: usize, has_alpha: bool) -> Self {
        Sums {
            color: vec![0; pixels * channels],
            alpha: vec![0; if has_alpha { pixels } else { 0 }],
            count: vec![0; pixels],
            channels,
        }
    }

    /// Takes the pixels of `row`. The first `dw` sums from `start` get the
    /// `width` pixels of a full row.
    fn add(&mut self, start: usize, row: &mut PngRow, width: usize, dw: usize) {
        for (px, rgb) in row.color.chunks_exact(self.channels).enumerate() {
            let d = start + (row.first + px * row.step) * dw / width;
            let mut weight = 1;
            if let Some(sum) = self.alpha.get_mut(d) {
                weight = u64::from(row.alpha.copy_at(px));
                *sum += weight;
            }
            let sums = self.color.at_mut(d * self.channels..);
            for (sum, &value) in sums.iter_mut().zip(rgb) {
                *sum += u64::from(value) * weight;
            }
            *self.count.at_mut(d) += 1;
        }
        row.clear();
    }

    /// Appends the mean of each pixel to `planes` and sets the sums to zero.
    fn flush(&mut self, (color, alpha): &mut Planes) {
        for (d, count) in self.count.iter_mut().enumerate() {
            let count = std::mem::take(count).max(1);
            let mut weight = count;
            if let Some(sum) = self.alpha.get_mut(d) {
                weight = std::mem::take(sum);
                alpha.push(((weight + count / 2) / count) as u8);
            }
            let first = d * self.channels;
            for sum in self.color.at_mut(first..first + self.channels) {
                let sum = std::mem::take(sum) + weight / 2;
                color.push(sum.checked_div(weight).unwrap_or(0) as u8);
            }
        }
    }
}

impl PngRows<'_> {
    fn decode(
        &self,
        reader: &mut dyn Read,
        context: &Context,
    ) -> std::result::Result<Planes, Failure> {
        let (width, height, dw, dh) = (self.width, self.height, self.dw, self.dh);
        let channels = self.out_channels;
        let is_interlaced = self.header.interlace != 0;
        let mut row = PngRow::default();
        let mut planes = Planes::default();
        if dw != width || dh != height {
            planes.0.reserve(self.color_len);
            planes.1.reserve(self.alpha_len);
            let rows = if is_interlaced { dh } else { 1 };
            let mut sums = Sums::new(dw * rows, channels, self.has_alpha);
            let (mut dy, mut end) = (0, 0);
            self.each_row(reader, context, &mut row, &mut |row| {
                if is_interlaced {
                    return sums.add(row.y * dh / height * dw, row, width, dw);
                }
                if row.y == end {
                    if dy > 0 {
                        sums.flush(&mut planes);
                    }
                    dy += 1;
                    end = (dy * height / dh).max(row.y + 1);
                }
                sums.add(0, row, width, dw);
            })?;
            sums.flush(&mut planes);
        } else if is_interlaced {
            planes = (vec![0; self.color_len], vec![255; self.alpha_len]);
            self.each_row(reader, context, &mut row, &mut |row| {
                for (px, rgb) in row.color.chunks_exact(channels).enumerate() {
                    let dst = row.y * width + row.first + px * row.step;
                    planes.0[dst * channels..dst * channels + channels].copy_all(rgb);
                    if let Some(alpha) = planes.1.get_mut(dst) {
                        *alpha = row.alpha.copy_at(px);
                    }
                }
                row.clear();
            })?;
        } else {
            row.color.reserve(self.color_len);
            row.alpha.reserve(self.alpha_len);
            self.each_row(reader, context, &mut row, &mut |_| {})?;
            planes = (row.color, row.alpha);
        }
        Ok(planes)
    }

    fn each_row(
        &self,
        reader: &mut dyn Read,
        context: &Context,
        row: &mut PngRow,
        visit: &mut dyn FnMut(&mut PngRow),
    ) -> std::result::Result<(), Failure> {
        decode_scanlines(
            self.header,
            self.palette,
            self.transparency,
            reader,
            row,
            visit,
            &mut || context.check_deadline().map_err(Failure::from),
        )
        .map_err(|error| match error {
            PngScanError::Truncated => skip_str(note!("the PNG image data is truncated").into()),
            PngScanError::Corrupt => skip_str(note!("the PNG image data is corrupt").into()),
            PngScanError::UnknownFilter(filter) => {
                skip_str(say!("the PNG file has the unknown row filter {}", filter))
            }
            PngScanError::PaletteIndexOutOfRange => {
                skip_str(note!("the PNG file uses a color outside its palette").into())
            }
            PngScanError::Caller(failure) => failure,
        })
    }
}

#[inline(never)]
pub(super) fn parse_png_header(data: &[u8]) -> std::result::Result<PngHeader, Failure> {
    let width = be32(data, 0).unwrap_or(0);
    let height = be32(data, 4).unwrap_or(0);
    check_input_dimensions(width, height)?;
    PngHeader::parse(data).map_err(|error| match error {
        PngHeaderError::InvalidLength => {
            skip_str(note!("the PNG file has an invalid header chunk").into())
        }
        PngHeaderError::ZeroDimensions => skip_str(note!("the image has no pixels").into()),
        PngHeaderError::UnsupportedCompressionOrFilter => {
            skip_str(note!("the PNG file uses an unknown compression or filter method").into())
        }
        PngHeaderError::UnsupportedInterlace(interlace) => skip_str(say!(
            "the PNG file uses an unknown interlace method {}",
            interlace
        )),
        PngHeaderError::UnsupportedColorDepth { color_type, depth } => skip_str(say!(
            "the PNG file has color type {} with bit depth {}",
            color_type,
            depth
        )),
    })
}

/// Returns the initial buffer size for decompressed data. A truncated or
/// corrupt file stops early, so the buffer does not reserve `expected`
/// bytes before the data is there.
pub(super) fn inflate_reserve(compressed: usize, expected: usize) -> usize {
    expected
        .min(compressed.saturating_mul(4))
        .min(INFLATE_RESERVE)
}
