//! Fills and lines, before the theme gives their colours.

use super::{Pattern, StyleRef};
use crate::color::ColorSource;
use crate::geometry::{Angle, Emu, Flip, Point};
use crate::units::Percent;

/// A fill (`a:solidFill` and the other fills).
#[derive(Debug, Clone, PartialEq)]
pub enum FillSource {
    /// No fill (`a:noFill`).
    None,
    /// One colour.
    Solid(ColorSource),
    /// A gradient.
    Gradient(GradientSource),
    /// An image (`a:blipFill`).
    Image(Image),
    /// A pattern (`a:pattFill`).
    Pattern {
        /// The dots.
        pattern: Pattern,
        /// The colour of the set dots, or `None` for black (`a:fgClr`).
        foreground: Option<ColorSource>,
        /// The colour of the other dots, or `None` for white (`a:bgClr`).
        background: Option<ColorSource>,
    },
    /// The fill of the group that holds the shape (`a:grpFill`).
    Group,
}

/// A gradient (`a:gradFill`).
#[derive(Debug, Clone, PartialEq)]
pub struct GradientSource {
    /// The position and the colour of each stop.
    pub stops: Vec<(Percent, ColorSource)>,
    /// The direction.
    pub path: GradientPath,
    /// The gradient does not turn with the shape (`rotWithShape="0"`).
    pub upright: bool,
}

/// The direction in which the colours of a gradient change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientPath {
    /// Along a line (`a:lin`).
    Linear {
        /// The clockwise angle of the line. Zero is from left to right.
        angle: Angle,
        /// The angle scales with the shape.
        scaled: bool,
    },
    /// From an inner area to the edge (`a:path`).
    Radial {
        /// The form of the bands.
        form: RadialForm,
        /// The distance of each side of the inner area from the same side of
        /// the shape (`a:fillToRect`).
        focus: Sides<Percent>,
    },
}

/// The form of the bands of a radial gradient (`a:path/@path`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RadialForm {
    /// Circles.
    #[default]
    Circle,
    /// Rectangles.
    Rect,
    /// The outline of the shape.
    Shape,
}

/// An image in a box (`a:blipFill`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// The path of the media file.
    pub src: String,
    /// The part of the image that does not show, from each side (`a:srcRect`).
    pub crop: Sides<Percent>,
    /// The opacity (`a:alphaModFix`).
    pub opacity: Percent,
    /// How the image covers the box.
    pub fit: ImageFit,
}

/// How an image covers a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFit {
    /// One image (`a:stretch`).
    Stretch {
        /// The distance of each side of the image from the same side of the
        /// box (`a:fillRect`). A negative distance is outside the box.
        area: Sides<Percent>,
    },
    /// Many images side by side (`a:tile`).
    Tile {
        /// The offset of the first tile (`tx` and `ty`).
        offset: Point,
        /// The horizontal and the vertical scale of the image (`sx` and `sy`).
        scale: (Percent, Percent),
        /// The directions in which each second tile is a mirror image (`flip`).
        mirror: Flip,
        /// The horizontal and the vertical place of the first tile (`algn`).
        place: (Place, Place),
    },
}

impl Default for ImageFit {
    fn default() -> Self {
        Self::Stretch {
            area: Sides::default(),
        }
    }
}

/// A place along one side of a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Place {
    /// The left or the top.
    #[default]
    Start,
    /// The middle.
    Center,
    /// The right or the bottom.
    End,
}

impl Place {
    /// The horizontal and the vertical place with an `ST_RectAlignment` name.
    pub fn pair_from_name(name: &str) -> Option<(Self, Self)> {
        use Place::{Center, End, Start};
        Some(match name {
            "tl" => (Start, Start),
            "t" => (Center, Start),
            "tr" => (End, Start),
            "l" => (Start, Center),
            "ctr" => (Center, Center),
            "r" => (End, Center),
            "bl" => (Start, End),
            "b" => (Center, End),
            "br" => (End, End),
            _ => return None,
        })
    }
}

impl Image {
    /// A full, opaque image.
    pub fn new(src: &str) -> Self {
        Self {
            src: src.to_owned(),
            crop: Sides::default(),
            opacity: Percent::FULL,
            fit: ImageFit::default(),
        }
    }
}

/// One value for each side of a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Sides<T> {
    /// The left side.
    pub left: T,
    /// The top side.
    pub top: T,
    /// The right side.
    pub right: T,
    /// The bottom side.
    pub bottom: T,
}

