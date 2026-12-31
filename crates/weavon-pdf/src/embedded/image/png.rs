use super::*;
use weavon_archive::gather::Put as _;
use weavon_ast::slicing::CopyExt as _;

// PNG.

pub(super) const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

pub(super) struct PngHeader {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) depth: u8,
    pub(super) color_type: u8,
    pub(super) interlace: u8,
}

impl PngHeader {
    pub(super) fn channels(&self) -> usize {
        match self.color_type {
            2 => 3,
            4 => 2,
            6 => 4,
            _ => 1,
        }
    }

    pub(super) fn row_stride(&self, width: usize) -> Option<usize> {
        let bits = self.channels() * usize::from(self.depth);
        width
            .checked_mul(bits)
            .and_then(|row_bits| row_bits.checked_add(7))
            .map(|row_bits| row_bits / 8)
    }

    /// The passes that have a pixel.
    fn passes(&self) -> Vec<Pass> {
        let steps: &[_] = if self.interlace == 0 {
            &ONE_PASS
        } else {
            &ADAM7_PASSES
        };
        let mut passes = Vec::with_capacity(steps.len());
        for steps in steps {
            let [first, top, step, row_step] = steps.map(usize::from);
            let width = (self.width as usize).saturating_sub(first).div_ceil(step);
            let height = (self.height as usize)
                .saturating_sub(top)
                .div_ceil(row_step);
            if width > 0 && height > 0 {
                passes.put(Pass {
                    first,
                    top,
                    step,
                    row_step,
                    width,
                    height,
                });
            }
        }
        passes
    }
}

/// The column and the row of the first pixel of each pass, and the distance
/// between two columns and between two rows.
const ADAM7_PASSES: [[u8; 4]; 7] = [
    [0, 0, 8, 8],
    [4, 0, 8, 8],
    [0, 4, 4, 8],
    [2, 0, 4, 4],
    [0, 2, 2, 4],
    [1, 0, 2, 2],
    [0, 1, 1, 2],
];

/// The one pass of an image without interlace.
const ONE_PASS: [[u8; 4]; 1] = [[0, 0, 1, 1]];

struct Pass {
    first: usize,
    top: usize,
    step: usize,
    row_step: usize,
    width: usize,
    height: usize,
}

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
        let mut raw_len = 0usize;
        for pass in header.passes() {
            let stride = header.row_stride(pass.width).ok_or_else(too_large)?;
            raw_len = stride
                .checked_add(1)
                .and_then(|row| row.checked_mul(pass.height))
                .and_then(|len| raw_len.checked_add(len))
                .ok_or_else(too_large)?;
        }
        let out_channels = if matches!(header.color_type, 2 | 3 | 6) {
            3
        } else {
            1
        };
        let has_alpha = matches!(header.color_type, 4 | 6) || transparency;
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
    weavon_vector::png::read_chunk(bytes, pos)
        .ok_or_else(|| skip_str(cold!("the PNG file has a truncated chunk").into()))
}

fn read_png_scanline(reader: &mut dyn Read, buf: &mut [u8]) -> std::result::Result<(), Failure> {
    let mut filled = 0usize;
    while filled < buf.len() {
        match reader.read(buf.at_mut(filled..)) {
            Ok(0) => return skip(note!("the PNG image data is truncated")),
            Ok(n) => filled += n,
            Err(_) => return skip(note!("the PNG image data is corrupt")),
        }
    }
    Ok(())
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
    let bits = header.channels() * usize::from(header.depth);
    let filter_step = (bits / 8).max(1);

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
        filter_step,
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
    filter_step: usize,
    color_len: usize,
    alpha_len: usize,
}

type Planes = (Vec<u8>, Vec<u8>);

/// The pixels of one row of a pass.
#[derive(Default)]
struct Row {
    /// The row in the image.
    y: usize,
    /// The column of the first pixel in the image.
    first: usize,
    /// The distance between two pixels in the image.
    step: usize,
    color: Vec<u8>,
    alpha: Vec<u8>,
}

