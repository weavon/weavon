#[derive(Clone, Copy)]
pub(crate) enum Stream {
    CopiedTables,
    Cmap,
    AdvanceDelta,
    EmptyGlyphBearing,
    ContourCounts,
    PointCounts,
    StepLowBytes,
    PointFlags,
    StepHighBytes,
    PartFlags,
    FirstPart,
    NextPart,
    PartX,
    PartY,
    Icc,
}

pub(crate) const STREAMS: usize = Stream::Icc as usize + 1;
pub(crate) const FONTS: usize = 3;
pub(crate) const COMPOSITE: u8 = 0xFF;
pub(crate) const TAGS: &[u8; 40] = b"OS/2cmapglyfheadhheahmtxlocamaxpnamepost";

/// The flags of a TrueType point. `SHORT` and `SAME` are for the x axis. The
/// next bit is for the y axis.
pub(crate) const SHORT: u8 = 0x02;
pub(crate) const REPEAT: u8 = 0x08;
pub(crate) const SAME: u8 = 0x10;
/// TrueType uses this bit for overlaps and reserves the next bit. The core
/// fonts set neither.
pub(crate) const NEGATIVE_LONG: u8 = 0x40;

/// The flags of a TrueType component.
pub(crate) const WORDS: u8 = 0x01;
pub(crate) const MORE_PARTS: u8 = 0x20;
/// TrueType uses these two bits for scales. The core fonts have no scale.
pub(crate) const USE_METRICS_HIGH: u8 = 0x40;
pub(crate) const AT_ORIGIN: u8 = 0x80;

/// The version and the three encoding records, less the last offset.
const CMAP_HEADER: &[u8; 24] = b"\0\0\0\x03\0\0\0\x03\0\0\0\x1c\0\x03\0\x01\0\0\0\x1c\0\x03\0\x0a";
const SFNT_HEADER: &[u8; 12] = b"\0\x01\0\0\0\x0a\0\x80\0\x03\0\x20";

#[derive(Clone, Copy, Default)]
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        let (&first, tail) = self.0.split_first()?;
        self.0 = tail;
        Some(first)
    }

    #[inline(never)]
    fn varint(&mut self) -> Option<usize> {
        let mut value = 0;
        let mut shift = 0;
        loop {
            let byte = self.u8()?;
            value |= usize::from(byte & 0x7F) << shift;
            if byte < 0x80 {
                return Some(value);
            }
            shift += 7;
        }
    }

    fn zigzag(&mut self) -> Option<i32> {
        let value = self.varint()? as i32;
        Some((value >> 1) ^ -(value & 1))
    }
}

struct Streams<'a>([Cursor<'a>; STREAMS]);

impl<'a> Streams<'a> {
    fn at(&mut self, stream: Stream) -> &mut Cursor<'a> {
        &mut self.0[stream as usize]
    }
}

#[inline(never)]
fn push_u16(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&(value as u16).to_be_bytes());
}

#[inline(never)]
fn push_u32(out: &mut Vec<u8>, value: usize) {
    out.extend_from_slice(&(value as u32).to_be_bytes());
}

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(
        *bytes.get(at..)?.first_chunk()?,
    )))
}

pub(crate) fn unpack(bundle: &[u8]) -> Option<[Vec<u8>; FONTS + 1]> {
    let mut rest = Cursor(bundle);
    let mut lengths = [0; STREAMS];
    for length in &mut lengths {
        *length = rest.varint()?;
    }
    let mut streams = Streams([Cursor::default(); STREAMS]);
    for (stream, length) in streams.0.iter_mut().zip(lengths) {
        stream.0 = rest.take(length)?;
    }
    let mut files = [const { Vec::new() }; FONTS + 1];
    for file in &mut files[..FONTS] {
        *file = font(&mut streams)?;
    }
    files[FONTS] = streams.at(Stream::Icc).0.to_vec();
    Some(files)
}

fn font(s: &mut Streams<'_>) -> Option<Vec<u8>> {
    let mut raw = [&[][..]; 6];
    for table in &mut raw {
        let length = s.at(Stream::CopiedTables).varint()?;
        *table = s.at(Stream::CopiedTables).take(length)?;
    }
    let [os2, head, hhea, maxp, name, post] = raw;
    let cmap = cmap(s.at(Stream::Cmap))?;
    let Tables { glyf, loca, hmtx } = glyphs(s, u16_at(maxp, 4)?, u16_at(hhea, 34)?)?;
    let tables = [
        os2, &cmap, &glyf, head, hhea, &hmtx, &loca, maxp, name, post,
    ];

    let mut out = SFNT_HEADER.to_vec();
    let directory = SFNT_HEADER.len() + tables.len() * 16;
    let mut data = Vec::new();
    for (tag, table) in TAGS.as_chunks::<4>().0.iter().zip(&tables) {
        let start = data.len();
        data.extend_from_slice(table);
        data.resize(data.len().next_multiple_of(4), 0);
        let words = data.get(start..)?.as_chunks::<4>().0;
        let mut sum = 0u32;
        for word in words {
            sum = sum.wrapping_add(u32::from_be_bytes(*word));
        }
        if tag == b"head" {
            // This checksum leaves out the adjustment for the whole file.
            sum = sum.wrapping_sub(u32::from_be_bytes(*words.get(2)?));
        }
        out.extend_from_slice(tag);
        push_u32(&mut out, sum as usize);
        push_u32(&mut out, directory + start);
        push_u32(&mut out, table.len());
    }
    out.append(&mut data);
    Some(out)
}

