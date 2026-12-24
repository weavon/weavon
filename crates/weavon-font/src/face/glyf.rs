use std::ops::Range;

use super::{Face, GlyphId, OutlineFormat, PathSink, Rect, bad, tag};
use crate::error::FontError;
use crate::reader::{f2dot14_at, i8_at, i16_at, offset32_at, u8_at, u16_at};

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
    read_simple(data)
        .ok_or(FontError::Truncated(tag::GLYF))?
        .map_err(|reason| bad(tag::GLYF, reason))
}

/// Reads a simple glyph. The result is `None` when the data is too short.
fn read_simple(data: &[u8]) -> Option<Result<Simple, &'static str>> {
    let Ok(n_contours) = usize::try_from(i16_at(data, 0)?) else {
        return Some(Err("negative contour count in simple glyph"));
    };
    let mut end_pts: Vec<u16> = Vec::with_capacity(n_contours);
    for i in 0..n_contours {
        let end = u16_at(data, 10 + 2 * i)?;
        if end_pts.last().is_some_and(|&last| end <= last) {
            return Some(Err("contour end points are not increasing"));
        }
        end_pts.push(end);
    }
    let n_points = end_pts.last().map_or(0, |&last| usize::from(last) + 1);
    let istart = 12 + 2 * n_contours;
    let iend = istart + usize::from(u16_at(data, istart - 2)?);
    if iend > data.len() {
        return None;
    }
    let mut pos = iend;
    let mut flags = Vec::with_capacity(n_points);
    while flags.len() < n_points {
        let flag = u8_at(data, pos)?;
        pos += 1;
        let mut count = 1;
        if flag & 0x08 != 0 {
            count += usize::from(u8_at(data, pos)?);
            pos += 1;
        }
        flags.resize(n_points.min(flags.len() + count), flag);
    }
    let mut axis = |short: u8, same: u8| {
        let mut value = 0i32;
        let mut values = Vec::with_capacity(n_points);
        for flag in &flags {
            if flag & short != 0 {
                let delta = i32::from(u8_at(data, pos)?);
                pos += 1;
                value += if flag & same != 0 { delta } else { -delta };
            } else if flag & same == 0 {
                value += i32::from(i16_at(data, pos)?);
                pos += 2;
            }
            values.push(value);
        }
        Some(values)
    };
    let (xs, ys) = (axis(0x02, 0x10)?, axis(0x04, 0x20)?);
    let places = xs.into_iter().zip(ys);
    let points = places
        .zip(&flags)
        .map(|((x, y), flag)| (x, y, flag & 0x01 != 0));
    Some(Ok(Simple {
        end_pts,
        points: points.collect(),
        instructions: (istart, iend),
        end: pos,
    }))
}

/// Parses the component records of a composite glyph.
pub(crate) fn parse_composite(data: &[u8]) -> Result<Composite, FontError> {
    read_composite(data).ok_or(FontError::Truncated(tag::GLYF))
}

fn read_composite(data: &[u8]) -> Option<Composite> {
    let mut pos = 10usize;
    let mut components = Vec::new();
    loop {
        let flags = u16_at(data, pos)?;
        let glyph_pos = pos + 2;
        let glyph = u16_at(data, glyph_pos)?;
        pos += 4;
        let (dx, dy) = if flags & comp::ARG_1_AND_2_ARE_WORDS != 0 {
            pos += 4;
            (i16_at(data, pos - 4)?, i16_at(data, pos - 2)?)
        } else {
            pos += 2;
            (i8_at(data, pos - 2)?.into(), i8_at(data, pos - 1)?.into())
        };
        // Point matching is rare; it places the component without offset.
        let (dx, dy) = if flags & comp::ARGS_ARE_XY_VALUES != 0 {
            (f32::from(dx), f32::from(dy))
        } else {
            (0.0, 0.0)
        };
        let scale = |k: usize| f2dot14_at(data, pos + 2 * k);
        let (m, size) = if flags & comp::WE_HAVE_A_SCALE != 0 {
            let s = scale(0)?;
            ([s, 0.0, 0.0, s], 2)
        } else if flags & comp::WE_HAVE_AN_X_AND_Y_SCALE != 0 {
            ([scale(0)?, 0.0, 0.0, scale(1)?], 4)
        } else if flags & comp::WE_HAVE_A_TWO_BY_TWO != 0 {
            ([scale(0)?, scale(1)?, scale(2)?, scale(3)?], 8)
        } else {
            ([1.0, 0.0, 0.0, 1.0], 0)
        };
        pos += size;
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
    Some(Composite {
        components,
        end: pos,
    })
}

/// Sends one closed contour of quadratic points to `sink`.
fn emit_contour(pts: &[(f32, f32, bool)], sink: &mut dyn PathSink) {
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

/// Returns the place of a glyph in the `glyf` table.
fn glyph_range(loca: &[u8], loca_long: bool, gid: u16) -> Option<Range<usize>> {
    let offset = |index: usize| {
        if loca_long {
            offset32_at(loca, 4 * index)
        } else {
            Some(2 * usize::from(u16_at(loca, 2 * index)?))
        }
    };
    let index = usize::from(gid);
    Some(offset(index)?..offset(index + 1)?)
}

/// Returns `true` when `gid` in a TrueType `glyf` table has a real vector
/// outline (a composite glyph, or a simple glyph with at least one contour of
/// three or more points). Color bitmap fonts such as Apple Color Emoji store
/// 1-point dummy contours in `glyf` solely to provide bounding boxes for
/// `sbix` strikes; those return `false`.
pub(super) fn glyf_has_vector_outline(loca: &[u8], glyf: &[u8], loca_long: bool, gid: u16) -> bool {
    let has_outline = || {
        let glyph = glyf.get(glyph_range(loca, loca_long, gid)?)?;
        if glyph.len() < 10 {
            return None;
        }
        let Ok(n_contours) = usize::try_from(i16_at(glyph, 0)?) else {
            return Some(true);
        };
        // The number of points up to the end of the contour before.
        let mut before = 0;
        for k in 0..n_contours {
            let points = usize::from(u16_at(glyph, 10 + 2 * k)?) + 1;
            if points <= before {
                return None;
            }
            if points - before >= 3 {
                return Some(true);
            }
            before = points;
        }
        None
    };
    has_outline().unwrap_or(false)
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
        let Range { start, end } =
            glyph_range(loca, self.idx.loca_long, g.0).ok_or(FontError::Truncated(tag::LOCA))?;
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

    // A trait object, so that the program has one copy for all sinks.
    fn outline_rec(
        &self,
        g: GlyphId,
        t: &[f32; 6],
        depth: u8,
        budget: &mut Budget,
        sink: &mut dyn PathSink,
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
