//! Producer-side fixed-point rasters. The checker rebuilds these from the pinned bytes.
use crate::{
    optics::score,
    wire::{Error, Result as R, check, items},
};
use weavon_base::{
    BoundedVec as V, Fuel,
    json::{JsonKind, JsonRef, JsonValue},
};

fn filled(n: usize, x: u8, f: &mut Fuel) -> R<V<u8>> {
    let mut values = V::new();
    values.extend_zeroed(n, f)?;
    values.fill(x);
    Ok(values)
}

/// The canvas has 64 by 64 pixels, and the ink fills 56 of them on its longer axis.
const SIDE: usize = 64;
const PIXELS: usize = SIDE * SIDE;
/// Each pixel has 8 by 8 samples, so its coverage counts from 0 to 64.
const FINE: usize = 8;
const HALF: u8 = 32;
/// A curve becomes 16 chords. With this scale each end of a chord is an integer.
const CHORDS: i64 = 16;
const SCALE: i64 = CHORDS * CHORDS * CHORDS;
const COORDINATE: i128 = 1 << 20;
/// An edge that is farther away than eight pixels counts as eight.
const REACH: u8 = 8;
/// A smaller part of the ink or of the paper is noise.
const PART: u32 = 4;

pub(super) const FULL: u64 = 1000;
/// Grayscale loss, edge distance, topology and aspect.
pub(super) type Parts = [u64; 4];

type Point = (i64, i64);
/// The row, the column and the direction of an edge at one sample line.
type Crossing = (usize, usize, i64);

/// `num / den` in thousandths, rounded half up.
fn thousandths(num: impl Into<u128>, den: impl Into<u128>) -> u64 {
    let (num, den) = (num.into(), den.into());
    ((2 * u128::from(FULL) * num + den) / (2 * den)) as u64
}

/// Closed polygons in 4096ths of one outline unit.
struct Outline(V<V<Point>>);

impl Outline {
    /// Read `[[[x, y], ...], ...]`, one array for each closed contour.
    ///
    /// A contour starts at its first point. Each later entry has two numbers for
    /// a line, four for a quadratic curve and six for a cubic one.
    fn read(bytes: &[u8], f: &mut Fuel) -> R<Self> {
        let doc = JsonValue::parse_bytes(bytes, f)?;
        let mut contours = V::new();
        for contour in items(doc.root())? {
            let points = read_contour(contour, f)?;
            if !flat(&points, f)? {
                contours.push(points, f)?;
            }
        }
        Ok(Self(contours))
    }

    // The nonzero fill is empty exactly when opposite traversals cancel
    // on each line. A vertex can split a straight edge on just one traversal.
    fn cancels(&self, f: &mut Fuel) -> R<bool> {
        let mut events = V::new();
        for contour in self.0.iter() {
            let ends = contour.iter().skip(1).chain(contour.first());
            for (&a, &b) in contour.iter().zip(ends) {
                if a == b {
                    continue;
                }
                let (lo, hi) = (a.min(b), a.max(b));
                let (dx, dy) = (hi.0 - lo.0, hi.1 - lo.1);
                let (mut gcd, mut rem) = (dx, dy.abs());
                while rem != 0 {
                    (gcd, rem) = (rem, gcd % rem);
                }
                let slope = (dx / gcd, dy / gcd);
                events.push(((a, slope), 1i64), f)?;
                events.push(((b, slope), -1i64), f)?;
            }
        }
        f.step(events.len() * (40 + events.len().max(1).ilog2() as usize))?;
        events.sort_unstable();
        Ok(events
            .chunk_by(|a, b| a.0 == b.0)
            .all(|group| group.iter().map(|e| e.1).sum::<i64>() == 0))
    }

