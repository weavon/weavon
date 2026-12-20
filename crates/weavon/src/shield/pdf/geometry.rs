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

/// Tells if `area` is too narrow to show text or to hide text.
pub(super) fn is_thin(area: Area) -> bool {
    area[2] - area[0] < 0.5 || area[3] - area[1] < 0.5
}

/// A path as the box around its points. The box of a path such as a diagonal
/// line is large, but the path itself has no area.
#[derive(Clone, Copy)]
pub(super) struct Path {
    area: Area,
    first: (f64, f64),
    last: (f64, f64),
    /// Two times the area of the finished subpaths, and the signed sum of
    /// the subpath that is open.
    finished: f64,
    open: f64,
}

impl Path {
    pub(super) fn start((x, y): (f64, f64)) -> Self {
        Path {
            area: [x, y, x, y],
            first: (x, y),
            last: (x, y),
            finished: 0.0,
            open: 0.0,
        }
    }

    pub(super) fn move_to(&mut self, point: (f64, f64)) {
        self.finished = self.twice_the_area();
        self.open = 0.0;
        self.grow(point);
        self.first = point;
        self.last = point;
    }

    pub(super) fn line_to(&mut self, point: (f64, f64)) {
        self.open += self.cross(self.last, point);
        self.grow(point);
        self.last = point;
    }

    fn grow(&mut self, (x, y): (f64, f64)) {
        let [x1, y1, x2, y2] = self.area;
        self.area = [x1.min(x), y1.min(y), x2.max(x), y2.max(y)];
    }

    fn cross(&self, from: (f64, f64), to: (f64, f64)) -> f64 {
        let (x, y) = self.first;
        (from.0 - x) * (to.1 - y) - (to.0 - x) * (from.1 - y)
    }

    fn twice_the_area(&self) -> f64 {
        self.finished + self.open.abs()
    }

    /// Returns the box of the path, or `None` when the path is thin.
    pub(super) fn area(&self) -> Option<Area> {
        let [x1, y1, x2, y2] = self.area;
        let length = (x2 - x1).hypot(y2 - y1);
        let thin = is_thin(self.area) || self.twice_the_area() / 2.0 < 0.5 * length;
        (!thin).then_some(self.area)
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
