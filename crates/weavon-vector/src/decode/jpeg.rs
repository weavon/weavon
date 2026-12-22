const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Progressive files from common encoders have about 10 scans.
const MAX_SCANS: usize = 100;

/// The largest point transform that the standard permits.
const MAX_SHIFT: u8 = 13;

/// The number of blocks between two calls of `Request::keep_going`.
const CHECK_INTERVAL: usize = 4096;

type Block = [i16; 64];

/// The codes of one length. The index of a code in `Huffman::symbols` is
/// `code + offset`.
#[derive(Clone, Copy, Default)]
struct CodeLength {
    end: i32,
    offset: i32,
}

#[derive(Default)]
struct Huffman {
    lengths: [CodeLength; 16],
    symbols: Vec<u8>,
}

struct Component {
    id: u8,
    h: usize,
    v: usize,
    table: usize,
    columns: usize,
    rows: usize,
    blocks: Vec<Block>,
}

struct Frame {
    width: usize,
    height: usize,
    max_h: usize,
    max_v: usize,
    progressive: bool,
    components: Vec<Component>,
}

#[derive(Default)]
struct Tables {
    quantization: [Option<[u16; 64]>; 4],
    huffman: [Huffman; 8],
    restart_interval: usize,
    adobe_transform: Option<u8>,
}

/// The limits of one decode, and the form of its result.
pub(super) struct Request<'a> {
    /// The largest number of bytes of the samples in the result.
    pub(super) max_output: usize,
    /// The largest number of bytes of all buffers at one time.
    pub(super) max_peak: usize,
    /// Each pixel has 4 samples in place of 1 or 3.
    pub(super) rgba: bool,
    /// Returns `false` when the decode must stop.
    pub(super) keep_going: &'a dyn Fn() -> bool,
}

impl Request<'_> {
    fn channels(&self, components: usize) -> usize {
        match components {
            _ if self.rgba => 4,
            1 => 1,
            _ => 3,
        }
    }
}

/// The pixels of a JPEG file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JpegSamples {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The samples of one pixel: 1 for a gray file, else 3 for RGB.
    pub channels: usize,
    /// The samples, from the top row.
    pub data: Vec<u8>,
}

/// Decodes a baseline or progressive JPEG file, also a CMYK or YCCK file.
///
/// The buffers of the decode need at most `max_peak` bytes. Returns `None` for
/// a file that is damaged or too large, and when `keep_going` returns `false`.
pub fn decode_jpeg(
    bytes: &[u8],
    max_peak: usize,
    keep_going: &dyn Fn() -> bool,
) -> Option<JpegSamples> {
    decode(
        bytes,
        &Request {
            max_output: max_peak,
            max_peak,
            rgba: false,
            keep_going,
        },
    )
}

pub(super) fn decode(bytes: &[u8], request: &Request<'_>) -> Option<JpegSamples> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut tables = Tables::default();
    let mut frame: Option<Frame> = None;
    let mut scans = 0;
    let mut pos = 2;
    // Many files end without an end marker, so the end of the data ends the image too.
    while let Some(pair) = bytes.get(pos..pos + 2) {
        let &[0xFF, marker] = pair else {
            pos += 1;
            continue;
        };
        pos += if marker == 0xFF { 1 } else { 2 };
        if matches!(marker, 0 | 1 | 0xD0..=0xD8 | 0xFF) {
            continue;
        }
        if marker == 0xD9 {
            break;
        }
        let length = usize::from(u16::from_be_bytes(*bytes.get(pos..)?.first_chunk()?));
        let segment = bytes.get(pos + 2..pos + length)?;
        pos += length;
        match marker {
            0xDB => tables.read_quantization(segment)?,
            0xC4 => tables.read_huffman(segment)?,
            0xDD => {
                tables.restart_interval = u16::from_be_bytes(*segment.first_chunk()?).into();
            }
            0xEE if segment.starts_with(b"Adobe") => {
                tables.adobe_transform = segment.get(11).copied();
            }
            0xC0..=0xC2 if frame.is_none() => {
                frame = Some(Frame::read(segment, marker == 0xC2, request)?);
            }
            0xDA if scans < MAX_SCANS => {
                scans += 1;
                pos = frame
                    .as_mut()?
                    .read_scan(&tables, segment, bytes, pos, request)?;
            }
            0xC0..=0xCF | 0xDA => return None,
            _ => {}
        }
    }
    let frame = frame.filter(|_| scans > 0)?;
    frame.into_samples(&tables, request)
}