    /// Fill the outline with the nonzero rule after a shear in eighths.
    ///
    /// The caller lends the list of crossings, so that many drawings share it.
    fn draw(&self, shear: i64, crossings: &mut V<Crossing>, f: &mut Fuel) -> R<Ink> {
        let lean = |&(x, y): &Point| (8 * x + shear * y, 8 * y);
        let mut span: Option<(Point, Point)> = None;
        for contour in self.0.iter() {
            f.step(contour.len())?;
            for (x, y) in contour.iter().map(lean) {
                let (low, high) = span.unwrap_or(((x, y), (x, y)));
                let low = (low.0.min(x), low.1.min(y));
                span = Some((low, (high.0.max(x), high.1.max(y))));
            }
        }
        let (low, high) = span.ok_or(Error::Invalid)?;
        let (width, height) = (high.0 - low.0, high.1 - low.1);
        let unit = width.max(height);
        let place = |x: i64, low: i64, len: i64| 64 * unit + 448 * (unit - len) + 896 * (x - low);
        let place = |p: &Point| {
            let (x, y) = lean(p);
            (place(x, low.0, width), place(y, low.1, height))
        };

        while crossings.pop().is_some() {}
        for contour in self.0.iter() {
            let ends = contour.iter().skip(1).chain(contour.first());
            for (from, to) in contour.iter().map(place).zip(ends.map(place)) {
                let (a, b, way) = if from.1 <= to.1 {
                    (from, to, 1i64)
                } else {
                    (to, from, -1)
                };
                let rows = first_sample(a.1.into(), unit)..first_sample(b.1.into(), unit);
                f.step(rows.len() + 1)?;
                let rise = i128::from(b.1 - a.1);
                for row in rows {
                    let climb = i128::from((2 * row as i64 + 1) * unit - a.1);
                    let x = i128::from(a.0) * rise + climb * i128::from(b.0 - a.0);
                    let x = x.div_euclid(rise) + i128::from(x.rem_euclid(rise) != 0);
                    crossings.push((row, first_sample(x, unit), way), f)?;
                }
            }
        }
        f.step(crossings.len() * (1 + crossings.len().max(1).ilog2() as usize))?;
        crossings.sort_unstable();
        let mut cover = filled(PIXELS, 0u8, f)?;
        let mut winding = 0;
        for pair in crossings.windows(2) {
            let ((row, from, way), (_, to, _)) = (pair[0], pair[1]);
            winding += way;
            if winding != 0 {
                f.step((to - from) / FINE + 1)?;
                for column in from / FINE..to.div_ceil(FINE) {
                    let samples = to.min((column + 1) * FINE) - from.max(column * FINE);
                    cover[row / FINE * SIDE + column] += samples as u8;
                }
            }
        }
        Ok(Ink {
            cover,
            width,
            height,
        })
    }
}

/// The first sample whose center is not before `x`. The ink keeps it on the canvas.
fn first_sample(x: i128, unit: i64) -> usize {
    let unit = i128::from(unit);
    let double = 2 * unit;
    let at = (x - unit).div_euclid(double) + i128::from((x - unit).rem_euclid(double) != 0);
    at.clamp(0, (SIDE * FINE) as i128) as usize
}

fn read_contour(node: JsonRef<'_>, f: &mut Fuel) -> R<V<Point>> {
    let mut points: V<Point> = V::new();
    let segments = items(node)?;
    check(segments.len() > 0)?;
    for segment in segments {
        let numbers = items(segment)?;
        let len = numbers.len();
        let mut at = [0i64; 6];
        if !matches!(len, 2 | 4 | 6) || len > 2 && points.is_empty() {
            return Err(Error::Invalid);
        }
        for (slot, x) in at.iter_mut().zip(numbers) {
            let JsonKind::Number(v) = x.kind() else {
                return Err(Error::Invalid);
            };
            let x = v.parse::<i128>().map_err(|_| Error::Invalid)?;
            if !(-COORDINATE..=COORDINATE).contains(&x) {
                return Err(Error::Invalid);
            }
            *slot = x as i64;
        }
        let (Some(&(x, y)), true) = (points.last(), len > 2) else {
            points.push((at[0] * SCALE, at[1] * SCALE), f)?;
            continue;
        };
        let start = [x / SCALE, y / SCALE];
        for k in 1..=CHORDS {
            let (a, b) = (CHORDS - k, k);
            let weights = if len == 4 {
                [CHORDS * a * a, 2 * CHORDS * a * b, CHORDS * b * b, 0]
            } else {
                [a * a * a, 3 * a * a * b, 3 * a * b * b, b * b * b]
            };
            let axis = |i: usize| {
                let ends = [start[i], at[i], at[i + 2], at[i + 4]];
                weights.iter().zip(ends).map(|(w, x)| w * x).sum()
            };
            points.push((axis(0), axis(1)), f)?;
        }
    }
    Ok(points)
}

