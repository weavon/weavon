use std::io;

#[path = "../src/fonts/truetype.rs"]
mod truetype;

use truetype::{
    AT_ORIGIN, COMPOSITE, FONTS, MORE_PARTS, NEGATIVE_LONG, REPEAT, SAME, SHORT, STREAMS, Stream,
    TAGS, USE_METRICS_HIGH, WORDS,
};

pub(super) const FILES: [&str; FONTS + 1] = [
    "fonts/arimo-regular.ttf",
    "fonts/arimo-bold.ttf",
    "fonts/cousine-regular.ttf",
    "srgb_v2.icc",
];

const MAX_BYTES: usize = 115_000;

pub(super) fn pack(files: &[Vec<u8>]) -> io::Result<Vec<u8>> {
    let mut streams = Streams(Default::default());
    for font in &files[..FONTS] {
        streams
            .add_font(font)
            .ok_or_else(|| io::Error::other("a core font has a truncated table"))?;
    }
    streams.at(Stream::Icc).extend(&files[FONTS]);

    let mut bundle = Vec::new();
    for stream in &streams.0 {
        push_varint(&mut bundle, stream.len());
    }
    for stream in &streams.0 {
        bundle.extend(stream);
    }
    if truetype::unpack(&bundle).is_none_or(|unpacked| unpacked[..] != *files) {
        return Err(io::Error::other(
            "the core fonts have data that the font streams cannot hold",
        ));
    }
    let packed = weavon_buildutil::lzma_compress(&bundle)?;
    if packed.len() > MAX_BYTES {
        return Err(io::Error::other(format!(
            "the compressed fonts and ICC profile have {} bytes, more than {MAX_BYTES}",
            packed.len()
        )));
    }
    Ok(packed)
}

fn push_varint(out: &mut Vec<u8>, mut value: usize) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn push_zigzag(out: &mut Vec<u8>, value: i32) {
    push_varint(out, ((value << 1) ^ (value >> 31)) as u32 as usize);
}

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(
        *bytes.get(at..)?.first_chunk()?,
    )))
}

fn i16_at(bytes: &[u8], at: usize) -> Option<i32> {
    Some(i32::from(u16_at(bytes, at)? as i16))
}

fn table<'a>(font: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let records = font.get(12..)?.as_chunks::<16>().0;
    let record = records.iter().find(|record| record.starts_with(tag))?;
    let [_, _, offset, length] = std::array::from_fn(|field| {
        record[field * 4..][..4]
            .iter()
            .fold(0, |value, &byte| value << 8 | usize::from(byte))
    });
    font.get(offset..offset + length)
}

struct Streams([Vec<u8>; STREAMS]);

impl Streams {
    fn at(&mut self, stream: Stream) -> &mut Vec<u8> {
        &mut self.0[stream as usize]
    }

    fn add_font(&mut self, font: &[u8]) -> Option<()> {
        for tag in TAGS.as_chunks::<4>().0 {
            if !matches!(tag, b"cmap" | b"glyf" | b"hmtx" | b"loca") {
                let bytes = table(font, tag)?;
                push_varint(self.at(Stream::CopiedTables), bytes.len());
                self.at(Stream::CopiedTables).extend(bytes);
            }
        }
        self.add_cmap(table(font, b"cmap")?)?;

        let glyph_count = u16_at(table(font, b"maxp")?, 4)?;
        let metric_count = u16_at(table(font, b"hhea")?, 34)?;
        let (glyf, loca) = (table(font, b"glyf")?, table(font, b"loca")?);
        let hmtx = table(font, b"hmtx")?;
        let mut last_advance = 0;
        for glyph in 0..glyph_count {
            let start = u16_at(loca, glyph * 2)? * 2;
            let end = u16_at(loca, glyph * 2 + 2)? * 2;
            let base = self.add_glyph(glyf.get(start..end)?)?;
            if start == end {
                let at = glyph.min(metric_count) * 2 + glyph * 2;
                let shift = if glyph < metric_count { 2 } else { 0 };
                push_zigzag(
                    self.at(Stream::EmptyGlyphBearing),
                    i16_at(hmtx, at + shift)?,
                );
            }
            if glyph < metric_count {
                let advance = u16_at(hmtx, glyph * 4)? as i32;
                let reference = match base.filter(|&base| base < glyph) {
                    Some(base) => u16_at(hmtx, base * 4)? as i32,
                    None => std::mem::replace(&mut last_advance, advance),
                };
                push_zigzag(self.at(Stream::AdvanceDelta), advance - reference);
            }
        }
        Some(())
    }