impl Tables {
    fn read_quantization(&mut self, mut segment: &[u8]) -> Option<()> {
        while let Some((&info, rest)) = segment.split_first() {
            let bytes = if info >> 4 == 0 { 1 } else { 2 };
            let (values, tail) = rest.split_at_checked(64 * bytes)?;
            let mut table = [0; 64];
            for (value, place) in values.chunks_exact(bytes).zip(ZIGZAG) {
                let value = value.iter().fold(0, |sum, b| (sum << 8) | u16::from(*b));
                *table.get_mut(usize::from(place))? = value;
            }
            *self.quantization.get_mut(usize::from(info & 15))? = Some(table);
            segment = tail;
        }
        Some(())
    }

    fn read_huffman(&mut self, mut segment: &[u8]) -> Option<()> {
        while let Some((&info, rest)) = segment.split_first() {
            let (counts, rest) = rest.split_first_chunk::<16>()?;
            let total = counts.iter().map(|count| usize::from(*count)).sum();
            let (symbols, tail) = rest.split_at_checked(total)?;
            let (mut code, mut index) = (0_i32, 0);
            let mut lengths = [CodeLength::default(); 16];
            for (slot, count) in lengths.iter_mut().zip(counts) {
                let first = code;
                code += i32::from(*count);
                *slot = CodeLength {
                    end: code,
                    offset: index - first,
                };
                index += i32::from(*count);
                code <<= 1;
            }
            if info & 0xEC != 0 {
                return None;
            }
            let place = usize::from(info >> 4) * 4 + usize::from(info & 3);
            *self.huffman.get_mut(place)? = Huffman {
                lengths,
                symbols: symbols.to_vec(),
            };
            segment = tail;
        }
        Some(())
    }
}

struct Bits<'a> {
    bytes: &'a [u8],
    pos: usize,
    byte: u8,
    left: u8,
}

impl Bits<'_> {
    fn bit(&mut self) -> i32 {
        if self.left == 0 {
            self.left = 8;
            self.byte = match self.bytes.get(self.pos..) {
                Some([0xFF, 0, ..]) => {
                    self.pos += 2;
                    0xFF
                }
                Some([byte, ..]) if *byte != 0xFF => {
                    self.pos += 1;
                    *byte
                }
                _ => 0,
            };
        }
        self.left -= 1;
        i32::from(self.byte >> self.left & 1)
    }

    fn bits(&mut self, count: u8) -> i32 {
        (0..count).fold(0, |value, _| (value << 1) | self.bit())
    }

    fn signed(&mut self, size: u8) -> i32 {
        let value = self.bits(size);
        if size > 0 && value < 1 << (size - 1) {
            value - (1 << size) + 1
        } else {
            value
        }
    }

    fn symbol(&mut self, table: &Huffman) -> Option<u8> {
        let mut code = 0;
        for CodeLength { end, offset } in table.lengths {
            code = (code << 1) | self.bit();
            if code < end {
                let index = usize::try_from(code + offset).ok()?;
                return table.symbols.get(index).copied();
            }
        }
        None
    }

    fn restart(&mut self) {
        self.left = 0;
        while let Some([first, second, ..]) = self.bytes.get(self.pos..) {
            match (first, second) {
                (0xFF, 0xD0..=0xD7) => {
                    self.pos += 2;
                    return;
                }
                (0xFF, 1..=0xFE) => return,
                _ => self.pos += 1,
            }
        }
    }
}

struct Scan<'a> {
    bits: Bits<'a>,
    progressive: bool,
    from: usize,
    to: usize,
    refines: bool,
    shift: u8,
    empty_blocks: i32,
}

impl Frame {
    fn read(segment: &[u8], progressive: bool, request: &Request<'_>) -> Option<Self> {
        let (&[8, h1, h0, w1, w0, count], specs) = segment.split_first_chunk::<6>()? else {
            return None;
        };
        let width = usize::from(u16::from_be_bytes([w1, w0]));
        let height = usize::from(u16::from_be_bytes([h1, h0]));
        if !matches!(count, 1 | 3 | 4) || width * height == 0 {
            return None;
        }
        let mut components = Vec::new();
        for &[id, factors, table] in specs.as_chunks::<3>().0.iter().take(count.into()) {
            let (h, v) = (usize::from(factors >> 4), usize::from(factors & 15));
            if !((1..=4).contains(&h) && (1..=4).contains(&v)) {
                return None;
            }
            components.push(Component {
                id,
                h,
                v,
                table: table.into(),
                columns: 0,
                rows: 0,
                blocks: Vec::new(),
            });
        }
        if components.len() != usize::from(count) {
            return None;
        }
        let max_h = components.iter().map(|c| c.h).max()?;
        let max_v = components.iter().map(|c| c.v).max()?;
        let mut total = 0;
        for component in &mut components {
            component.columns = width.div_ceil(8 * max_h) * component.h;
            component.rows = height.div_ceil(8 * max_v) * component.v;
            total += component.columns * component.rows;
        }
        let output = (width * height).saturating_mul(request.channels(components.len()));
        let blocks = total.saturating_mul(size_of::<Block>());
        let peak = total.saturating_mul(64).saturating_add(output.max(blocks));
        if output > request.max_output || peak > request.max_peak {
            return None;
        }
        for component in &mut components {
            component.blocks = vec![[0; 64]; component.columns * component.rows];
        }
        Some(Self {
            width,
            height,
            max_h,
            max_v,
            progressive,
            components,
        })
    }

