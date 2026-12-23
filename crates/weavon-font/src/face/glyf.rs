use super::{Face, GlyphId, OutlineFormat, PathSink, Rect, Span, bad, tag};
use crate::error::FontError;
use crate::reader::{i16_at, u8_at, u16_at, u32_at};

/// The largest number of components that one outline call visits.
const MAX_COMPONENTS: usize = 4096;

/// The largest number of points that one outline call reads.
const MAX_POINTS: usize = 1 << 20;

/// The composite glyph flags.
pub(crate) mod comp {
    pub(crate) const ARG_1_AND_2_ARE_WORDS: u16 = 0x0001;
    pub(crate) const ARGS_ARE_XY_VALUES: u16 = 0x0002;
    pub(crate) const WE_HAVE_A_SCALE: u16 = 0x0008;
    pub(crate) const MORE_COMPONENTS: u16 = 0x0020;
    pub(crate) const WE_HAVE_AN_X_AND_Y_SCALE: u16 = 0x0040;
    pub(crate) const WE_HAVE_A_TWO_BY_TWO: u16 = 0x0080;
    pub(crate) const WE_HAVE_INSTRUCTIONS: u16 = 0x0100;
    pub(crate) const SCALED_COMPONENT_OFFSET: u16 = 0x0800;
}

/// One component of a composite glyph.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Component {
    /// The byte offset of the glyph ID in the glyph data.
    pub(crate) glyph_pos: usize,
    pub(crate) flags: u16,
    pub(crate) glyph: u16,
    transform: [f32; 6],
}

/// A parsed composite glyph.
pub(crate) struct Composite {
    pub(crate) components: Vec<Component>,
    /// The byte offset after the last component record.
    pub(crate) end: usize,
}

/// A parsed simple glyph.
pub(crate) struct Simple {
    end_pts: Vec<u16>,
    points: Vec<(i32, i32, bool)>,
    /// The byte range of the instructions.
    pub(crate) instructions: (usize, usize),
    /// The byte offset after the coordinates.
    pub(crate) end: usize,
}

