//! The operators of a page or a form, decoded in pieces.
use super::{
    inflate::{Inflate, WINDOW},
    *,
};

const PIECE: usize = 64 << 10;
const OPERATORS: &str = "b B b* B* BDC BI BMC BT BX c cm CS cs d d0 d1 Do DP EMC ET EX f F f* \
     G g gs h i J j K k l m M MP n q Q re RG rg ri s S SC sc SCN scn sh T* Tc Td TD Tf Tj TJ TL \
     Tm Tr Ts Tw Tz v w W W* y ' \"";

pub(super) enum Part<'a> {
    /// The bytes and the place of the first unread one.
    Whole(Cow<'a, [u8]>, usize),
    Packed(Inflate<'a>),
}

/// The joined streams of one page or form. Only the part in use is in memory.
pub(super) struct Text<'a> {
    streams: std::vec::IntoIter<usize>,
    part: Option<Part<'a>>,
    buffer: Vec<u8>,
    /// The operators before this place are done.
    pub done: usize,
    /// The buffer holds the end of the last stream.
    pub ended: bool,
}

impl<'a> Text<'a> {
    pub fn new(streams: Vec<usize>) -> Self {
        Self {
            streams: streams.into_iter(),
            part: None,
            buffer: Vec::new(),
            done: 0,
            ended: false,
        }
    }

    pub fn unread(&self) -> &[u8] {
        &self.buffer[self.done..]
    }

    /// Some writers continue a string in the next stream. Other tokens end with theirs.
    fn splits_a_string(&self) -> bool {
        let mut t = Tokens(self.unread());
        while t.more() {
            match t.pop() {
                Ok(b"BI") => return false,
                Ok(_) => {}
                Err(_) => return true,
            }
        }
        false
    }

    /// Decode at least as much as is still unread, or the rest of the stream.
    pub fn fill(&mut self, pdf: &mut Pdf<'a>, f: &mut Fuel) -> Result<()> {
        let old = self.done.min(self.buffer.len().saturating_sub(WINDOW));
        self.buffer.drain(..old);
        self.done -= old;
        let space = self.buffer.capacity();
        if self.part.is_none() {
            let Some(id) = self.streams.next() else {
                self.ended = true;
                return Ok(());
            };
            if !self.splits_a_string() {
                self.buffer.push(b'\n');
            }
            self.part = Some(pdf.part(id, f)?);
        }
        let size = self.buffer.len();
        let goal = size + PIECE.max(size - self.done);
        let over = match &mut self.part {
            Some(Part::Whole(bytes, at)) => {
                let end = bytes.len().min(*at + goal - size);
                self.buffer.extend_from_slice(&bytes[*at..end]);
                *at = end;
                end == bytes.len()
            }
            Some(Part::Packed(data)) => {
                let over = data.read(&mut self.buffer, goal)?;
                pdf.count(self.buffer.len() - size)?;
                over
            }
            None => true,
        };
        if over {
            self.part = None;
            self.ended = self.streams.len() == 0;
        }
        f.reserve(self.buffer.capacity() - space)?;
        f.step(self.buffer.len() - size)?;
        Ok(())
    }
}

fn run_length(data: &[u8], samples: Option<usize>, f: &mut Fuel) -> Result<usize> {
    let mut left = samples.unwrap_or(usize::MAX);
    let mut surplus = None;
    let mut at = 0;
    loop {
        let count = *data.get(at).ok_or(Invalid)?;
        at += 1;
        if count == 128 {
            f.step(at)?;
            if let Some(start) = surplus {
                check(!data[start..at].windows(2).any(|pair| pair == b"EI"))?;
            }
            return Ok(at);
        }
        let (raw, decoded) = if count < 128 {
            let n = usize::from(count) + 1;
            (n, n)
        } else {
            (1, 257 - usize::from(count))
        };
        if left < decoded && surplus.is_none() {
            surplus = Some(if left == 0 {
                at - 1
            } else {
                at + left.min(raw)
            });
        }
        left = left.saturating_sub(decoded);
        at += raw;
    }
}

