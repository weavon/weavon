//! Geometry uses PDF points. The origin is at the bottom left.
use crate::RefusalReason::{self, BudgetExceeded, InvalidGeometry};

/// Maximum number of drawing commands, paths, and spans in a figure.
pub const MAX_ELEMENTS: usize = 65_536;
/// Maximum nesting of graphics states, arrays, or literal strings.
pub const MAX_DEPTH: usize = 64;
pub(crate) const EPS: f64 = 0.05;
pub(crate) const MAX_TEXT: usize = 1024;

/// Position in the figure.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Horizontal position.
    pub x: f64,
    /// Vertical position.
    pub y: f64,
}
impl Point {
    /// Make a position.
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    pub(crate) fn valid(self) -> bool {
        self.x.abs() <= 1e7 && self.y.abs() <= 1e7
    }
    pub(crate) fn near(self, p: Self) -> bool {
        (self.x - p.x).abs() <= EPS && (self.y - p.y).abs() <= EPS
    }
    pub(crate) fn at(self, horizontal: bool) -> f64 {
        if horizontal { self.x } else { self.y }
    }
}

/// Axis-aligned bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub left: f64,
    /// Lower edge.
    pub bottom: f64,
    /// Right edge.
    pub right: f64,
    /// Upper edge.
    pub top: f64,
}
impl Rect {
    /// Make ordered bounds from opposite corners.
    pub const fn new(left: f64, bottom: f64, right: f64, top: f64) -> Self {
        Self {
            left,
            bottom,
            right,
            top,
        }
    }
    pub(crate) fn from_points(a: Point, b: Point) -> Self {
        Self::new(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
    }
    pub(crate) fn corners(self) -> [Point; 4] {
        [
            Point::new(self.left, self.bottom),
            Point::new(self.right, self.bottom),
            Point::new(self.right, self.top),
            Point::new(self.left, self.top),
        ]
    }
    pub(crate) fn valid(self) -> bool {
        self.corners().iter().all(|p| p.valid()) && self.width() > 0. && self.height() > 0.
    }
    /// Horizontal extent.
    pub fn width(self) -> f64 {
        self.right - self.left
    }
    /// Vertical extent.
    pub fn height(self) -> f64 {
        self.top - self.bottom
    }
    /// Centre of the box.
    pub fn center(self) -> Point {
        Point::new((self.left + self.right) / 2., (self.bottom + self.top) / 2.)
    }
    /// Test whether a point lies inside the box or on its edge.
    pub fn contains(self, p: Point) -> bool {
        p.x >= self.left - EPS
            && p.x <= self.right + EPS
            && p.y >= self.bottom - EPS
            && p.y <= self.top + EPS
    }
    pub(crate) fn range(self, x: bool) -> (f64, f64) {
        if x {
            (self.left, self.right)
        } else {
            (self.bottom, self.top)
        }
    }
    pub(crate) fn same(self, b: Self) -> bool {
        self.corners()[0].near(b.corners()[0]) && self.corners()[2].near(b.corners()[2])
    }
    pub(crate) fn intersection(self, b: Self) -> Option<Self> {
        let r = Self::new(
            self.left.max(b.left),
            self.bottom.max(b.bottom),
            self.right.min(b.right),
            self.top.min(b.top),
        );
        r.valid().then_some(r)
    }
}

/// Device colour components in the closed interval from zero to one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Color {
    /// Red, green, and blue.
    Rgb(f64, f64, f64),
    /// Cyan, magenta, yellow, and black.
    Cmyk(f64, f64, f64, f64),
    /// Black is zero.
    Gray(f64),
}
impl Color {
    /// Convert to a device RGB key. No colour profile is applied.
    pub fn rgb(self) -> Result<[u8; 3], RefusalReason> {
        let valid = |x: &f64| (0.0..=1.).contains(x);
        let rgb = match self {
            Self::Rgb(r, g, b) => [r, g, b],
            Self::Gray(g) => [g; 3],
            Self::Cmyk(c, m, y, k) if [c, m, y, k].iter().all(valid) => {
                [c, m, y].map(|v| (1. - v - k).max(0.))
            }
            _ => return Err(InvalidGeometry),
        };
        if !rgb.iter().all(valid) {
            return Err(InvalidGeometry);
        }
        Ok(rgb.map(|v| (v * 255.).round() as u8))
    }
}

