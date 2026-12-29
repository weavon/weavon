//! Lengths, transforms and boxes in EMU, the unit of Office drawings.
//!
//! All arithmetic uses integers. A product uses 128 bits, so no input of the
//! types in this module can overflow, and each result is the same on each
//! platform.

use crate::units::{NumberError, mul_div, parse_scaled};

/// The largest coordinate of ECMA-376 (`ST_Coordinate`), in EMU.
const LIMIT: i64 = 27_273_042_316_900;

/// The quarter of a full turn, in 60,000ths of a degree.
const QUARTER: i32 = 5_400_000;

/// The binary digits after the point of a sine or a cosine.
const TRIG_BITS: u32 = 60;
const TRIG_ONE: i128 = 1 << TRIG_BITS;
const TRIG_PI: i128 = 3_622_009_729_038_561_421;

/// A coordinate or a length in EMU. One point is 12,700 EMU and one inch is
/// 914,400 EMU. The range is ±27,273,042,316,900 EMU (`ST_Coordinate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Emu(i64);

impl Emu {
    /// No length.
    pub const ZERO: Self = Self(0);

    /// The largest value.
    pub const MAX: Self = Self(LIMIT);

    /// The smallest value.
    pub const MIN: Self = Self(-LIMIT);

    /// The EMU in one point.
    pub const PER_POINT: i64 = 12_700;

    /// The EMU in one inch.
    pub const PER_INCH: i64 = 914_400;

    /// `None` outside the range.
    pub const fn new(emu: i64) -> Option<Self> {
        if emu < -LIMIT || emu > LIMIT {
            None
        } else {
            Some(Self(emu))
        }
    }

    /// The nearest value in the range.
    pub const fn saturating(emu: i64) -> Self {
        if emu < -LIMIT {
            Self::MIN
        } else if emu > LIMIT {
            Self::MAX
        } else {
            Self(emu)
        }
    }

    fn from_wide(emu: i128) -> Self {
        Self(emu.clamp(-i128::from(LIMIT), i128::from(LIMIT)) as i64)
    }

    /// The EMU.
    pub const fn get(self) -> i64 {
        self.0
    }

    /// The points. The division is the only rounding.
    pub fn points(self) -> f64 {
        self.0 as f64 / Self::PER_POINT as f64
    }

    /// Reads an integer in EMU, or a decimal number with one of the units
    /// `mm`, `cm`, `in`, `pt`, `pc` and `pi` (`ST_Coordinate`).
    pub fn parse(text: &str) -> Result<Self, NumberError> {
        const UNITS: [(&str, i64); 7] = [
            ("", 1),
            ("mm", 36_000),
            ("cm", 360_000),
            ("in", Emu::PER_INCH),
            ("pt", Emu::PER_POINT),
            ("pc", 152_400),
            ("pi", 152_400),
        ];
        Self::new(parse_scaled(text, &UNITS)?).ok_or(NumberError::OutOfRange)
    }

    /// The sum, at most at the limits of the range.
    pub const fn saturating_add(self, other: Self) -> Self {
        Self::saturating(self.0 + other.0)
    }

    /// The difference, at most at the limits of the range.
    pub const fn saturating_sub(self, other: Self) -> Self {
        Self::saturating(self.0 - other.0)
    }

    /// Whether the value is at a limit of the range. No real slide has such a
    /// value, so it shows that a calculation left the range.
    pub const fn is_at_limit(self) -> bool {
        self.0 == LIMIT || self.0 == -LIMIT
    }
}

/// A point. `x` grows to the right and `y` grows down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Point {
    /// The distance to the right.
    pub x: Emu,
    /// The distance down.
    pub y: Emu,
}

impl Point {
    /// A point from its two distances.
    pub const fn new(x: Emu, y: Emu) -> Self {
        Self { x, y }
    }
}

/// A width and a height. No side is negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Size {
    width: Emu,
    height: Emu,
}

impl Size {
    /// A widescreen slide, 13.333 in by 7.5 in.
    pub const WIDESCREEN: Self = Self {
        width: Emu(12_192_000),
        height: Emu(6_858_000),
    };