fn flate_samples(samples: Option<usize>, params: &[u8]) -> Result<Option<usize>> {
    let Some(samples) = samples else {
        return Ok(None);
    };
    let mut params = Tokens(params);
    params.take(b"[");
    let dict = params.value(0)?;
    if dict == b"null" {
        return Ok(Some(samples));
    }
    let value = |key: &[u8], default| get(dict, key)?.map_or(Ok(default), num);
    match value(b"/Predictor", 1)? {
        1 | 2 => Ok(Some(samples)),
        10..=15 => {
            // A PNG predictor adds one filter byte to each predictor row.
            let columns = value(b"/Columns", 1)?;
            let colors = value(b"/Colors", 1)?;
            let bits = value(b"/BitsPerComponent", 8)?;
            let row = columns
                .checked_mul(colors)
                .and_then(|n| n.checked_mul(bits))
                .ok_or(Invalid)?
                .div_ceil(8);
            check(row != 0)?;
            Ok(Some(
                samples.checked_add(samples.div_ceil(row)).ok_or(Invalid)?,
            ))
        }
        _ => Ok(None),
    }
}

fn lzw_length(data: &[u8], params: &[u8]) -> Result<usize> {
    let mut params = Tokens(params);
    params.take(b"[");
    let early = match params.value(0)? {
        b"null" => 1,
        dict => get(dict, b"/EarlyChange")?.map_or(Ok(1), num)?,
    };
    check(early <= 1)?;
    let (mut held, mut bits) = (0u32, 0);
    let (mut width, mut next) = (9, 257);
    for (at, &byte) in data.iter().enumerate() {
        held = (held << 8) | u32::from(byte);
        bits += 8;
        if bits < width {
            continue;
        }
        bits -= width;
        let code = (held >> bits) as usize & ((1 << width) - 1);
        match code {
            256 => (width, next) = (9, 257),
            257 => return Ok(at + 1),
            _ => {
                check(code <= next)?;
                next += 1;
                if width < 12 && next + early == 1 << width {
                    width += 1;
                }
            }
        }
    }
    Err(Invalid)
}

fn jpeg_length(data: &[u8]) -> Result<usize> {
    let mut rest = data.strip_prefix(b"\xff\xd8").ok_or(Invalid)?;
    let mut in_scan = false;
    let mut saw_scan = false;
    while !rest.is_empty() {
        if in_scan {
            let next = rest.iter().position(|&b| b == 0xff).ok_or(Invalid)?;
            rest = &rest[next..];
        }
        check(rest.starts_with(b"\xff"))?;
        while let Some(tail) = rest.strip_prefix(b"\xff") {
            rest = tail;
        }
        let (&marker, tail) = rest.split_first().ok_or(Invalid)?;
        rest = tail;
        match marker {
            0xd9 if saw_scan => return Ok(data.len() - rest.len()),
            0 | 0xd0..=0xd7 if in_scan => continue,
            0 | 0xd0..=0xd9 => return Err(Invalid),
            0x01 => continue,
            _ => {}
        }
        let len = usize::from(u16::from_be_bytes(*rest.first_chunk().ok_or(Invalid)?));
        check(len >= 2)?;
        let (segment, tail) = rest.split_at_checked(len).ok_or(Invalid)?;
        rest = tail;
        in_scan = marker == 0xda || (in_scan && marker == 0xdc);
        if marker == 0xda {
            let components = usize::from(*segment.get(2).ok_or(Invalid)?);
            check(components > 0 && len == 6 + 2 * components)?;
            saw_scan = true;
        }
    }
    Err(Invalid)
}