/// Whether each point lies on one line.
fn flat(points: &[Point], f: &mut Fuel) -> R<bool> {
    f.step(2 * points.len())?;
    let Some(&(x, y)) = points.first() else {
        return Ok(true);
    };
    let Some(&(u, v)) = points.iter().find(|p| **p != (x, y)) else {
        return Ok(true);
    };
    let wide = |a: i64, b: i64| i128::from(a) * i128::from(b);
    let on = |&(a, b): &Point| wide(u - x, b - y) == wide(v - y, a - x);
    Ok(points.iter().all(on))
}

/// One filled outline and the size of its ink before scaling.
struct Ink {
    cover: V<u8>,
    width: i64,
    height: i64,
}

/// One bit for each pixel, one word for each row.
type Mask = [u64; SIDE];

/// A drawing with everything that a comparison needs.
pub(super) struct Shape {
    cover: V<u8>,
    area: u64,
    edges: V<u16>,
    /// The squared distance to the nearest edge pixel, at most 64.
    near: V<u8>,
    parts: u32,
    holes: u32,
    width: i64,
    height: i64,
}

impl Shape {
    /// The drawing of an outline as the document shows it.
    pub(super) fn drawn(bytes: &[u8], f: &mut Fuel) -> R<Self> {
        let Ink {
            cover,
            width,
            height,
        } = Outline::read(bytes, f)?.draw(0, &mut V::new(), f)?;
        Self::of(cover, (width, height), f)
    }

    /// Whether a comparison sees the drawing. `None` stands for no ink at all.
    pub(super) fn is_visible(bytes: &[u8], f: &mut Fuel) -> R<Option<bool>> {
        let outline = Outline::read(bytes, f)?;
        if outline.0.is_empty() {
            return Ok(None);
        }
        let cover = outline.draw(0, &mut V::new(), f)?.cover;
        let most = cover.iter().max().copied().unwrap_or(0);
        if most == 0 && outline.cancels(f)? {
            return Ok(None);
        }
        Ok(Some(most >= HALF))
    }

    /// Five shears of a reference, each with a plain, a bold and a light stroke.
    pub(super) fn variants(bytes: &[u8], f: &mut Fuel) -> R<V<Self>> {
        let outline = Outline::read(bytes, f)?;
        let mut all = V::new();
        let mut crossings = V::new();
        for shear in [0, -1, 1, -2, 2] {
            let ink = outline.draw(shear, &mut crossings, f)?;
            let size = (ink.width, ink.height);
            let (bold, light) = (
                stroke(&ink.cover, u8::max, f)?,
                stroke(&ink.cover, u8::min, f)?,
            );
            for cover in [ink.cover, bold, light] {
                all.push(Self::of(cover, size, f)?, f)?;
            }
        }
        Ok(all)
    }