    fn read_scan(
        &mut self,
        tables: &Tables,
        segment: &[u8],
        bytes: &[u8],
        pos: usize,
        request: &Request<'_>,
    ) -> Option<usize> {
        let (&count, rest) = segment.split_first()?;
        let (specs, rest) = rest.split_at_checked(usize::from(count) * 2)?;
        let &[from, to, approximation] = rest.first_chunk::<3>()?;
        if approximation & 15 > MAX_SHIFT {
            return None;
        }
        let mut parts = Vec::new();
        for &[id, selectors] in specs.as_chunks::<2>().0 {
            let index = self.components.iter().position(|c| c.id == id)?;
            let dc = tables.huffman.get(usize::from(selectors >> 4 & 3))?;
            let ac = tables.huffman.get(4 + usize::from(selectors & 3))?;
            parts.push((index, dc, ac, 0_i32));
        }
        let mut scan = Scan {
            bits: Bits {
                bytes,
                pos,
                byte: 0,
                left: 0,
            },
            progressive: self.progressive,
            from: usize::from(from),
            to: usize::from(to).min(63),
            refines: approximation >> 4 != 0,
            shift: approximation & 15,
            empty_blocks: 0,
        };
        let single = parts.len() == 1;
        let (across, down) = match parts.first() {
            Some(&(index, ..)) if single => {
                let part = self.components.get(index)?;
                (
                    (self.width * part.h).div_ceil(8 * self.max_h),
                    (self.height * part.v).div_ceil(8 * self.max_v),
                )
            }
            _ => (
                self.width.div_ceil(8 * self.max_h),
                self.height.div_ceil(8 * self.max_v),
            ),
        };
        for unit in 0..across * down {
            if unit % CHECK_INTERVAL == 0 && !(request.keep_going)() {
                return None;
            }
            if tables.restart_interval > 0 && unit > 0 && unit % tables.restart_interval == 0 {
                scan.bits.restart();
                scan.empty_blocks = 0;
                for part in &mut parts {
                    part.3 = 0;
                }
            }
            for (index, dc, ac, predictor) in &mut parts {
                let part = self.components.get_mut(*index)?;
                let (h, v) = if single { (1, 1) } else { (part.h, part.v) };
                for place in 0..h * v {
                    let column = unit % across * h + place % h;
                    let row = unit / across * v + place / h;
                    let block = part.blocks.get_mut(row * part.columns + column)?;
                    scan.read_block(block, dc, ac, predictor)?;
                }
            }
        }
        Some(scan.bits.pos)
    }

    fn into_samples(mut self, tables: &Tables, request: &Request<'_>) -> Option<JpegSamples> {
        let mut cosines = [[0.0; 8]; 8];
        for (u, row) in cosines.iter_mut().enumerate() {
            let scale = if u == 0 { 0.125_f32.sqrt() } else { 0.5 };
            for (x, cosine) in row.iter_mut().enumerate() {
                let angle = ((2 * x + 1) * u) as f32 * std::f32::consts::PI / 16.0;
                *cosine = scale * angle.cos();
            }
        }
        let mut planes = Vec::new();
        for component in &mut self.components {
            let table = tables.quantization.get(component.table)?.as_ref()?;
            let stride = component.columns * 8;
            let mut plane = vec![0; stride * component.rows * 8];
            for (index, block) in std::mem::take(&mut component.blocks).iter().enumerate() {
                if index % CHECK_INTERVAL == 0 && !(request.keep_going)() {
                    return None;
                }
                let start = index / component.columns * 8 * stride + index % component.columns * 8;
                let samples = inverse_dct(block, table, &cosines);
                for (row, line) in samples.as_chunks::<8>().0.iter().enumerate() {
                    let at = start + row * stride;
                    plane.get_mut(at..at + 8)?.copy_from_slice(line);
                }
            }
            planes.push((component.h, component.v, stride, plane));
        }
        let channels = request.channels(planes.len());
        let mut data = vec![0; self.width * self.height * channels];
        for (index, pixel) in data.chunks_exact_mut(channels).enumerate() {
            let (x, y) = (index % self.width, index / self.width);
            let mut samples = [0; 4];
            for (sample, (h, v, stride, plane)) in samples.iter_mut().zip(&planes) {
                let at = y * v / self.max_v * stride + x * h / self.max_h;
                *sample = *plane.get(at)?;
            }
            let rgba = to_rgba(samples, planes.len(), tables.adobe_transform);
            pixel.copy_from_slice(rgba.get(..channels)?);
        }
        Some(JpegSamples {
            width: self.width as u32,
            height: self.height as u32,
            channels,
            data,
        })
    }
}

