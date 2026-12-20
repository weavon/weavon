//! The matrices and the areas of a content stream (ISO 32000-1, clause
//! 8.3).

pub(super) type Matrix = [f64; 6];

pub(super) const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

pub(super) fn multiply(first: Matrix, second: Matrix) -> Matrix {
    let [a, b, c, d, e, f] = first;
    let [a2, b2, c2, d2, e2, f2] = second;
    [
        a * a2 + b * c2,
        a * b2 + b * d2,
        c * a2 + d * c2,
        c * b2 + d * d2,
        e * a2 + f * c2 + e2,
        e * b2 + f * d2 + f2,
    ]
}

pub(super) fn apply(matrix: Matrix, x: f64, y: f64) -> (f64, f64) {
    let [a, b, c, d, e, f] = matrix;
    (a * x + c * y + e, b * x + d * y + f)
}

pub(super) type Area = [f64; 4];

pub(super) fn contains(area: Area, (x, y): (f64, f64)) -> bool {
    x >= area[0] - 0.5 && x <= area[2] + 0.5 && y >= area[1] - 0.5 && y <= area[3] + 0.5
}

pub(super) fn transform_area(matrix: Matrix, area: Area) -> Area {
    let corners = [
        apply(matrix, area[0], area[1]),
        apply(matrix, area[2], area[1]),
        apply(matrix, area[0], area[3]),
        apply(matrix, area[2], area[3]),
    ];
    corners
        .iter()
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |out, &(x, y)| {
            [out[0].min(x), out[1].min(y), out[2].max(x), out[3].max(y)]
        })
}

pub(super) fn intersect(first: Area, second: Area) -> Area {
    [
        first[0].max(second[0]),
        first[1].max(second[1]),
        first[2].min(second[2]),
        first[3].min(second[3]),
    ]
}

/// The subpaths of a path as the box around them. A subpath with almost no
/// area, such as a diagonal line, does not count, because its box is large.
#[derive(Clone, Copy)]
pub(super) struct Path {
    filled: Option<Area>,
    subpath: Subpath,
}

#[derive(Clone, Copy)]
struct Subpath {
    area: Area,
    first: (f64, f64),
    last: (f64, f64),
    /// The integrals of the winding number, and of the winding number times
    /// the distance from `first` along each axis. The first one alone is zero
    /// for two loops that turn in opposite directions.
    integrals: [f64; 3],
}

impl Path {
    pub(super) fn start((x, y): (f64, f64)) -> Self {
        Path {
            filled: None,
            subpath: Subpath {
                area: [x, y, x, y],
                first: (x, y),
                last: (x, y),
                integrals: [0.0; 3],
            },
        }
    }

    pub(super) fn move_to(&mut self, point: (f64, f64)) {
        *self = Path {
            filled: self.area(),
            ..Path::start(point)
        };
    }

    pub(super) fn line_to(&mut self, (x, y): (f64, f64)) {
        let path = &mut self.subpath;
        let start = (path.last.0 - path.first.0, path.last.1 - path.first.1);
        let end = (x - path.first.0, y - path.first.1);
        let triangle = (start.0 * end.1 - end.0 * start.1) / 2.0;
        path.integrals[0] += triangle;
        path.integrals[1] += triangle * (start.0 + end.0) / 3.0;
        path.integrals[2] += triangle * (start.1 + end.1) / 3.0;
        let [x1, y1, x2, y2] = path.area;
        path.area = [x1.min(x), y1.min(y), x2.max(x), y2.max(y)];
        path.last = (x, y);
    }

    /// Returns the box around the subpaths that have an area.
    pub(super) fn area(&self) -> Option<Area> {
        let area = self.subpath.is_filled().then_some(self.subpath.area);
        match (self.filled, area) {
            (Some([x1, y1, x2, y2]), Some(area)) => Some([
                x1.min(area[0]),
                y1.min(area[1]),
                x2.max(area[2]),
                y2.max(area[3]),
            ]),
            (filled, area) => filled.or(area),
        }
    }
}

impl Subpath {
    /// Tells if the subpath fills a part of its box that is not tiny.
    fn is_filled(&self) -> bool {
        let [x1, y1, x2, y2] = self.area;
        let (width, height) = (x2 - x1, y2 - y1);
        let [total, across, up] = self.integrals;
        let across = across - total * ((x1 + x2) / 2.0 - self.first.0);
        let up = up - total * ((y1 + y2) / 2.0 - self.first.1);
        let part = 0.02 * width * height;
        total.abs() > part || across.abs() > part * width || up.abs() > part * height
    }
}

/// Returns five points at equal steps from `start` to `end`.
pub(super) fn samples(start: (f64, f64), end: (f64, f64)) -> [(f64, f64); 5] {
    [0.0, 0.25, 0.5, 0.75, 1.0].map(|t| {
        (
            start.0 + (end.0 - start.0) * t,
            start.1 + (end.1 - start.1) * t,
        )
    })
}

/// Tells if less than two of the five sample points are in `area`.
pub(super) fn mostly_outside(area: Area, points: &[(f64, f64); 5]) -> bool {
    points
        .iter()
        .filter(|&&point| contains(area, point))
        .count()
        < 2
}

pub(super) fn mostly_inside(area: Area, points: &[(f64, f64); 5]) -> bool {
    points
        .iter()
        .filter(|&&point| contains(area, point))
        .count()
        >= 3
}
