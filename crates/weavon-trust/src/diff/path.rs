use super::geometry::{Extent, Matrix, Point, Side, apply};

const ROUNDING: f64 = 1e-3;

#[derive(Debug, Clone, Default)]
pub(super) struct Path {
    pub(super) lines: Vec<Side>,
    pub(super) control_lines: Vec<Side>,
    pub(super) curves: usize,
    closes: Vec<Side>,
    parts: usize,
    start: Point,
    at: Point,
}

impl Path {
    pub(super) fn rectangle(corners: [f64; 4], matrix: Matrix) -> Self {
        let mut path = Path::default();
        path.add_rectangle(corners, matrix);
        path
    }

    pub(super) fn add_rectangle(&mut self, [x0, y0, x1, y1]: [f64; 4], matrix: Matrix) {
        self.move_to(apply(matrix, [x0, y0]));
        for corner in [[x1, y0], [x1, y1], [x0, y1]] {
            self.line_to(apply(matrix, corner));
        }
        self.close();
    }

    pub(super) fn move_to(&mut self, point: Point) {
        self.end_part();
        self.parts += 1;
        (self.start, self.at) = (point, point);
    }

    pub(super) fn line_to(&mut self, point: Point) {
        if self.parts == 0 {
            self.move_to(point);
        }
        self.lines.push([self.at, point]);
        self.at = point;
    }

    pub(super) fn curve_to(&mut self, points: &[Point]) {
        if self.parts == 0 {
            self.move_to(points[0]);
        }
        for &point in points {
            self.control_lines.push([self.at, point]);
            self.at = point;
        }
        self.curves += 1;
    }

    pub(super) fn close(&mut self) {
        self.line_to(self.start);
    }

    fn end_part(&mut self) {
        if self.at != self.start {
            self.closes.push([self.at, self.start]);
        }
    }

    pub(super) fn end(&mut self) {
        self.end_part();
        self.at = self.start;
    }

    pub(super) fn drawn(&self) -> impl Iterator<Item = Side> {
        self.lines.iter().chain(&self.control_lines).copied()
    }

    fn outline(&self) -> impl Iterator<Item = Side> {
        self.drawn().chain(self.closes.iter().copied())
    }

    pub(super) fn len(&self) -> usize {
        self.lines.len() + self.control_lines.len() + self.closes.len()
    }

    pub(super) fn extent(&self) -> Option<Extent> {
        let lines = [&self.lines, &self.control_lines];
        lines.into_iter().fold(None, |extent, lines| {
            Extent::around(extent, lines.as_flattened())
        })
    }

    pub(super) fn as_rectangle(&self) -> Option<Extent> {
        let extent = self.extent()?;
        let near = |a: f64, b: f64| (a - b).abs() <= ROUNDING;
        let sides = || self.outline().filter(|[from, to]| from != to);
        let mut has_turn = sides().map(|[from, to]| !near(from[0], to[0]) && !near(from[1], to[1]));
        let Extent { low, high } = extent;
        let corners = [low, high, [low[0], high[1]], [high[0], low[1]]];
        let mut has_corner = corners.into_iter().map(|corner| {
            let is_corner = |[from, _]: Side| near(from[0], corner[0]) && near(from[1], corner[1]);
            sides().any(is_corner)
        });
        let is_rectangle = self.parts == 1
            && sides().count() == 4
            && !has_turn.any(|has_turn| has_turn)
            && has_corner.all(|has_corner| has_corner);
        is_rectangle.then_some(extent)
    }

    pub(super) fn holds(&self, [x, y]: Point, is_even_odd: bool) -> bool {
        let (mut crossings, mut turns) = (0usize, 0i64);
        for [from, to] in self.outline() {
            if (from[1] > y) == (to[1] > y) {
                continue;
            }
            let share = (y - from[1]) / (to[1] - from[1]);
            if from[0] + share * (to[0] - from[0]) > x {
                crossings += 1;
                turns += if to[1] > from[1] { 1 } else { -1 };
            }
        }
        match is_even_odd {
            true => crossings % 2 == 1,
            false => turns != 0,
        }
    }

    pub(super) fn touches(&self, area: Extent, is_even_odd: bool) -> bool {
        self.holds(area.center(), is_even_odd)
            || self.outline().any(|side| area.part_of(side).is_some())
    }
}