fn cmap(s: &mut Cursor<'_>) -> Option<Vec<u8>> {
    let count = s.varint()?;
    let id_count = s.varint()?;
    let mut segments = vec![[0i32; 4]; count];
    for column in 0..4 {
        for segment in &mut segments {
            segment[column] = s.zigzag()?;
        }
    }
    let mut last = 0;
    for [start, end, ..] in &mut segments {
        *start += last;
        *end += *start;
        last = *end;
    }
    let mut ids = Vec::with_capacity(id_count);
    let mut id = 0;
    for _ in 0..id_count {
        id += s.zigzag()?;
        ids.push(id);
    }

    let length = 16 + count * 8 + id_count * 2;
    let mut out = CMAP_HEADER.to_vec();
    push_u32(&mut out, CMAP_HEADER.len() + 4 + length);
    let log = count.checked_ilog2()?;
    let search = 2 << log;
    for value in &[
        4,
        length,
        0,
        count * 2,
        search,
        log as usize,
        count * 2 - search,
    ] {
        push_u16(&mut out, *value as i32);
    }
    for column in &[1, 0, 2, 3] {
        for segment in &segments {
            push_u16(&mut out, segment[*column]);
        }
        if *column == 1 {
            push_u16(&mut out, 0);
        }
    }
    for &id in &ids {
        push_u16(&mut out, id);
    }

    let mut groups: Vec<[i32; 3]> = Vec::new();
    for (index, &[start, end, delta, offset]) in segments.iter().enumerate() {
        if start == 0xFFFF {
            continue;
        }
        for c in start..=end {
            let glyph = if offset == 0 {
                c + delta
            } else {
                let at = (offset / 2 + c - start) as usize + index - count;
                match *ids.get(at)? {
                    0 => 0,
                    id => id + delta,
                }
            } & 0xFFFF;
            if glyph == 0 {
                continue;
            }
            match groups.last_mut() {
                Some([first, last, id]) if c == *last + 1 && glyph == *id + c - *first => *last = c,
                _ => groups.push([c, c, glyph]),
            }
        }
    }
    push_u32(&mut out, 12 << 16);
    push_u32(&mut out, 16 + groups.len() * 12);
    push_u32(&mut out, 0);
    push_u32(&mut out, groups.len());
    for group in &groups {
        for value in group {
            push_u32(&mut out, *value as usize);
        }
    }
    Some(out)
}