/// A line (`a:ln`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LineSource {
    /// The line style of the theme from which the other values start
    /// (`a:lnRef` of a table style).
    pub style: Option<StyleRef>,
    /// The thickness (`w`).
    pub width: Option<Emu>,
    /// The fill of the line. [`FillSource::None`] is no line.
    pub fill: Option<FillSource>,
    /// The dashes (`a:prstDash`).
    pub dash: Option<Dash>,
    /// The ends of the line and of each dash (`cap`).
    pub cap: Option<Cap>,
    /// The corners.
    pub join: Option<Join>,
    /// The arrow at the first point (`a:headEnd`).
    pub head: Option<LineEnd>,
    /// The arrow at the last point (`a:tailEnd`).
    pub tail: Option<LineEnd>,
}

/// The ends of a line (`ST_LineCap`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Cap {
    /// The line stops at its end point (`flat`).
    #[default]
    Flat,
    /// A half circle (`rnd`).
    Round,
    /// A half square (`sq`).
    Square,
}

/// The corners of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Join {
    /// A round corner (`a:round`).
    #[default]
    Round,
    /// A cut corner (`a:bevel`).
    Bevel,
    /// A sharp corner (`a:miter`).
    Miter {
        /// The largest length of the corner, in parts of the line width
        /// (`lim`).
        limit: Percent,
    },
}

/// The dashes of a line (`ST_PresetLineDashVal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Dash {
    /// No gaps.
    #[default]
    Solid,
    /// Dots with wide gaps.
    Dot,
    /// Dashes.
    Dash,
    /// Long dashes.
    LongDash,
    /// A dash and a dot.
    DashDot,
    /// A long dash and a dot.
    LongDashDot,
    /// A long dash and two dots.
    LongDashDotDot,
    /// Short dashes with small gaps.
    SystemDash,
    /// Dots with small gaps.
    SystemDot,
    /// A short dash and a dot, with small gaps.
    SystemDashDot,
    /// A short dash and two dots, with small gaps.
    SystemDashDotDot,
}

impl Dash {
    const NAMES: [(&'static str, Self); 11] = [
        ("solid", Self::Solid),
        ("dot", Self::Dot),
        ("dash", Self::Dash),
        ("lgDash", Self::LongDash),
        ("dashDot", Self::DashDot),
        ("lgDashDot", Self::LongDashDot),
        ("lgDashDotDot", Self::LongDashDotDot),
        ("sysDash", Self::SystemDash),
        ("sysDot", Self::SystemDot),
        ("sysDashDot", Self::SystemDashDot),
        ("sysDashDotDot", Self::SystemDashDotDot),
    ];

    /// The dashes with an `ST_PresetLineDashVal` name.
    pub fn from_name(name: &str) -> Option<Self> {
        let found = Self::NAMES.into_iter().find(|(known, _)| *known == name);
        found.map(|(_, dash)| dash)
    }

    /// The `ST_PresetLineDashVal` name.
    pub fn name(self) -> &'static str {
        let found = Self::NAMES.into_iter().find(|(_, dash)| *dash == self);
        found.map_or("solid", |(name, _)| name)
    }

    /// Each dash and the gap after it, in line widths (ECMA-376 20.1.10.49).
    pub const fn pattern(self) -> &'static [(u32, u32)] {
        match self {
            Self::Solid => &[],
            Self::Dot => &[(1, 3)],
            Self::Dash => &[(4, 3)],
            Self::LongDash => &[(8, 3)],
            Self::DashDot => &[(4, 3), (1, 3)],
            Self::LongDashDot => &[(8, 3), (1, 3)],
            Self::LongDashDotDot => &[(8, 3), (1, 3), (1, 3)],
            Self::SystemDash => &[(3, 1)],
            Self::SystemDot => &[(1, 1)],
            Self::SystemDashDot => &[(3, 1), (1, 1)],
            Self::SystemDashDotDot => &[(3, 1), (1, 1), (1, 1)],
        }
    }
}

/// An arrow at an end of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct LineEnd {
    /// The form (`type`).
    pub form: ArrowForm,
    /// The size across the line (`w`).
    pub width: ArrowSize,
    /// The size along the line (`len`).
    pub length: ArrowSize,
}

impl LineEnd {
    /// Whether the line has an arrow.
    pub fn is_shown(&self) -> bool {
        self.form != ArrowForm::None
    }
}

/// The form of an arrow (`ST_LineEndType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ArrowForm {
    /// No arrow. It removes the arrow of a style.
    #[default]
    None,
    /// A triangle.
    Triangle,
    /// A triangle with a cut back side.
    Stealth,
    /// A diamond.
    Diamond,
    /// An ellipse.
    Oval,
    /// Two open lines (`arrow`).
    Open,
}

/// The size of an arrow (`ST_LineEndWidth` and `ST_LineEndLength`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ArrowSize {
    /// Small.
    Small,
    /// Medium.
    #[default]
    Medium,
    /// Large.
    Large,
}
