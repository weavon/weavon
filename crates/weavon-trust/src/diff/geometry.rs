use weavon_cos::Rect;

const MARGIN: f64 = 3.0;
const MARGIN_SHARE: f64 = 0.2;

pub(super) type Matrix = [f64; 6];
pub(super) type Point = [f64; 2];
pub(super) type Side = [Point; 2];

pub(super) const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

pub(super) fn product(first: Matrix, then: Matrix) -> Matrix {
    let [a, b, c, d, e, f] = first;
    let ([a, b], [c, d]) = (turn(then, [a, b]), turn(then, [c, d]));
    let [e, f] = apply(then, [e, f]);
    [a, b, c, d, e, f]
}

pub(super) fn apply(matrix: Matrix, point: Point) -> Point {
    let [x, y] = turn(matrix, point);
    [x + matrix[4], y + matrix[5]]
}

pub(super) fn turn([a, b, c, d, ..]: Matrix, [x, y]: Point) -> Point {
    [x * a + y * c, x * b + y * d]
}

pub(super) fn scale([a, b, c, d, ..]: Matrix) -> f64 {
    a.hypot(b).max(c.hypot(d))
}

pub(super) fn length([x, y]: Point) -> f64 {
    x.hypot(y)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Extent {
    pub(super) low: Point,
    pub(super) high: Point,
}

impl From<Rect> for Extent {
    fn from(rect: Rect) -> Self {
        let [x0, y0, x1, y1] = rect.coords();
        Extent {
            low: [x0, y0],
            high: [x1, y1],
        }
    }
}

impl Extent {
    /// Returns the least extent that holds `inside` and `points`.
    pub(super) fn around(inside: Option<Extent>, points: &[Point]) -> Option<Self> {
        let mut extent = inside;
        for &point in points {
            let own = Extent {
                low: point,
                high: point,
            };
            extent = Some(extent.map_or(own, |extent| extent.with(own)));
        }
        extent
    }

    pub(super) fn of_box([x0, y0, x1, y1]: [f64; 4], matrix: Matrix) -> Option<Self> {
        let corners = [[x0, y0], [x1, y0], [x0, y1], [x1, y1]];
        Self::around(None, &corners.map(|corner| apply(matrix, corner)))
    }

    pub(super) fn size(&self) -> [f64; 2] {
        [self.high[0] - self.low[0], self.high[1] - self.low[1]]
    }

    pub(super) fn with(self, other: Extent) -> Extent {
        Extent {
            low: [0, 1].map(|axis| self.low[axis].min(other.low[axis])),
            high: [0, 1].map(|axis| self.high[axis].max(other.high[axis])),
        }
    }

    pub(super) fn common(self, other: Extent) -> Extent {
        Extent {
            low: [0, 1].map(|axis| self.low[axis].max(other.low[axis])),
            high: [0, 1].map(|axis| self.high[axis].min(other.high[axis])),
        }
    }

    pub(super) fn grown(self, margin: f64) -> Extent {
        Extent {
            low: self.low.map(|at| at - margin),
            high: self.high.map(|at| at + margin),
        }
    }

    pub(super) fn holds(&self, point: Point) -> bool {
        [0, 1]
            .iter()
            .all(|&axis| self.low[axis] <= point[axis] && point[axis] <= self.high[axis])
    }

    pub(super) fn holds_all(&self, other: Extent) -> bool {
        self.holds(other.low) && self.holds(other.high)
    }

    pub(super) fn touches(&self, other: Extent) -> bool {
        let Extent { low, high } = self.common(other);
        low[0] <= high[0] && low[1] <= high[1]
    }

    pub(super) fn covers(&self, rect: Rect) -> bool {
        self.holds_all(inner(rect).into())
    }

    pub(super) fn center(&self) -> Point {
        [0, 1].map(|axis| (self.low[axis] + self.high[axis]) / 2.0)
    }

    pub(super) fn rect(&self) -> Option<Rect> {
        Rect::new(self.low[0], self.low[1], self.high[0], self.high[1])
    }

    pub(super) fn part_of(&self, [from, to]: Side) -> Option<Side> {
        let way = [to[0] - from[0], to[1] - from[1]];
        let (mut first, mut last) = (0.0f64, 1.0f64);
        for axis in [0, 1] {
            if way[axis] == 0.0 {
                if from[axis] < self.low[axis] || from[axis] > self.high[axis] {
                    return None;
                }
                continue;
            }
            let low = (self.low[axis] - from[axis]) / way[axis];
            let high = (self.high[axis] - from[axis]) / way[axis];
            first = first.max(low.min(high));
            last = last.min(low.max(high));
        }
        let at = |share: f64| [from[0] + share * way[0], from[1] + share * way[1]];
        (first <= last).then(|| [at(first), at(last)])
    }
}

pub(super) fn inner(rect: Rect) -> Rect {
    let [x0, y0, x1, y1] = rect.coords();
    let edge = |side: f64| (side * MARGIN_SHARE).min(MARGIN);
    let (dx, dy) = (edge(x1 - x0), edge(y1 - y0));
    Rect::new(x0 + dx, y0 + dy, x1 - dx, y1 - dy).unwrap_or(rect)
}

pub(super) fn overlap(first: Rect, second: Rect) -> bool {
    let [ax0, ay0, ax1, ay1] = first.coords();
    let [bx0, by0, bx1, by1] = second.coords();
    ax0 < bx1 && bx0 < ax1 && ay0 < by1 && by0 < ay1
}