/// The data of one glyph.
pub(crate) enum GlyphData<'a> {
    Empty,
    Simple(&'a [u8]),
    Composite(&'a [u8]),
}

fn f2dot14(v: i16) -> f32 {
    f32::from(v) / 16384.0
}

/// Applies the affine transform `t` to a point.
fn apply(t: &[f32; 6], x: f32, y: f32) -> (f32, f32) {
    (t[0] * x + t[2] * y + t[4], t[1] * x + t[3] * y + t[5])
}

/// Returns the transform that applies `local` and then `parent`.
fn compose(p: &[f32; 6], l: &[f32; 6]) -> [f32; 6] {
    [
        p[0] * l[0] + p[2] * l[1],
        p[1] * l[0] + p[3] * l[1],
        p[0] * l[2] + p[2] * l[3],
        p[1] * l[2] + p[3] * l[3],
        p[0] * l[4] + p[2] * l[5] + p[4],
        p[1] * l[4] + p[3] * l[5] + p[5],
    ]
}

const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Parses a simple glyph. `data` holds the whole glyph record.
pub(crate) fn parse_simple(data: &[u8]) -> Result<Simple, FontError> {
    let t = tag::GLYF;
    let trunc = FontError::Truncated(t);
    let n_contours = usize::try_from(i16_at(data, 0).ok_or(trunc.clone())?)
        .map_err(|_| bad(t, "negative contour count in simple glyph"))?;
    let mut end_pts = Vec::with_capacity(n_contours);
    let mut prev: Option<u16> = None;
    for i in 0..n_contours {
        let e = u16_at(data, 10 + 2 * i).ok_or(trunc.clone())?;
        if prev.is_some_and(|p| e <= p) {
            return Err(bad(t, "contour end points are not increasing"));
        }
        prev = Some(e);
        end_pts.push(e);
    }
    let n_points = prev.map_or(0, |p| usize::from(p) + 1);
    let ilen_pos = 10 + 2 * n_contours;
    let ilen = usize::from(u16_at(data, ilen_pos).ok_or(trunc.clone())?);
    let istart = ilen_pos + 2;
    let iend = istart + ilen;
    if iend > data.len() {
        return Err(trunc);
    }
    let mut pos = iend;
    let mut flags = Vec::with_capacity(n_points);
    while flags.len() < n_points {
        let f = u8_at(data, pos).ok_or(trunc.clone())?;
        pos += 1;
        let mut count = 1usize;
        if f & 0x08 != 0 {
            count += usize::from(u8_at(data, pos).ok_or(trunc.clone())?);
            pos += 1;
        }
        for _ in 0..count.min(n_points - flags.len()) {
            flags.push(f);
        }
    }
    let mut xs = Vec::with_capacity(n_points);
    let mut v = 0i32;
    for &f in &flags {
        if f & 0x02 != 0 {
            let b = i32::from(u8_at(data, pos).ok_or(trunc.clone())?);
            pos += 1;
            v += if f & 0x10 != 0 { b } else { -b };
        } else if f & 0x10 == 0 {
            v += i32::from(i16_at(data, pos).ok_or(trunc.clone())?);
            pos += 2;
        }
        xs.push(v);
    }
    let mut points = Vec::with_capacity(n_points);
    v = 0;
    for (&f, &x) in flags.iter().zip(&xs) {
        if f & 0x04 != 0 {
            let b = i32::from(u8_at(data, pos).ok_or(trunc.clone())?);
            pos += 1;
            v += if f & 0x20 != 0 { b } else { -b };
        } else if f & 0x20 == 0 {
            v += i32::from(i16_at(data, pos).ok_or(trunc.clone())?);
            pos += 2;
        }
        points.push((x, v, f & 0x01 != 0));
    }
    Ok(Simple {
        end_pts,
        points,
        instructions: (istart, iend),
        end: pos,
    })
}

/// Parses the component records of a composite glyph.
pub(crate) fn parse_composite(data: &[u8]) -> Result<Composite, FontError> {
    let trunc = FontError::Truncated(tag::GLYF);
    let mut pos = 10usize;
    let mut components = Vec::new();
    loop {
        let flags = u16_at(data, pos).ok_or(trunc.clone())?;
        let glyph = u16_at(data, pos + 2).ok_or(trunc.clone())?;
        let glyph_pos = pos + 2;
        pos += 4;
        let xy = flags & comp::ARGS_ARE_XY_VALUES != 0;
        let (dx, dy) = if flags & comp::ARG_1_AND_2_ARE_WORDS != 0 {
            let a = i16_at(data, pos).ok_or(trunc.clone())?;
            let b = i16_at(data, pos + 2).ok_or(trunc.clone())?;
            pos += 4;
            (f32::from(a), f32::from(b))
        } else {
            let a = u8_at(data, pos).ok_or(trunc.clone())?;
            let b = u8_at(data, pos + 1).ok_or(trunc.clone())?;
            pos += 2;
            (
                f32::from(i8::from_be_bytes([a])),
                f32::from(i8::from_be_bytes([b])),
            )
        };
        // Point matching is rare; it places the component without offset.
        let (dx, dy) = if xy { (dx, dy) } else { (0.0, 0.0) };
        let mut m = [1.0, 0.0, 0.0, 1.0];
        if flags & comp::WE_HAVE_A_SCALE != 0 {
            let s = f2dot14(i16_at(data, pos).ok_or(trunc.clone())?);
            pos += 2;
            m = [s, 0.0, 0.0, s];
        } else if flags & comp::WE_HAVE_AN_X_AND_Y_SCALE != 0 {
            let sx = f2dot14(i16_at(data, pos).ok_or(trunc.clone())?);
            let sy = f2dot14(i16_at(data, pos + 2).ok_or(trunc.clone())?);
            pos += 4;
            m = [sx, 0.0, 0.0, sy];
        } else if flags & comp::WE_HAVE_A_TWO_BY_TWO != 0 {
            for (k, slot) in m.iter_mut().enumerate() {
                *slot = f2dot14(i16_at(data, pos + 2 * k).ok_or(trunc.clone())?);
            }
            pos += 8;
        }
        let (ex, ey) = if flags & comp::SCALED_COMPONENT_OFFSET != 0 {
            (m[0] * dx + m[2] * dy, m[1] * dx + m[3] * dy)
        } else {
            (dx, dy)
        };
        components.push(Component {
            glyph_pos,
            flags,
            glyph,
            transform: [m[0], m[1], m[2], m[3], ex, ey],
        });
        if flags & comp::MORE_COMPONENTS == 0 {
            break;
        }
    }
    Ok(Composite {
        components,
        end: pos,
    })
}

/// Sends one closed contour of quadratic points to `sink`.
fn emit_contour(pts: &[(f32, f32, bool)], sink: &mut impl PathSink) {
    let n = pts.len();
    let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else {
        return;
    };
    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let first_on = pts.iter().position(|p| p.2);
    let (start, offset, count) = match first_on {
        Some(i) => {
            let p = pts.get(i).copied().unwrap_or(first);
            ((p.0, p.1), i + 1, n - 1)
        }
        None => (mid((last.0, last.1), (first.0, first.1)), 0, n),
    };
    sink.move_to(start.0, start.1);
    let mut pending: Option<(f32, f32)> = None;
    for k in 0..count {
        let Some(&(x, y, on)) = pts.get((offset + k) % n) else {
            continue;
        };
        if on {
            match pending.take() {
                Some(c) => sink.quad_to(c.0, c.1, x, y),
                None => sink.line_to(x, y),
            }
        } else {
            if let Some(c) = pending {
                let m = mid(c, (x, y));
                sink.quad_to(c.0, c.1, m.0, m.1);
            }
            pending = Some((x, y));
        }
    }
    if let Some(c) = pending {
        sink.quad_to(c.0, c.1, start.0, start.1);
    }
    sink.close();
}

/// The work budget of one outline call.
struct Budget {
    components: usize,
    points: usize,
}

/// Returns `true` when `gid` in a TrueType `glyf` table has a real vector
/// outline (a composite glyph, or a simple glyph with at least one contour of
/// three or more points). Color bitmap fonts such as Apple Color Emoji store
/// 1-point dummy contours in `glyf` solely to provide bounding boxes for
/// `sbix` strikes; those return `false`.
pub(super) fn glyf_has_vector_outline(
    data: &[u8],
    loca: Span,
    glyf: Span,
    loca_long: bool,
    gid: u16,
) -> bool {
    let loca_bytes = data
        .get(loca.off..loca.off.saturating_add(loca.len))
        .unwrap_or_default();
    let glyf_bytes = data
        .get(glyf.off..glyf.off.saturating_add(glyf.len))
        .unwrap_or_default();
    let i = usize::from(gid);
    let (start, end) = if loca_long {
        (
            u32_at(loca_bytes, 4 * i).and_then(|v| usize::try_from(v).ok()),
            u32_at(loca_bytes, 4 * i + 4).and_then(|v| usize::try_from(v).ok()),
        )
    } else {
        (
            u16_at(loca_bytes, 2 * i).map(|v| 2 * usize::from(v)),
            u16_at(loca_bytes, 2 * i + 2).map(|v| 2 * usize::from(v)),
        )
    };
    let (Some(start), Some(end)) = (start, end) else {
        return false;
    };
    if start >= end {
        return false;
    }
    let Some(glyph) = glyf_bytes.get(start..end) else {
        return false;
    };
    if glyph.len() < 10 {
        return false;
    }
    let Some(n_contours) = i16_at(glyph, 0) else {
        return false;
    };
    if n_contours < 0 {
        return true;
    }
    let Ok(n_contours) = usize::try_from(n_contours) else {
        return false;
    };
    if n_contours == 0 {
        return false;
    }
    let mut prev: Option<u16> = None;
    for k in 0..n_contours {
        let Some(end_pt) = u16_at(glyph, 10 + 2 * k) else {
            return false;
        };
        let count = match prev {
            None => usize::from(end_pt) + 1,
            Some(p) if end_pt > p => usize::from(end_pt - p),
            Some(_) => return false,
        };
        if count >= 3 {
            return true;
        }
        prev = Some(end_pt);
    }
    false
}

impl<'a> Face<'a> {
    /// Returns the `glyf` data of a glyph.
    pub(crate) fn glyph_data(&self, g: GlyphId) -> Result<GlyphData<'a>, FontError> {
        if g.0 >= self.idx.num_glyphs {
            return Err(FontError::GlyphOutOfRange(g.0));
        }
        if self.idx.outline != OutlineFormat::TrueType {
            return Err(FontError::UnsupportedOutline);
        }
        let loca = self.opt_table(self.idx.loca);
        let glyf = self.opt_table(self.idx.glyf);
        let i = usize::from(g.0);
        let (start, end) = if self.idx.loca_long {
            (
                u32_at(loca, 4 * i).and_then(|v| usize::try_from(v).ok()),
                u32_at(loca, 4 * i + 4).and_then(|v| usize::try_from(v).ok()),
            )
        } else {
            (
                u16_at(loca, 2 * i).map(|v| 2 * usize::from(v)),
                u16_at(loca, 2 * i + 2).map(|v| 2 * usize::from(v)),
            )
        };
        let (Some(start), Some(end)) = (start, end) else {
            return Err(FontError::Truncated(tag::LOCA));
        };
        if start == end {
            return Ok(GlyphData::Empty);
        }
        if start > end {
            return Err(bad(tag::LOCA, "glyph offsets are not increasing"));
        }
        let data = glyf
            .get(start..end)
            .ok_or(FontError::Truncated(tag::GLYF))?;
        let n = i16_at(data, 0).ok_or(FontError::Truncated(tag::GLYF))?;
        if data.len() < 10 {
            return Err(FontError::Truncated(tag::GLYF));
        }
        Ok(match n {
            0 => GlyphData::Empty,
            n if n > 0 => GlyphData::Simple(data),
            _ => GlyphData::Composite(data),
        })
    }

    /// Returns the bounding box of a glyph from its `glyf` header.
    ///
    /// The result is `None` for an empty glyph, an unknown glyph, a damaged
    /// glyph, or a font with CFF outlines.
    pub fn bbox(&self, g: GlyphId) -> Option<Rect> {
        let data = match self.glyph_data(g).ok()? {
            GlyphData::Empty => return None,
            GlyphData::Simple(d) | GlyphData::Composite(d) => d,
        };
        Some(Rect {
            x_min: i16_at(data, 2)?,
            y_min: i16_at(data, 4)?,
            x_max: i16_at(data, 6)?,
            y_max: i16_at(data, 8)?,
        })
    }

    /// Returns the box of the ink of a glyph with `glyf` or CFF outlines, or
    /// `None` for an empty or damaged glyph. For CFF outlines, the function
    /// reads the outline.
    pub fn ink_box(&self, g: GlyphId) -> Option<Rect> {
        if self.outline_format() == OutlineFormat::Cff {
            return crate::cff::ink_box(self, g);
        }
        self.bbox(g)
    }

    /// Sends the outline of a glyph to `sink`.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown glyph, a font without vector outlines,
    /// a damaged glyph, or composite glyphs that are nested too deeply.
    pub fn outline(&self, g: GlyphId, sink: &mut impl PathSink) -> Result<(), FontError> {
        if self.outline_format() == OutlineFormat::Cff {
            return crate::cff::outline(self, g, sink);
        }
        let mut budget = Budget {
            components: 0,
            points: 0,
        };
        self.outline_rec(g, &IDENTITY, 0, &mut budget, sink)
    }

    fn outline_rec(
        &self,
        g: GlyphId,
        t: &[f32; 6],
        depth: u8,
        budget: &mut Budget,
        sink: &mut impl PathSink,
    ) -> Result<(), FontError> {
        match self.glyph_data(g)? {
            GlyphData::Empty => Ok(()),
            GlyphData::Simple(data) => {
                let simple = parse_simple(data)?;
                budget.points += simple.points.len();
                if budget.points > MAX_POINTS {
                    return Err(FontError::TooManyComponents);
                }
                let mut start = 0usize;
                let mut contour = Vec::new();
                for &end in &simple.end_pts {
                    let end = usize::from(end) + 1;
                    contour.clear();
                    for &(x, y, on) in simple.points.get(start..end).unwrap_or_default() {
                        // Glyph coordinates are small, so f32 holds them exactly.
                        let (px, py) = apply(t, x as f32, y as f32);
                        contour.push((px, py, on));
                    }
                    emit_contour(&contour, sink);
                    start = end;
                }
                Ok(())
            }
            GlyphData::Composite(data) => {
                if depth >= self.idx.max_depth {
                    return Err(FontError::CompositeTooDeep);
                }
                let composite = parse_composite(data)?;
                for c in &composite.components {
                    budget.components += 1;
                    if budget.components > MAX_COMPONENTS {
                        return Err(FontError::TooManyComponents);
                    }
                    let child = compose(t, &c.transform);
                    self.outline_rec(GlyphId(c.glyph), &child, depth + 1, budget, sink)?;
                }
                Ok(())
            }
        }
    }
}