struct Tables {
    glyf: Vec<u8>,
    loca: Vec<u8>,
    hmtx: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Bounds {
    least: [i32; 2],
    largest: [i32; 2],
}

const NO_BOUNDS: Bounds = Bounds {
    least: [i32::MAX; 2],
    largest: [i32::MIN; 2],
};

#[derive(Clone)]
struct Glyph {
    bounds: Bounds,
    bounds_at: Option<usize>,
    base: Option<usize>,
    advance: i32,
}

fn glyphs(s: &mut Streams<'_>, count: usize, metric_count: usize) -> Option<Tables> {
    let empty = Glyph {
        bounds: NO_BOUNDS,
        bounds_at: None,
        base: None,
        advance: 0,
    };
    let mut glyphs = vec![empty; count];
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    let mut parts = Vec::new();
    let mut y_bytes = Vec::new();
    for (index, glyph) in glyphs.iter_mut().enumerate() {
        push_u16(&mut loca, (glyf.len() / 2) as i32);
        let contours = s.at(Stream::ContourCounts).u8()?;
        if contours == 0 {
            glyph.bounds.least[0] = s.at(Stream::EmptyGlyphBearing).zigzag()?;
            continue;
        }
        glyph.bounds_at = Some(glyf.len() + 2);
        if contours == COMPOSITE {
            glyf.extend_from_slice(b"\xFF\xFF\0\0\0\0\0\0\0\0");
            let mut stream = Stream::FirstPart;
            loop {
                let flags = s.at(Stream::PartFlags).u8()?;
                let part = u16_at(s.at(stream).take(2)?, 0)?;
                if matches!(stream, Stream::FirstPart) {
                    glyph.base = Some(part);
                }
                stream = Stream::NextPart;
                let (mut x, mut y) = (0, 0);
                if flags & AT_ORIGIN == 0 {
                    x = s.at(Stream::PartX).zigzag()?;
                    y = s.at(Stream::PartY).zigzag()?;
                }
                let high = i32::from(flags & USE_METRICS_HIGH) << 3;
                push_u16(&mut glyf, high | i32::from(flags & 0x3F));
                push_u16(&mut glyf, part as i32);
                if flags & WORDS != 0 {
                    push_u16(&mut glyf, x);
                    push_u16(&mut glyf, y);
                } else {
                    push_u16(&mut glyf, (x << 8) | (y & 0xFF));
                }
                parts.push((index, part, [x, y]));
                if flags & MORE_PARTS == 0 {
                    break;
                }
            }
        } else {
            push_u16(&mut glyf, i32::from(contours));
            glyf.extend_from_slice(&[0; 8]);
            let mut points = 0;
            for _ in 0..contours {
                points += s.at(Stream::PointCounts).varint()?;
                push_u16(&mut glyf, points as i32 - 1);
            }
            // The glyph has no instructions.
            push_u16(&mut glyf, 0);
            let flags = s.at(Stream::PointFlags).take(points)?;
            push_flags(&mut glyf, flags);
            glyph.bounds = push_steps(&mut glyf, &mut y_bytes, flags, s)?;
        }
        glyf.resize(glyf.len().next_multiple_of(4), 0);
    }
    push_u16(&mut loca, (glyf.len() / 2) as i32);

    for (index, part, step) in parts {
        let part = glyphs.get(part)?.bounds;
        let Bounds { least, largest } = &mut glyphs[index].bounds;
        for axis in 0..2 {
            least[axis] = least[axis].min(part.least[axis] + step[axis]);
            largest[axis] = largest[axis].max(part.largest[axis] + step[axis]);
        }
    }

    let mut hmtx = Vec::new();
    let mut last_advance = 0;
    for index in 0..count {
        let Glyph {
            bounds,
            bounds_at,
            base,
            ..
        } = glyphs[index];
        if let Some(bounds_at) = bounds_at {
            let bytes = glyf.get_mut(bounds_at..)?.as_chunks_mut().0;
            for (bytes, value) in bytes
                .iter_mut()
                .zip(bounds.least.iter().chain(&bounds.largest))
            {
                *bytes = (*value as i16).to_be_bytes();
            }
        }
        if index < metric_count {
            let mut advance = s.at(Stream::AdvanceDelta).zigzag()?;
            match base.filter(|&base| base < index) {
                Some(base) => advance += glyphs[base].advance,
                None => {
                    advance += last_advance;
                    last_advance = advance;
                }
            }
            glyphs[index].advance = advance;
            push_u16(&mut hmtx, advance);
        }
        push_u16(&mut hmtx, bounds.least[0]);
    }
    Some(Tables { glyf, loca, hmtx })
}

fn push_flags(glyf: &mut Vec<u8>, points: &[u8]) {
    let flag_of = |point: &u8| point & !(NEGATIVE_LONG * 3);
    let mut points = points.iter().map(flag_of).peekable();
    while let Some(flag) = points.next() {
        let mut repeats = 0;
        while repeats < 255 && points.next_if_eq(&flag).is_some() {
            repeats += 1;
        }
        if repeats > 1 {
            glyf.extend_from_slice(&[flag | REPEAT, repeats]);
        } else {
            glyf.resize(glyf.len() + 1 + usize::from(repeats), flag);
        }
    }
}

fn push_steps(
    glyf: &mut Vec<u8>,
    y_bytes: &mut Vec<u8>,
    points: &[u8],
    s: &mut Streams<'_>,
) -> Option<Bounds> {
    let mut low = *s.at(Stream::StepLowBytes);
    let mut high = *s.at(Stream::StepHighBytes);
    let mut at = [0; 2];
    let Bounds {
        mut least,
        mut largest,
    } = NO_BOUNDS;
    y_bytes.clear();
    for point in points {
        for axis in 0..2 {
            let out = if axis == 0 { &mut *glyf } else { &mut *y_bytes };
            let flags = point >> axis;
            if flags & (SHORT | SAME) != SAME {
                let mut step = i32::from(low.u8()?);
                if flags & SHORT != 0 {
                    out.push(step as u8);
                    if flags & SAME == 0 {
                        step = -step;
                    }
                } else {
                    step |= i32::from(high.u8()?) << 8;
                    if flags & NEGATIVE_LONG != 0 {
                        step = -step;
                    }
                    push_u16(out, step);
                }
                at[axis] += step;
            }
            least[axis] = least[axis].min(at[axis]);
            largest[axis] = largest[axis].max(at[axis]);
        }
    }
    glyf.extend_from_slice(y_bytes);
    *s.at(Stream::StepLowBytes) = low;
    *s.at(Stream::StepHighBytes) = high;
    Some(Bounds { least, largest })
}