impl Row {
    fn clear(&mut self) {
        self.color.clear();
        self.alpha.clear();
    }
}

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
    fn add(&mut self, start: usize, row: &mut Row, width: usize, dw: usize) {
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
        let mut row = Row::default();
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

    /// Appends the pixels of each row to `row`, then calls `visit`, which can
    /// take them.
    fn each_row(
        &self,
        reader: &mut dyn Read,
        context: &Context,
        row: &mut Row,
        visit: &mut dyn FnMut(&mut Row),
    ) -> std::result::Result<(), Failure> {
        for pass in self.header.passes() {
            (row.first, row.step) = (pass.first, pass.step);
            let stride = self.header.row_stride(pass.width).unwrap_or(0);
            let mut scanline = vec![0u8; stride + 1];
            let mut previous = vec![0u8; stride];
            for y in 0..pass.height {
                if y % 64 == 0 {
                    context.check_deadline()?;
                }
                read_png_scanline(reader, &mut scanline)?;
                let filter = scanline.copy_at(0);
                let current = scanline.at_mut(1..);
                let above = (y > 0).then_some(previous.as_slice());
                unfilter(filter, current, above, self.filter_step)?;
                convert_row(
                    current,
                    self.header,
                    pass.width,
                    self.palette,
                    self.transparency,
                    &mut row.color,
                    self.has_alpha.then_some(&mut row.alpha),
                )?;
                previous.copy_all(current);
                row.y = pass.top + y * pass.row_step;
                visit(row);
            }
        }
        Ok(())
    }
}

#[inline(never)]
pub(super) fn parse_png_header(data: &[u8]) -> std::result::Result<PngHeader, Failure> {
    let width = be32(data, 0).unwrap_or(0);
    let height = be32(data, 4).unwrap_or(0);
    let (depth, color_type, compression, filter, interlace) =
        (data[8], data[9], data[10], data[11], data[12]);
    check_input_dimensions(width, height)?;
    if compression != 0 || filter != 0 {
        return skip(note!(
            "the PNG file uses an unknown compression or filter method"
        ));
    }
    if interlace > 1 {
        return skip(say!(
            "the PNG file uses an unknown interlace method {}",
            interlace
        ));
    }
    let valid = match color_type {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        3 => matches!(depth, 1 | 2 | 4 | 8),
        2 | 4 | 6 => matches!(depth, 8 | 16),
        _ => false,
    };
    if !valid {
        return skip(say!(
            "the PNG file has color type {} with bit depth {}",
            color_type,
            depth
        ));
    }
    Ok(PngHeader {
        width,
        height,
        depth,
        color_type,
        interlace,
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

/// Reverses the PNG filter of one row in place.
pub(super) fn unfilter(
    filter: u8,
    current: &mut [u8],
    previous: Option<&[u8]>,
    step: usize,
) -> std::result::Result<(), Failure> {
    if weavon_core::shared::png::unfilter(filter, current, previous, step) {
        Ok(())
    } else {
        skip(say!("the PNG file has the unknown row filter {}", filter))
    }
}

/// Returns sample `index` of a row at the bit depth of the file.
pub(super) fn sample(row: &[u8], index: usize, depth: u8) -> u16 {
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

/// Scales a sample to 8 bits.
pub(super) fn to_8_bits(value: u16, depth: u8) -> u8 {
    match depth {
        16 => (value >> 8) as u8,
        8 => value as u8,
        _ => (u32::from(value) * 255)
            .checked_div((1u32 << depth.min(16)).saturating_sub(1))
            .unwrap_or(0) as u8,
    }
}

/// Appends the 8-bit color samples and the alpha samples of one row.
pub(super) fn convert_row(
    row: &[u8],
    header: &PngHeader,
    row_width: usize,
    palette: Option<&[u8]>,
    transparency: Option<&[u8]>,
    color: &mut Vec<u8>,
    mut alpha: Option<&mut Vec<u8>>,
) -> std::result::Result<(), Failure> {
    let depth = header.depth;
    let channels = header.channels();
    let key = |offset: usize| transparency.and_then(|data| be16(data, offset));
    for x in 0..row_width {
        let base = x * channels;
        let opacity = match header.color_type {
            0 => {
                let gray = sample(row, base, depth);
                color.push(to_8_bits(gray, depth));
                if key(0) == Some(gray) { 0 } else { 255 }
            }
            2 => {
                let rgb = [0, 1, 2].map(|channel| sample(row, base + channel, depth));
                color.extend(rgb.map(|value| to_8_bits(value, depth)));
                let keys = [key(0), key(2), key(4)];
                if keys.iter().zip(rgb).all(|(key, value)| *key == Some(value)) {
                    0
                } else {
                    255
                }
            }
            3 => {
                let index = usize::from(sample(row, base, depth));
                let entries = palette.unwrap_or_default();
                let Some(entry) = entries.get(index * 3..index * 3 + 3) else {
                    return skip(note!("the PNG file uses a color outside its palette"));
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
    Ok(())
}