    /// A 4:3 slide, 10 in by 7.5 in. It is the size of a deck with no usable
    /// `p:sldSz`.
    pub const STANDARD: Self = Self {
        width: Emu(9_144_000),
        height: Emu(6_858_000),
    };

    /// A size. A negative side becomes zero.
    pub fn new(width: Emu, height: Emu) -> Self {
        Self {
            width: width.max(Emu::ZERO),
            height: height.max(Emu::ZERO),
        }
    }

    /// The width.
    pub const fn width(self) -> Emu {
        self.width
    }

    /// The height.
    pub const fn height(self) -> Emu {
        self.height
    }

    /// Whether both sides are above zero.
    pub const fn has_area(self) -> bool {
        self.width.0 > 0 && self.height.0 > 0
    }
}

/// A box with sides along the axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    /// The top left corner.
    pub origin: Point,
    /// The size.
    pub size: Size,
}

impl Rect {
    /// A box from its corner and its size.
    pub const fn new(origin: Point, size: Size) -> Self {
        Self { origin, size }
    }

    /// The box between two corners.
    fn between(left: Emu, top: Emu, right: Emu, bottom: Emu) -> Self {
        Self::new(
            Point::new(left, top),
            Size::new(right.saturating_sub(left), bottom.saturating_sub(top)),
        )
    }

    /// The right side.
    pub const fn right(self) -> Emu {
        self.origin.x.saturating_add(self.size.width)
    }

    /// The bottom side.
    pub const fn bottom(self) -> Emu {
        self.origin.y.saturating_add(self.size.height)
    }

    /// The part of the box inside `bounds`, or `None` when the box is outside.
    /// A box that only touches `bounds` from the outside is outside. A line
    /// has a box with a side of zero, and it keeps that side.
    pub fn clamp_to(self, bounds: Self) -> Option<Self> {
        let axis = |low: Emu, high: Emu, from: Emu, to: Emu| {
            let (start, end) = (low.max(from), high.min(to));
            let is_inside = start < end || (start == end && low == high);
            is_inside.then_some((start, end))
        };
        let (left, right) = axis(self.origin.x, self.right(), bounds.origin.x, bounds.right())?;
        let (top, bottom) = axis(
            self.origin.y,
            self.bottom(),
            bounds.origin.y,
            bounds.bottom(),
        )?;
        Some(Self::between(left, top, right, bottom))
    }

    fn is_at_limit(self) -> bool {
        [
            self.origin.x,
            self.origin.y,
            self.size.width,
            self.size.height,
        ]
        .into_iter()
        .any(Emu::is_at_limit)
    }
}

/// A clockwise angle from 0 to below a full turn, in 60,000ths of a degree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Angle(i32);

impl Angle {
    /// No rotation.
    pub const ZERO: Self = Self(0);

    /// The angle in the range from 0 to below a full turn.
    pub const fn new(sixty_thousandths: i64) -> Self {
        Self(sixty_thousandths.rem_euclid(4 * QUARTER as i64) as i32)
    }

    /// An angle of whole degrees.
    pub const fn degrees(degrees: i32) -> Self {
        Self::new(degrees as i64 * 60_000)
    }

    /// The 60,000ths of a degree.
    pub const fn get(self) -> i32 {
        self.0
    }

    /// Reads an integer (`ST_Angle`).
    pub fn parse(text: &str) -> Result<Self, NumberError> {
        parse_scaled(text, &[("", 1)]).map(Self::new)
    }

    /// The sum of two rotations.
    pub const fn plus(self, other: Self) -> Self {
        Self::new(self.0 as i64 + other.0 as i64)
    }

    /// The rotation in the other direction.
    pub const fn reversed(self) -> Self {
        Self::new(-(self.0 as i64))
    }

    /// Whether the rotation puts the width of a box nearer to the vertical
    /// axis than to the horizontal axis.
    pub const fn swaps_sides(self) -> bool {
        let half_turn = self.0 % (2 * QUARTER);
        half_turn >= QUARTER / 2 && half_turn < QUARTER + QUARTER / 2
    }