impl Scan<'_> {
    fn read_block(
        &mut self,
        block: &mut Block,
        dc: &Huffman,
        ac: &Huffman,
        predictor: &mut i32,
    ) -> Option<()> {
        let step = 1 << self.shift;
        let mut at = self.from;
        if at == 0 {
            let first = block.first_mut()?;
            if self.refines {
                *first |= (self.bits.bit() * step) as i16;
            } else {
                let size = self.bits.symbol(dc).filter(|size| *size < 16)?;
                *predictor = predictor.wrapping_add(self.bits.signed(size));
                *first = predictor.wrapping_mul(step) as i16;
            }
            if self.progressive {
                return Some(());
            }
            at = 1;
        }
        let to = if self.progressive { self.to } else { 63 };
        while at <= to && self.empty_blocks == 0 {
            let symbol = self.bits.symbol(ac)?;
            let (mut run, size) = (symbol >> 4, symbol & 15);
            let mut value = 0;
            if size > 0 {
                value = self.bits.signed(if self.refines { 1 } else { size }) * step;
            } else if run < 15 {
                self.empty_blocks = (1 << run) + self.bits.bits(run);
                break;
            }
            while at <= to {
                let coefficient = block.get_mut(usize::from(*ZIGZAG.get(at)?))?;
                at += 1;
                if self.refines && *coefficient != 0 {
                    self.bits.refine(coefficient, step);
                } else if run == 0 {
                    *coefficient = value as i16;
                    break;
                } else {
                    run -= 1;
                }
            }
        }
        if self.empty_blocks > 0 {
            self.empty_blocks -= 1;
            while self.refines && at <= to {
                let coefficient = block.get_mut(usize::from(*ZIGZAG.get(at)?))?;
                if *coefficient != 0 {
                    self.bits.refine(coefficient, step);
                }
                at += 1;
            }
        }
        Some(())
    }
}

impl Bits<'_> {
    fn refine(&mut self, coefficient: &mut i16, step: i32) {
        if self.bit() != 0 {
            let step = step as i16 * coefficient.signum();
            *coefficient = coefficient.wrapping_add(step);
        }
    }
}

fn inverse_dct(block: &Block, table: &[u16; 64], cosines: &[[f32; 8]; 8]) -> [u8; 64] {
    let mut columns = [[0.0_f32; 8]; 8];
    let rows = block
        .as_chunks::<8>()
        .0
        .iter()
        .zip(table.as_chunks::<8>().0);
    for ((coefficients, steps), basis) in rows.zip(cosines) {
        let mut line = [0.0_f32; 8];
        for ((coefficient, step), basis) in coefficients.iter().zip(steps).zip(cosines) {
            if *coefficient != 0 {
                let level = f32::from(*coefficient) * f32::from(*step);
                for (sample, cosine) in line.iter_mut().zip(basis) {
                    *sample += level * cosine;
                }
            }
        }
        for (column, level) in columns.iter_mut().zip(line) {
            for (sample, cosine) in column.iter_mut().zip(basis) {
                *sample += level * cosine;
            }
        }
    }
    let mut out = [0; 64];
    for (index, sample) in out.iter_mut().enumerate() {
        let level = columns
            .get(index % 8)
            .and_then(|column| column.get(index / 8));
        *sample = (level.copied().unwrap_or(0.0) + 128.0).round() as u8;
    }
    out
}

fn to_rgba([a, b, c, k]: [u8; 4], components: usize, adobe_transform: Option<u8>) -> [u8; 4] {
    let ycc = match components {
        1 => return [a, a, a, 255],
        3 => adobe_transform != Some(0),
        _ => adobe_transform == Some(2),
    };
    let mut rgb = [a, b, c];
    if ycc {
        let [y, cb, cr] = [f32::from(a), f32::from(b) - 128.0, f32::from(c) - 128.0];
        rgb = [
            y + 1.402 * cr,
            y - 0.344_136 * cb - 0.714_136 * cr,
            y + 1.772 * cb,
        ]
        .map(|v| v.round() as u8);
    }
    if components == 4 {
        // Adobe files store inverted CMY and K. The YCC transform inverts CMY again.
        let ink = |v: u8, inverted: bool| u16::from(if inverted { v } else { 255 - v });
        let adobe = adobe_transform.is_some();
        rgb = rgb.map(|v| ((ink(v, adobe && !ycc) * ink(k, adobe) + 127) / 255) as u8);
    }
    let [r, g, b] = rgb;
    [r, g, b, 255]
}