#[derive(Clone, Copy)]
struct Codes<'a>(&'a [u8], &'a [u8]);

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    byte: u8,
    left: u8,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<usize> {
        if self.left == 0 {
            self.byte = *self.data.get(self.at)?;
            self.at += 1;
            if self.byte == 0xff {
                (*self.data.get(self.at)? == 0).then_some(())?;
                self.at += 1;
            }
            self.left = 8;
        }
        self.left -= 1;
        Some(usize::from(self.byte >> self.left & 1))
    }

    fn skip(&mut self, bits: u8) -> Option<()> {
        (0..bits).try_for_each(|_| self.bit().map(drop))
    }

    fn symbol(&mut self, codes: &Codes) -> Option<u8> {
        let (mut code, mut first, mut index) = (0, 0, 0);
        for &count in codes.0 {
            code = code << 1 | self.bit()?;
            let count = usize::from(count);
            if code < first + count {
                return codes.1.get(index + code - first).copied();
            }
            index += count;
            first = (first + count) << 1;
        }
        None
    }

    fn block(&mut self, dc: &Codes, ac: &Codes) -> Option<()> {
        let size = self.symbol(dc)?;
        self.skip(size)?;
        let mut k = 1;
        while k < 64 {
            let code = self.symbol(ac)?;
            match (code >> 4, code & 15) {
                (15, 0) => k += 16,
                (0, 0) => break,
                (_, 0 | 11..) => return None,
                (run, size) => {
                    k += run + 1;
                    self.skip(size)?;
                }
            }
        }
        (k <= 64).then_some(())
    }
}