    fn of(cover: V<u8>, (width, height): (i64, i64), f: &mut Fuel) -> R<Self> {
        f.step(4 * PIXELS)?;
        let mut ink = [0; SIDE];
        for (row, cover) in ink.iter_mut().zip(cover.chunks(SIDE)) {
            for (column, &x) in cover.iter().enumerate() {
                *row |= u64::from(x >= HALF) << column;
            }
        }
        let row = |at: usize| ink.get(at).copied().unwrap_or(0);
        let mut edges = V::new();
        for (at, &own) in ink.iter().enumerate() {
            let inner = own << 1 & own >> 1 & row(at.wrapping_sub(1)) & row(at + 1);
            let mut edge = own & !inner;
            while edge != 0 {
                edges.push((at * SIDE) as u16 + edge.trailing_zeros() as u16, f)?;
                edge &= edge - 1;
            }
        }
        Ok(Self {
            area: cover.iter().map(|&x| u64::from(x)).sum(),
            near: nearness(&edges, f)?,
            edges,
            parts: count_parts(ink, true, f)?,
            holes: count_parts(ink.map(|row| !row), false, f)? - 1,
            cover,
            width,
            height,
        })
    }

    /// The parts of the least distance to any variant of one reference.
    pub(super) fn nearest(&self, variants: &[Self], f: &mut Fuel) -> R<Parts> {
        let mut best = None;
        for reference in variants {
            self.compare(reference, &mut best, f)?;
            if best == Some((0, [0; 4])) {
                break;
            }
        }
        best.map(|(_, parts)| parts).ok_or(Error::Invalid)
    }

    /// Try each shift of the reference by at most two pixels along each axis.
    ///
    /// A shift whose proven lower bound exceeds the least distance is skipped. Equal
    /// distances keep the least parts, so the order of the shifts has no effect.
    fn compare(&self, reference: &Self, best: &mut Option<(u64, Parts)>, f: &mut Fuel) -> R<()> {
        f.step(1)?;
        let (own, other) = (self.edges.len() as u64, reference.edges.len() as u64);
        if own == 0 || other == 0 {
            return Ok(());
        }
        let topology = self.parts.abs_diff(reference.parts) + self.holes.abs_diff(reference.holes);
        let t = u64::from(topology.min(2)) * FULL / 2;
        let wide = |a: i64, b: i64| u128::from(a.unsigned_abs()) * u128::from(b.unsigned_abs());
        let a = wide(self.width, reference.height);
        let b = wide(reference.width, self.height);
        let a = thousandths(a.abs_diff(b), a.max(b));
        let areas = self.area + reference.area;
        let loss = |shared| thousandths(areas - 2 * shared, areas - shared);
        let least = loss(self.area.min(reference.area));
        let worse = |parts, best: &Option<(u64, Parts)>| best.is_some_and(|x| score(parts) > x.0);
        if worse([least, 0, t, a], best) {
            return Ok(());
        }
        let shifts = [0, -1, 1, -2, 2];
        for shift in shifts
            .into_iter()
            .flat_map(|y| shifts.map(move |x| y * SIDE as isize + x))
        {
            f.step(SIDE)?;
            let skip = shift.unsigned_abs();
            let (left, right) = if shift < 0 { (0, skip) } else { (skip, 0) };
            let pairs = self.cover[left..].iter().zip(&reference.cover[right..]);
            let shared: u32 = pairs.map(|(&a, &b)| u32::from(a.min(b))).sum();
            let gray = loss(shared.into());
            if worse([gray, 0, t, a], best) {
                continue;
            }
            f.step((own + other) as usize)?;
            // The least `to * other + back * own` whose distance is worse than the best.
            let enough = best.map_or(u64::MAX, |(best, _)| {
                let rest = 45 * gray + 15 * t + 5 * a;
                let c = (100 * best + 50).saturating_sub(rest).div_ceil(35);
                own * other * (2 * c).saturating_sub(1)
            });
            let to = reach(&self.edges, &reference.near, -shift, enough.div_ceil(other));
            let left = enough.saturating_sub(to * other).div_ceil(own);
            let back = reach(&reference.edges, &self.near, shift, left);
            let den = 2 * own * other;
            let c = (2 * (to * other + back * own) + den) / (2 * den);
            let parts = [gray, c, t, a];
            if worse(parts, best) {
                continue;
            }
            let found = (score(parts), parts);
            *best = Some(best.map_or(found, |x| x.min(found)));
        }
        Ok(())
    }
}