/// One path command. Curve arguments are two controls and the endpoint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Start a subpath.
    MoveTo(Point),
    /// Draw a straight segment.
    LineTo(Point),
    /// Draw a cubic Bézier segment.
    CurveTo(Point, Point, Point),
    /// Append a closed rectangle.
    Rect(Rect),
    /// Connect the current point to the subpath start.
    Close,
}

/// A painted path. A missing paint disables that operation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    /// Drawing commands in paint order.
    pub commands: Vec<Command>,
    /// Stroke colour.
    pub stroke: Option<Color>,
    /// Fill colour.
    pub fill: Option<Color>,
    /// Alternating lengths of dashes and gaps. Empty means solid.
    pub dash: Vec<f64>,
    /// Active rectangular clip, if any.
    pub clip: Option<Rect>,
}
impl Path {
    /// Make an open or closed stroke.
    pub fn stroked(commands: Vec<Command>, color: Color) -> Self {
        Self {
            commands,
            stroke: Some(color),
            ..Self::default()
        }
    }
    /// Make a filled rectangle.
    pub fn filled(rect: Rect, color: Color) -> Self {
        Self {
            commands: vec![Command::Rect(rect)],
            fill: Some(color),
            ..Self::default()
        }
    }
    /// Bound the endpoints and control points of the path.
    pub fn bounds(&self) -> Option<Rect> {
        let mut b: Option<Rect> = None;
        let mut add = |p: Point| {
            b = Some(match b {
                None => Rect::from_points(p, p),
                Some(r) => Rect::new(
                    r.left.min(p.x),
                    r.bottom.min(p.y),
                    r.right.max(p.x),
                    r.top.max(p.y),
                ),
            })
        };
        for cmd in &self.commands {
            match *cmd {
                Command::MoveTo(p) | Command::LineTo(p) => add(p),
                Command::Rect(r) => r.corners().into_iter().for_each(&mut add),
                Command::CurveTo(p, q, r) => [p, q, r].into_iter().for_each(&mut add),
                Command::Close => {}
            }
        }
        b
    }
    pub(crate) fn rectangle(&self) -> Option<Rect> {
        use Command::*;
        match self.commands.as_slice() {
            [Rect(r)] | [Rect(r), Close] => Some(*r),
            [MoveTo(a), LineTo(b), LineTo(c), LineTo(d), tail @ ..]
                if ((tail.is_empty() && self.fill.is_some())
                    || matches!(tail, [Close])
                    || matches!(tail,[LineTo(e)]|[LineTo(e),Close] if e.near(*a)))
                    && ((a.x == b.x && b.y == c.y && c.x == d.x && d.y == a.y)
                        || (a.y == b.y && b.x == c.x && c.y == d.y && d.x == a.x)) =>
            {
                Some(crate::Rect::from_points(*a, *c))
            }
            _ => None,
        }
    }
    pub(crate) fn segments(&self) -> Vec<(Point, Point)> {
        let (mut start, mut last) = (Point::default(), Point::default());
        let mut out = Vec::new();
        for cmd in &self.commands {
            match *cmd {
                Command::MoveTo(p) => {
                    last = p;
                    start = p
                }
                Command::LineTo(p) => {
                    out.push((last, p));
                    last = p
                }
                Command::Close => {
                    if last != start {
                        out.push((last, start))
                    }
                    last = start
                }
                Command::Rect(r) => {
                    let c = r.corners();
                    for i in 0..4 {
                        out.push((c[i], c[(i + 1) % 4]))
                    }
                    last = c[0];
                    start = last
                }
                Command::CurveTo(_, _, p) => last = p,
            }
        }
        out
    }
    fn validate(&self) -> Result<(), RefusalReason> {
        if self.commands.is_empty()
            || self.stroke.or(self.fill).is_none()
            || self.clip.is_some_and(|r| !r.valid())
            || self.dash.len() > 64
            || self.dash.iter().any(|d| !(0.0..=1e6).contains(d))
            || (!self.dash.is_empty() && self.dash.iter().all(|d| *d == 0.))
        {
            return Err(InvalidGeometry);
        }
        for c in [self.stroke, self.fill].into_iter().flatten() {
            c.rgb()?;
        }
        let mut started = false;
        for cmd in &self.commands {
            let valid = match *cmd {
                Command::MoveTo(p) => {
                    started = true;
                    p.valid()
                }
                Command::Rect(r) => {
                    started = true;
                    r.valid()
                }
                Command::LineTo(p) => started && p.valid(),
                Command::CurveTo(a, b, c) => started && a.valid() && b.valid() && c.valid(),
                Command::Close => started,
            };
            if !valid {
                return Err(InvalidGeometry);
            }
        }
        if !self
            .commands
            .iter()
            .all(|c| matches!(c, Command::MoveTo(_)))
            && self
                .bounds()
                .is_none_or(|r| r.width() == 0. && r.height() == 0.)
        {
            return Err(InvalidGeometry);
        }
        Ok(())
    }
}