/// Viewers can stop at the last block of a single sequential scan, before EOI.
fn jpeg_read(data: &[u8], size: [usize; 3]) -> Option<usize> {
    let mut at = 2;
    let mut covered = 0u8;
    let mut quant = [0; 4];
    let mut codes = [const { None }; 8];
    let mut interval = 0;
    let mut frame: Option<(bool, &[u8])> = None;
    loop {
        (*data.get(at)? == 0xff).then_some(())?;
        while data.get(at + 1)? == &0xff {
            at += 1;
        }
        let marker = data[at + 1];
        at += 2;
        if marker == 0xd9 {
            return (covered.count_ones() as usize == size[2]).then_some(at);
        }
        let len = usize::from(u16::from_be_bytes(*data.get(at..)?.first_chunk()?));
        let end = at.checked_add(len)?;
        let mut segment = data.get(at + 2..end)?;
        at = end;
        match marker {
            0xe0..=0xef | 0xfe => {}
            0xdd => interval = usize::from(u16::from_be_bytes(segment.try_into().ok()?)),
            0xdb if !segment.is_empty() => {
                while let Some((&id, rest)) = segment.split_first() {
                    (id >> 4 <= 1).then_some(())?;
                    let width = usize::from(id >> 4) + 1;
                    *quant.get_mut(usize::from(id & 15))? = width;
                    let (values, tail) = rest.split_at_checked(64 * width)?;
                    values
                        .chunks_exact(width)
                        .all(|v| v.iter().any(|&x| x != 0))
                        .then_some(())?;
                    segment = tail;
                }
            }
            0xc4 if !segment.is_empty() => {
                while let Some((&id, rest)) = segment.split_first() {
                    (id & 0xec == 0).then_some(())?;
                    let (counts, rest) = rest.split_at_checked(16)?;
                    let total = counts.iter().map(|&n| usize::from(n)).sum();
                    let (symbols, rest) = rest.split_at_checked(total)?;
                    let free = counts
                        .iter()
                        .try_fold(1usize, |n, &c| (2 * n).checked_sub(c.into()));
                    ((1..=256).contains(&total) && free? > 0).then_some(())?;
                    let mut seen = [false; 256];
                    for &symbol in symbols {
                        let valid = if id < 4 {
                            symbol <= 11
                        } else {
                            symbol & 15 <= 10
                        };
                        let used = &mut seen[usize::from(symbol)];
                        (valid && !*used).then_some(())?;
                        *used = true;
                    }
                    codes[usize::from(id >> 4) * 4 + usize::from(id & 3)] =
                        Some(Codes(counts, symbols));
                    segment = rest;
                }
            }
            0xc0 | 0xc2 if frame.is_none() => {
                let (head, parts) = segment.split_at_checked(6)?;
                let n = usize::from(head[5]);
                let pair = |i| usize::from(u16::from_be_bytes([head[i], head[i + 1]]));
                (size[0] != 0 && size[1] != 0 && head[0] == 8 && [pair(3), pair(1), n] == size)
                    .then_some(())?;
                (matches!(n, 1 | 3 | 4) && parts.len() == 3 * n).then_some(())?;
                for (i, part) in parts.chunks(3).enumerate() {
                    let sizes = [part[1] >> 4, part[1] & 15];
                    let new = parts.chunks(3).take(i).all(|p| p[0] != part[0]);
                    (new && sizes.iter().all(|s| (1..=4).contains(s)) && part[2] < 4)
                        .then_some(())?;
                }
                frame = Some((marker == 0xc2, parts));
            }
            0xda => {
                let (progressive, parts) = frame?;
                let (&n, rest) = segment.split_first()?;
                (n > 0 && usize::from(n) <= size[2]).then_some(())?;
                let (picks, tail) = rest.split_at_checked(2 * usize::from(n))?;
                let &[from, to, step] = tail else { return None };
                let (high, low) = (step >> 4, step & 15);
                let mut entries = [(0, None, None); 4];
                let scan = entries.get_mut(..usize::from(n))?;
                let mut selected = 0u8;
                for (i, pick) in picks.chunks(2).enumerate() {
                    let (index, part) =
                        parts.chunks(3).enumerate().find(|(_, p)| p[0] == pick[0])?;
                    let bit = 1 << index;
                    let width = quant[usize::from(part[2])];
                    (selected & bit == 0 && (width == 1 || progressive && width == 2))
                        .then_some(())?;
                    selected |= bit;
                    let (d, a) = (usize::from(pick[1] >> 4), usize::from(pick[1] & 15));
                    let tables = if progressive { 4 } else { 2 };
                    (d < tables && a < tables).then_some(())?;
                    let (dc, ac) = (codes[d], codes[4 + a]);
                    if !progressive || (from == 0 && high == 0) {
                        dc?;
                    }
                    if !progressive {
                        ac?.1
                            .iter()
                            .all(|&s| s & 15 != 0 || matches!(s, 0 | 0xf0))
                            .then_some(())?;
                    } else if from > 0 {
                        ac?;
                    }
                    scan[i] = (part[1], dc, ac);
                }
                if !progressive || (from == 0 && high == 0) {
                    (covered & selected == 0).then_some(())?;
                    covered |= selected;
                } else {
                    (covered & selected == selected).then_some(())?;
                }
                let blocks = |s: u8| usize::from(s >> 4) * usize::from(s & 15);
                let unit = if n == 1 {
                    1
                } else {
                    scan.iter().map(|s| blocks(s.0)).sum::<usize>()
                };
                (unit <= 10).then_some(())?;
                if progressive {
                    let band = if from == 0 {
                        to == 0
                    } else {
                        n == 1 && from <= to && to < 64
                    };
                    (band && low <= 13 && (high == 0 || high == low + 1)).then_some(())?;
                } else {
                    (tail == [0, 63, 0]).then_some(())?;
                }
                let most = |f: fn(u8) -> u8| parts.chunks(3).map(|p| usize::from(f(p[1]))).max();
                let (wide, tall) = (most(|s| s >> 4)?, most(|s| s & 15)?);
                let (across, down) = if n == 1 {
                    (usize::from(scan[0].0 >> 4), usize::from(scan[0].0 & 15))
                } else {
                    (1, 1)
                };
                let units = size[0]
                    .checked_mul(across)?
                    .div_ceil(8 * wide)
                    .checked_mul(size[1].checked_mul(down)?.div_ceil(8 * tall))?;
                if !progressive && usize::from(n) == size[2] {
                    // Each block needs at least one DC bit and one AC bit.
                    let count = units.checked_mul(unit)?;
                    (count <= index::DECODED_BYTES / 64 && count.div_ceil(4) <= data.len() - at)
                        .then_some(())?;
                    let mut bits = Bits {
                        data,
                        at,
                        byte: 0,
                        left: 0,
                    };
                    for i in 0..units {
                        if interval > 0 && i > 0 && i % interval == 0 {
                            let mark = 0xd0 + ((i / interval - 1) % 8) as u8;
                            while data.get(bits.at..bits.at + 2)? == [0xff, 0xff] {
                                bits.at += 1;
                            }
                            (data.get(bits.at..bits.at + 2)? == [0xff, mark]).then_some(())?;
                            bits.at += 2;
                            bits.left = 0;
                        }
                        for (s, dc, ac) in scan.iter() {
                            for _ in 0..if n == 1 { 1 } else { blocks(*s) } {
                                bits.block(dc.as_ref()?, ac.as_ref()?)?;
                            }
                        }
                    }
                    let ends = data.get(bits.at)? == &0xff && data.get(bits.at + 1)? != &0;
                    return ends.then_some(bits.at);
                }
                // PDFium stops at a restart marker that is missing or out of order.
                let mut restarts = 0;
                while data.get(at)? != &0xff || matches!(data.get(at + 1)?, 0 | 0xd0..=0xd7) {
                    if data[at] == 0xff && data[at + 1] != 0 {
                        (data[at + 1] == 0xd0 + (restarts % 8) as u8).then_some(())?;
                        restarts += 1;
                    }
                    at += 1;
                }
                let due = units.checked_sub(1)?.checked_div(interval).unwrap_or(0);
                (restarts == due).then_some(())?;
            }
            _ => return None,
        }
    }
}