    /// The sine and the cosine, as integers with [`TRIG_BITS`] binary digits.
    /// Each multiple of a quarter turn is exact.
    pub(crate) fn sin_cos(self) -> (i128, i128) {
        let rest = self.0 % QUARTER;
        let (sin, cos) = if rest > QUARTER / 2 {
            let (sin, cos) = small_sin_cos(QUARTER - rest);
            (cos, sin)
        } else {
            small_sin_cos(rest)
        };
        match self.0 / QUARTER {
            0 => (sin, cos),
            1 => (cos, -sin),
            2 => (-sin, -cos),
            _ => (-cos, sin),
        }
    }
}

/// The Taylor series of the sine and the cosine, up to an eighth of a turn.
fn small_sin_cos(angle: i32) -> (i128, i128) {
    let x = i128::from(angle) * TRIG_PI / i128::from(2 * QUARTER);
    let (mut sin, mut cos) = (0, TRIG_ONE);
    let mut term = TRIG_ONE;
    let mut n = 0;
    while term != 0 {
        n += 1;
        term = ((term * x) >> TRIG_BITS) / n;
        match n % 4 {
            1 => sin += term,
            2 => cos -= term,
            3 => sin -= term,
            _ => cos += term,
        }
    }
    (sin, cos)
}

/// The mirror images of a drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Flip {
    /// Left and right change places (`flipH`).
    pub horizontal: bool,
    /// Top and bottom change places (`flipV`).
    pub vertical: bool,
}

impl Flip {
    /// No mirror image.
    pub const NONE: Self = Self {
        horizontal: false,
        vertical: false,
    };

    /// The result of two flips.
    pub const fn plus(self, other: Self) -> Self {
        Self {
            horizontal: self.horizontal != other.horizontal,
            vertical: self.vertical != other.vertical,
        }
    }

    const fn turns_rotation(self) -> bool {
        self.horizontal != self.vertical
    }
}

/// The transform of a drawing (`a:xfrm`). The flip comes first, then the
/// rotation around the centre of the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Xfrm {
    /// The box before the rotation (`a:off` and `a:ext`).
    pub rect: Rect,
    /// The rotation (`rot`).
    pub rotation: Angle,
    /// The mirror images (`flipH` and `flipV`).
    pub flip: Flip,
}

impl Xfrm {
    /// A transform with no rotation and no flip.
    pub const fn at(origin: Point, size: Size) -> Self {
        Self {
            rect: Rect::new(origin, size),
            rotation: Angle::ZERO,
            flip: Flip::NONE,
        }
    }

    /// Whether a value of the box is at the limit of [`Emu`].
    pub fn is_at_limit(&self) -> bool {
        self.rect.is_at_limit()
    }
}

/// The mapping from the coordinates of the children of a group to its box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GroupScale {
    /// The box in the coordinates of the children (`a:chOff` and `a:chExt`).
    child: Rect,
    /// The size of the group.
    size: Size,
}

impl GroupScale {
    /// The mapping of a group of the given size. A child box with a side of
    /// zero gives no scale on that axis, as for the root of a slide.
    pub const fn new(child: Rect, size: Size) -> Self {
        Self { child, size }
    }

    /// The transform of a child, measured from the top left corner of the
    /// group before its rotation.
    ///
    /// PowerPoint does not shear a drawing. When the rotation of a child
    /// swaps its sides, the horizontal scale of the group changes the height
    /// of the child, and its centre keeps its place.
    pub fn place(&self, child: &Xfrm) -> Xfrm {
        let x = (self.size.width, self.child.size.width);
        let y = (self.size.height, self.child.size.height);
        let (for_width, for_height) = if child.rotation.swaps_sides() {
            (y, x)
        } else {
            (x, y)
        };
        let old = child.rect;
        let size = Size::new(
            Emu::from_wide(scale(old.size.width.0.into(), for_width)),
            Emu::from_wide(scale(old.size.height.0.into(), for_height)),
        );
        let start = |at: Emu, from: Emu, side: Emu, axis, new_side: Emu| {
            let double_center = 2 * (i128::from(at.0) - i128::from(from.0)) + i128::from(side.0);
            let double_start = scale(double_center, axis) - i128::from(new_side.0);
            Emu::from_wide(double_start.div_euclid(2))
        };
        let from = self.child.origin;
        let origin = Point::new(
            start(old.origin.x, from.x, old.size.width, x, size.width),
            start(old.origin.y, from.y, old.size.height, y, size.height),
        );
        Xfrm {
            rect: Rect::new(origin, size),
            ..*child
        }
    }
}

