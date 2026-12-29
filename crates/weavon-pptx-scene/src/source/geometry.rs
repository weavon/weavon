//! The outline of a shape.

use super::Sides;
use crate::geometry::Size;

/// The outline of a shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Geometry {
    /// A preset shape (`a:prstGeom`).
    Preset(Preset),
    /// The paths of the file (`a:custGeom`).
    Custom(CustomGeometry),
}

impl Geometry {
    /// A preset shape with no adjust values.
    pub fn preset(name: &str) -> Self {
        Self::Preset(Preset::new(name))
    }
}

/// A preset shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    /// The `ST_ShapeType` name, for example `roundRect`.
    pub name: String,
    /// The adjust values that differ from the preset (`a:avLst`).
    pub adjust: Vec<(String, i64)>,
}

impl Preset {
    /// A preset shape with no adjust values.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            adjust: Vec::new(),
        }
    }
}

/// The paths of a custom shape. A coordinate and an angle is a number or the
/// name of a guide.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CustomGeometry {
    /// The guides of `a:avLst` and then of `a:gdLst`, in the order of the
    /// file.
    pub guides: Vec<Guide>,
    /// The paths, from the bottom to the top (`a:pathLst`).
    pub paths: Vec<CustomPath>,
    /// The edges of the text area (`a:rect`), as distances from the left and
    /// the top side of the shape.
    pub text_area: Option<Sides<String>>,
}

/// A named formula (`a:gd`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guide {
    /// The name.
    pub name: String,
    /// The formula (`fmla`), for example `*/ w 1 3`.
    pub formula: String,
}

/// A path of a custom shape (`a:path`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CustomPath {
    /// The box of the coordinates (`w` and `h`). A side of zero does not
    /// stretch to the shape.
    pub space: Size,
    /// The steps.
    pub steps: Vec<CustomStep>,
    /// How the fill of the shape paints the path (`fill`).
    pub fill: PathFill,
    /// The line of the shape does not paint the path (`stroke="0"`).
    pub no_line: bool,
}

/// A step of a path. A point is its `x` and its `y`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CustomStep {
    /// Starts a new outline (`a:moveTo`).
    Move([String; 2]),
    /// A straight line (`a:lnTo`).
    Line([String; 2]),
    /// A quadratic curve: the control point and the end (`a:quadBezTo`).
    Quad([[String; 2]; 2]),
    /// A cubic curve: two control points and the end (`a:cubicBezTo`).
    Cubic([[String; 2]; 3]),
    /// An arc of an ellipse from the current point (`a:arcTo`).
    Arc {
        /// The horizontal radius (`wR`).
        rx: String,
        /// The vertical radius (`hR`).
        ry: String,
        /// The angle of the current point on the ellipse (`stAng`).
        start: String,
        /// The angle that the arc covers (`swAng`).
        sweep: String,
    },
    /// Closes the outline (`a:close`).
    Close,
}

/// How the fill of a shape paints a path (`ST_PathFillMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PathFill {
    /// With the fill.
    #[default]
    Normal,
    /// With no fill.
    None,
    /// With a lighter fill.
    Lighten,
    /// With a slightly lighter fill.
    LightenLess,
    /// With a darker fill.
    Darken,
    /// With a slightly darker fill.
    DarkenLess,
}

impl PathFill {
    const NAMES: [(&'static str, Self); 6] = [
        ("norm", Self::Normal),
        ("none", Self::None),
        ("lighten", Self::Lighten),
        ("lightenLess", Self::LightenLess),
        ("darken", Self::Darken),
        ("darkenLess", Self::DarkenLess),
    ];

    /// The mode with an `ST_PathFillMode` name.
    pub fn from_name(name: &str) -> Option<Self> {
        let found = Self::NAMES.into_iter().find(|(known, _)| *known == name);
        found.map(|(_, fill)| fill)
    }

    /// The `ST_PathFillMode` name.
    pub fn name(self) -> &'static str {
        let found = Self::NAMES.into_iter().find(|(_, fill)| *fill == self);
        found.map_or("norm", |(name, _)| name)
    }
}