/// Add the distances from the edges to a shifted drawing until the sum is `enough`.
fn reach(edges: &[u16], near: &[u8], shift: isize, enough: u64) -> u64 {
    let far = |&x: &u16| near[usize::from(x).wrapping_add_signed(shift)];
    let each = |x| u32::from(DISTANCE[usize::from(far(x))]);
    let mut sum = 0;
    for part in edges.chunks(32) {
        if sum >= enough {
            break;
        }
        sum += u64::from(part.iter().map(each).sum::<u32>());
    }
    sum
}

/// Thousandths of the reach for each squared distance, rounded half up.
const DISTANCE: [u16; (REACH * REACH) as usize + 1] = {
    let mut all = [0; (REACH * REACH) as usize + 1];
    let mut at = 0;
    while at < all.len() {
        all[at] = (62_500 * at as u32).isqrt().div_ceil(2) as u16;
        at += 1;
    }
    all
};

/// Give each pixel the greatest or the least coverage among its nine neighbors.
fn stroke(cover: &[u8], pick: fn(u8, u8) -> u8, f: &mut Fuel) -> R<V<u8>> {
    f.step(2 * PIXELS)?;
    let mut out = V::new();
    out.extend_from_slice(cover, f)?;
    for stride in [1, SIDE] {
        let mut before = [0; SIDE];
        for at in 0..PIXELS {
            let own = out[at];
            let next = out.get(at + stride).copied().unwrap_or(0);
            let last = core::mem::replace(&mut before[at % stride], own);
            out[at] = pick(own, pick(last, next));
        }
    }
    Ok(out)
}

/// The squared distance from each pixel to the nearest edge pixel, at most 64.
fn nearness(edges: &[u16], f: &mut Fuel) -> R<V<u8>> {
    f.step(2 * PIXELS * usize::from(REACH))?;
    let mut near = filled(PIXELS, REACH, f)?;
    for &at in edges {
        near[usize::from(at)] = 0;
    }
    for at in SIDE..PIXELS {
        near[at] = near[at].min(near[at - SIDE] + 1);
    }
    for at in (0..PIXELS - SIDE).rev() {
        near[at] = near[at].min(near[at + SIDE] + 1);
    }
    for row in near.chunks_mut(SIDE) {
        let mut column = [0; SIDE];
        column.copy_from_slice(row);
        for (at, slot) in row.iter_mut().enumerate() {
            let from = at.saturating_sub(usize::from(REACH));
            let reach = column.iter().enumerate().skip(from);
            let square = |(x, &y): (usize, &u8)| x.abs_diff(at).pow(2) + usize::from(y).pow(2);
            let least = reach.take(at - from + usize::from(REACH)).map(square).min();
            *slot = least.unwrap_or(PIXELS).min(usize::from(REACH * REACH)) as u8;
        }
    }
    Ok(near)
}

/// Count the connected parts with at least four pixels.
///
/// Ink also joins across corners. Paper does not, so a diagonal stroke encloses it.
fn count_parts(mut left: Mask, corners: bool, f: &mut Fuel) -> R<u32> {
    let mut count = 0;
    while let Some(seed) = left.iter().position(|row| *row != 0) {
        let mut part = [0; SIDE];
        part[seed] = left[seed] & left[seed].wrapping_neg();
        let mut grew = true;
        while grew {
            f.step(SIDE)?;
            grew = false;
            for at in 0..SIDE {
                let row = |at: usize| part.get(at).copied().unwrap_or(0);
                let own = row(at);
                let beside = row(at.wrapping_sub(1)) | row(at + 1);
                let spread = if corners { own | beside } else { own };
                let next = (own | beside | spread << 1 | spread >> 1) & left[at];
                grew |= next != own;
                part[at] = next;
            }
        }
        count += u32::from(part.iter().map(|row| row.count_ones()).sum::<u32>() >= PART);
        for (left, part) in left.iter_mut().zip(part) {
            *left &= !part;
        }
    }
    Ok(count)
}