/// Positioned text. Use the centre of the text box as the position.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpan {
    /// Text as printed.
    pub text: String,
    /// Text box in figure coordinates.
    pub bounds: Rect,
}
impl TextSpan {
    /// Make a span with a known centre and estimated dimensions.
    pub fn centered(text: impl Into<String>, x: f64, y: f64) -> Self {
        let text = text.into();
        let half = text.chars().count() as f64 * 2.5;
        Self {
            text,
            bounds: Rect::new(x - half, y - 5., x + half, y + 5.),
        }
    }
}

/// Input for a single figure. A figure can contain several panels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Figure {
    /// Paths in drawing order.
    pub paths: Vec<Path>,
    /// Tick labels, legend text, and titles.
    pub text: Vec<TextSpan>,
    /// The figure includes raster images.
    pub raster: bool,
}
impl Figure {
    pub(crate) fn subpaths(&self) -> Result<std::borrow::Cow<'_, Self>, RefusalReason> {
        use Command::{MoveTo, Rect};
        let compound = |p: &Path| {
            matches!(p.commands.as_slice(), [MoveTo(_)])
                || p.commands
                    .iter()
                    .skip(1)
                    .any(|c| matches!(c, MoveTo(_) | Rect(_)))
                    && crate::extract::scatter::marker(p).is_none()
        };
        if !self.paths.iter().any(compound) {
            return Ok(std::borrow::Cow::Borrowed(self));
        }
        let mut paths = Vec::new();
        for p in &self.paths {
            if !compound(p) {
                paths.push(p.clone());
                continue;
            }
            for commands in p
                .commands
                .chunk_by(|_, next| !matches!(next, MoveTo(_) | Rect(_)))
            {
                if matches!(commands, [MoveTo(_)]) {
                    continue;
                }
                if paths.len() >= 16384 {
                    return Err(BudgetExceeded);
                }
                paths.push(Path {
                    commands: commands.to_vec(),
                    stroke: p.stroke,
                    fill: p.fill,
                    dash: p.dash.clone(),
                    clip: p.clip,
                })
            }
        }
        let result = Self {
            paths,
            text: self.text.clone(),
            raster: self.raster,
        };
        result.validate()?;
        Ok(std::borrow::Cow::Owned(result))
    }
    pub(crate) fn validate(&self) -> Result<(), RefusalReason> {
        let mut count = self.paths.len().saturating_add(self.text.len());
        if count > MAX_ELEMENTS || self.text.len() > 2048 || self.paths.len() > 16384 {
            return Err(BudgetExceeded);
        }
        for path in &self.paths {
            count = count.saturating_add(path.commands.len());
            if count > MAX_ELEMENTS {
                return Err(BudgetExceeded);
            }
            path.validate()?;
        }
        for span in &self.text {
            if span.text.len() > MAX_TEXT {
                return Err(BudgetExceeded);
            }
            if !span.bounds.valid() || span.text.trim().is_empty() {
                return Err(InvalidGeometry);
            }
        }
        Ok(())
    }
}