    fn add_cmap(&mut self, cmap: &[u8]) -> Option<()> {
        let out = self.at(Stream::Cmap);
        let format4 = cmap.get(28..)?;
        let count = u16_at(format4, 6)? / 2;
        let ids = format4.get(16 + count * 8..u16_at(format4, 2)?)?;
        push_varint(out, count);
        push_varint(out, ids.len() / 2);
        let start = |segment| u16_at(format4, 16 + count * 2 + segment * 2);
        let end = |segment| u16_at(format4, 14 + segment * 2);
        for segment in 0..count {
            let last = if segment == 0 { 0 } else { end(segment - 1)? };
            push_zigzag(out, start(segment)? as i32 - last as i32);
        }
        for segment in 0..count {
            push_zigzag(out, end(segment)? as i32 - start(segment)? as i32);
        }
        for value in 0..count * 2 {
            push_zigzag(out, i16_at(format4, 16 + count * 4 + value * 2)?);
        }
        let mut last = 0;
        for index in 0..ids.len() / 2 {
            let id = i16_at(ids, index * 2)?;
            push_zigzag(out, id - last);
            last = id;
        }
        Some(())
    }

    fn add_glyph(&mut self, glyph: &[u8]) -> Option<Option<usize>> {
        let contours = if glyph.is_empty() {
            0
        } else {
            i16_at(glyph, 0)?
        };
        if contours < 0 {
            self.at(Stream::ContourCounts).push(COMPOSITE);
            return self.add_parts(glyph.get(10..)?).map(Some);
        }
        self.at(Stream::ContourCounts)
            .push(u8::try_from(contours).ok()?);
        if contours > 0 {
            self.add_outline(contours as usize, glyph.get(10..)?)?;
        }
        Some(None)
    }

    fn add_parts(&mut self, mut parts: &[u8]) -> Option<usize> {
        let base = u16_at(parts, 2)?;
        let mut stream = Stream::FirstPart;
        loop {
            let flags = u16_at(parts, 0)?;
            self.at(stream).extend(parts.get(2..4)?);
            stream = Stream::NextPart;
            let byte = (flags & 0x3F) as u8 | (flags >> 3) as u8 & USE_METRICS_HIGH;
            let words = byte & WORDS != 0;
            let (x, y) = if words {
                (i16_at(parts, 4)?, i16_at(parts, 6)?)
            } else {
                let &[x, y] = parts.get(4..)?.first_chunk()?;
                (i32::from(x as i8), i32::from(y as i8))
            };
            if (x, y) == (0, 0) {
                self.at(Stream::PartFlags).push(byte | AT_ORIGIN);
            } else {
                self.at(Stream::PartFlags).push(byte);
                push_zigzag(self.at(Stream::PartX), x);
                push_zigzag(self.at(Stream::PartY), y);
            }
            if byte & MORE_PARTS == 0 {
                return Some(base);
            }
            parts = parts.get(if words { 8 } else { 6 }..)?;
        }
    }

    fn add_outline(&mut self, contours: usize, outline: &[u8]) -> Option<()> {
        let mut points = 0;
        for contour in 0..contours {
            let end = u16_at(outline, contour * 2)? + 1;
            push_varint(self.at(Stream::PointCounts), end - points);
            points = end;
        }
        let mut bytes = outline.get(contours * 2 + 2..)?.iter().copied();
        let mut flags = Vec::new();
        while flags.len() < points {
            let flag = bytes.next()?;
            let repeats = if flag & REPEAT != 0 { bytes.next()? } else { 0 };
            flags.resize(flags.len() + 1 + usize::from(repeats), flag & !REPEAT);
        }
        let mut steps = [const { Vec::new() }; 2];
        for (axis, steps) in steps.iter_mut().enumerate() {
            for flag in &mut flags {
                let bits = *flag >> axis;
                steps.push(match (bits & SHORT != 0, bits & SAME != 0) {
                    (true, _) => u16::from(bytes.next()?),
                    (false, true) => 0,
                    (false, false) => {
                        let step = i16::from_be_bytes([bytes.next()?, bytes.next()?]);
                        if step < 0 {
                            *flag |= NEGATIVE_LONG << axis;
                        }
                        step.unsigned_abs()
                    }
                });
            }
        }
        self.at(Stream::PointFlags).extend(flags);
        let [x, y] = steps;
        for step in x.into_iter().zip(y).flat_map(|(x, y)| [x, y]) {
            if step != 0 {
                let [high, low] = step.to_be_bytes();
                self.at(Stream::StepLowBytes).push(low);
                if high != 0 {
                    self.at(Stream::StepHighBytes).push(high);
                }
            }
        }
        Some(())
    }
}