enum ImageLength {
    Measured(usize),
    Declared(usize),
    Unknown,
}

fn image_key(key: Cow<'_, [u8]>) -> Cow<'_, [u8]> {
    match key.as_ref() {
        b"/Width" => Cow::Borrowed(b"/W"),
        b"/Height" => Cow::Borrowed(b"/H"),
        b"/BitsPerComponent" => Cow::Borrowed(b"/BPC"),
        b"/ColorSpace" => Cow::Borrowed(b"/CS"),
        b"/Filter" => Cow::Borrowed(b"/F"),
        b"/DecodeParms" => Cow::Borrowed(b"/DP"),
        b"/ImageMask" => Cow::Borrowed(b"/IM"),
        b"/Decode" => Cow::Borrowed(b"/D"),
        b"/Interpolate" => Cow::Borrowed(b"/I"),
        b"/Length" => Cow::Borrowed(b"/L"),
        _ => key,
    }
}

fn image_length(t: &mut Tokens<'_>, f: &mut Fuel) -> Result<ImageLength> {
    let (mut width, mut height, mut bits, mut channels) = (0, 0, 0, 0);
    let (mut filter, mut declared, mut mask) = (None, None, false);
    let mut params = b"null".as_slice();
    let mut seen = BTreeSet::new();
    let mut entries = 0;
    let mut single_filter = true;
    while !t.take(b"ID") {
        if entries >= 4096 {
            return Err(Limit);
        }
        entries += 1;
        let key = image_key(name(t.pop()?)?);
        let value = t.value(0)?;
        match key.as_ref() {
            b"/W" => width = num(value)?,
            b"/H" => height = num(value)?,
            b"/BPC" => bits = num(value)?,
            b"/IM" => mask = value == b"true",
            b"/L" => declared = Some(num(value)?),
            b"/DP" => params = value,
            b"/F" if value != b"null" => {
                let mut filters = Tokens(value);
                filters.take(b"[");
                filter = Some(name(filters.pop()?)?);
                single_filter = !filters.more() || filters.take(b"]");
            }
            b"/CS" => {
                let mut space = Tokens(value);
                space.take(b"[");
                channels = match name(space.pop()?)?.as_ref() {
                    b"/G" | b"/DeviceGray" | b"/I" | b"/Indexed" => 1,
                    b"/RGB" | b"/DeviceRGB" => 3,
                    b"/CMYK" | b"/DeviceCMYK" => 4,
                    _ => 0,
                };
            }
            _ => {}
        }
        check(seen.insert(key))?;
    }
    check(t.0.first().is_some_and(|&b| white(b)))?;
    t.0 = t.0.strip_prefix(b"\r\n").unwrap_or(&t.0[1..]);
    if mask {
        bits = 1;
        channels = 1;
    }
    let samples = if single_filter && channels != 0 && bits != 0 && width != 0 && height != 0 {
        let row = width
            .checked_mul(channels)
            .and_then(|n| n.checked_mul(bits))
            .ok_or(Invalid)?;
        Some(row.div_ceil(8).checked_mul(height).ok_or(Invalid)?)
    } else {
        None
    };
    let data = t.0;
    // The first filter in decoding order delimits the encoded bytes.
    let measured = match filter.as_deref() {
        Some(b"/A85" | b"/ASCII85Decode") => {
            Some(data.windows(2).position(|b| b == b"~>").ok_or(Invalid)? + 2)
        }
        Some(b"/AHx" | b"/ASCIIHexDecode") => {
            Some(data.iter().position(|&b| b == b'>').ok_or(Invalid)? + 1)
        }
        Some(b"/Fl" | b"/FlateDecode") => {
            Some(Inflate::new(data)?.inline_length(flate_samples(samples, params)?, f)?)
        }
        Some(b"/RL" | b"/RunLengthDecode") => Some(run_length(data, samples, f)?),
        Some(b"/LZW" | b"/LZWDecode") => Some(lzw_length(data, params)?),
        Some(b"/DCT" | b"/DCTDecode") => {
            let end = jpeg_length(data)?;
            let jpeg = &data[..end];
            if let Some(last) = jpeg.windows(2).rposition(|p| p == b"EI") {
                check(single_filter && bits == 8)?;
                f.step(end.checked_mul(8).ok_or(Limit)?)?;
                let read = jpeg_read(jpeg, [width, height, channels]).ok_or(Invalid)?;
                check(last + 2 <= read)?;
            }
            let len = declared.unwrap_or(end);
            check(
                data.get(end..len)
                    .is_some_and(|pad| pad.iter().all(|&b| white(b))),
            )?;
            Some(len)
        }
        None => samples,
        _ => None,
    };
    if let Some(len) = measured {
        check(declared.is_none_or(|n| n == len))?;
        Ok(ImageLength::Measured(len))
    } else {
        Ok(declared.map_or(ImageLength::Unknown, ImageLength::Declared))
    }
}

fn resumes(t: &mut Tokens<'_>, ended: bool, allow_eof: bool) -> Result<bool> {
    let mut operands = 0;
    while t.more() {
        let word = t.value(0)?;
        if t.0.is_empty() && !ended {
            return Ok(false);
        }
        if OPERATORS
            .split_ascii_whitespace()
            .any(|op| op.as_bytes() == word)
        {
            return Ok(true);
        }
        check(
            matches!(
                word[0],
                b'/' | b'0'..=b'9' | b'+' | b'-' | b'.' | b'[' | b'(' | b'<'
            ) || matches!(word, b"true" | b"false" | b"null"),
        )?;
        operands += 1;
        if operands > 4096 {
            return Err(Limit);
        }
    }
    check(!ended || allow_eof && operands == 0)?;
    Ok(ended)
}

pub(super) fn skip_image(
    t: &mut Tokens<'_>,
    ended: bool,
    in_text: bool,
    f: &mut Fuel,
) -> Result<bool> {
    let length = match image_length(t, f) {
        Err(Invalid) if !ended => return Ok(false),
        result => result?,
    };
    if !matches!(length, ImageLength::Measured(_)) {
        check(!in_text)?;
    }
    let rest = match length {
        ImageLength::Measured(len) | ImageLength::Declared(len) => {
            let Some((data, mut rest)) = t.0.split_at_checked(len) else {
                return if ended { Err(Invalid) } else { Ok(false) };
            };
            if matches!(length, ImageLength::Declared(_)) {
                check(!data.windows(2).any(|pair| pair == b"EI"))?;
            }
            while rest.first().is_some_and(|&b| white(b)) {
                rest = &rest[1..];
            }
            if !ended && b"EI".starts_with(rest) {
                return Ok(false);
            }
            rest.strip_prefix(b"EI").ok_or(Invalid)?
        }
        ImageLength::Unknown => {
            let Some(at) = t.0.windows(2).position(|pair| pair == b"EI") else {
                return if ended { Err(Invalid) } else { Ok(false) };
            };
            check(at > 0 && white(t.0[at - 1]))?;
            let rest = &t.0[at + 2..];
            check(rest.first().is_none_or(|&b| delimiter(b)))?;
            check(!t.0[..at].windows(2).enumerate().any(|(i, pair)| {
                pair == b"BI" && (i == 0 || white(t.0[i - 1])) && delimiter(t.0[i + 2])
            }))?;
            rest
        }
    };
    t.0 = rest;
    let mut probe = *t;
    let result = resumes(&mut probe, ended, !matches!(length, ImageLength::Unknown));
    f.step(rest.len() - probe.0.len())?;
    match result {
        Err(Invalid) if !ended => Ok(false),
        result => result,
    }
}