fn scale(value: i128, (to, of): (Emu, Emu)) -> i128 {
    if of == Emu::ZERO {
        value
    } else {
        mul_div(value, to.0.into(), of.0.into())
    }
}

/// The place of a drawing on its slide, after the transforms of all its
/// groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Placement {
    /// The centre in half EMU, so that the centre of a box with an odd side is
    /// exact.
    center: (i64, i64),
    size: Size,
    rotation: Angle,
    flip: Flip,
}

impl Placement {
    /// The place of a drawing that no group holds.
    pub fn on_slide(xfrm: &Xfrm) -> Self {
        let rect = xfrm.rect;
        Self {
            center: (
                2 * rect.origin.x.0 + rect.size.width.0,
                2 * rect.origin.y.0 + rect.size.height.0,
            ),
            size: rect.size,
            rotation: xfrm.rotation,
            flip: xfrm.flip,
        }
    }

    /// The place of a child of this group. `child` is a result of
    /// [`GroupScale::place`].
    pub fn child(&self, child: &Xfrm) -> Self {
        let own = Self::on_slide(child);
        let mirror = |from: i64, size: Emu, flipped: bool| {
            let distance = i128::from(from) - i128::from(size.0);
            if flipped { -distance } else { distance }
        };
        let dx = mirror(own.center.0, self.size.width, self.flip.horizontal);
        let dy = mirror(own.center.1, self.size.height, self.flip.vertical);
        let (sin, cos) = self.rotation.sin_cos();
        let turned = |sum: i128| mul_div(sum, 1, TRIG_ONE);
        let at = |center: i64, distance: i128| {
            let limit = 4 * i128::from(LIMIT);
            (i128::from(center) + distance).clamp(-limit, limit) as i64
        };
        let rotation = if self.flip.turns_rotation() {
            own.rotation.reversed()
        } else {
            own.rotation
        };
        Self {
            center: (
                at(self.center.0, turned(dx * cos - dy * sin)),
                at(self.center.1, turned(dx * sin + dy * cos)),
            ),
            size: own.size,
            rotation: self.rotation.plus(rotation),
            flip: self.flip.plus(own.flip),
        }
    }

    /// The rotation on the slide.
    pub const fn rotation(&self) -> Angle {
        self.rotation
    }

    /// The mirror images on the slide.
    pub const fn flip(&self) -> Flip {
        self.flip
    }

    /// The smallest box of whole EMU that holds the rotated drawing.
    pub fn bounds(&self) -> Rect {
        let (sin, cos) = self.rotation.sin_cos();
        let (w, h) = (
            i128::from(self.size.width.0),
            i128::from(self.size.height.0),
        );
        let reach_x = w * cos.abs() + h * sin.abs();
        let reach_y = w * sin.abs() + h * cos.abs();
        let axis = |center: i64, reach: i128| {
            const KEPT: u32 = 20;
            let reach = mul_div(reach, 1, 1 << (TRIG_BITS - KEPT));
            let center = i128::from(center) << KEPT;
            let low = (center - reach) >> (KEPT + 1);
            let high = -((-(center + reach)) >> (KEPT + 1));
            (Emu::from_wide(low), Emu::from_wide(high))
        };
        let (left, right) = axis(self.center.0, reach_x);
        let (top, bottom) = axis(self.center.1, reach_y);
        Rect::between(left, top, right, bottom)
    }
}
