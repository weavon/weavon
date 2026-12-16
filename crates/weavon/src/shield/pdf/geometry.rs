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
