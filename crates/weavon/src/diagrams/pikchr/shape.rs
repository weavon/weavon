//! The objects of a Pikchr drawing, their sizes and their anchor points.
//!
//! All sizes are in inches and the y axis points up, as in the source.

use crate::diagrams::svg::{FONT_SIZE, LINE_HEIGHT, bold_text_width, mono_text_width, text_width};

/// The pixels of one inch when the variable `scale` is 1.
pub(super) const PIXELS: f64 = 128.0;

pub(super) type Point = (f64, f64);

pub(super) fn add(a: Point, b: Point) -> Point {
    (a.0 + b.0, a.1 + b.1)
}

pub(super) fn sub(a: Point, b: Point) -> Point {
    (a.0 - b.0, a.1 - b.1)
}

/// The point at the part `t` of the way from `a` to `b`.
pub(super) fn between(t: f64, a: Point, b: Point) -> Point {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// The center and the radius of the circle of an arc. A quarter of the
/// circle joins the two ends when the arc has no radius.
pub(super) fn arc_center(arc: &Object, from: Point, to: Point) -> Option<(Point, f64)> {
    let (x, y) = sub(to, from);
    let chord = x.hypot(y);
    if chord <= 1e-9 || !chord.is_finite() {
        return None;
    }
    let radius = if arc.radius > 0.0 {
        arc.radius.max(chord / 2.0)
    } else {
        chord * std::f64::consts::FRAC_1_SQRT_2
    };
    let height = (radius * radius - chord * chord / 4.0).max(0.0).sqrt();
    let part = if arc.clockwise { -height } else { height } / chord;
    let middle = between(0.5, from, to);
    Some((add(middle, (-y * part, x * part)), radius))
}

/// The vector of a compass angle, clockwise from north.
pub(super) fn heading(angle: f64, length: f64) -> Point {
    let (sin, cos) = angle.to_radians().sin_cos();
    // Quarter turns are exact, so a line to the east stays level.
    let exact = |value: f64| if value.abs() < 1e-12 { 0.0 } else { value };
    (exact(sin) * length, exact(cos) * length)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Right,
    Down,
    Left,
    Up,
}

impl Direction {
    pub(super) fn parse(word: &str) -> Option<Direction> {
        Some(match word {
            "right" => Direction::Right,
            "down" => Direction::Down,
            "left" => Direction::Left,
            "up" => Direction::Up,
            _ => return None,
        })
    }

    pub(super) fn vector(self) -> Point {
        match self {
            Direction::Right => (1.0, 0.0),
            Direction::Down => (0.0, -1.0),
            Direction::Left => (-1.0, 0.0),
            Direction::Up => (0.0, 1.0),
        }
    }

    pub(super) fn horizontal(self) -> bool {
        matches!(self, Direction::Right | Direction::Left)
    }

    /// The direction that is nearest to a vector.
    pub(super) fn of(vector: Point) -> Direction {
        if vector.0.abs() >= vector.1.abs() {
            if vector.0 >= 0.0 {
                Direction::Right
            } else {
                Direction::Left
            }
        } else if vector.1 >= 0.0 {
            Direction::Up
        } else {
            Direction::Down
        }
    }
}

/// An anchor point of an object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Edge {
    Start,
    End,
    /// The side or the corner that each sign points to. `(0, 0)` is the
    /// center.
    Compass(f64, f64),
}

impl Edge {
    pub(super) fn parse(word: &str) -> Option<Edge> {
        let (x, y) = weavon_ast::match_name! { word,
            "start" => return Some(Edge::Start),
            "end" => return Some(Edge::End),
            "n" | "north" | "t" | "top" | "up" => (0.0, 1.0),
            "ne" => (1.0, 1.0),
            "e" | "east" | "right" => (1.0, 0.0),
            "se" => (1.0, -1.0),
            "s" | "south" | "b" | "bot" | "bottom" | "down" => (0.0, -1.0),
            "sw" => (-1.0, -1.0),
            "w" | "west" | "left" => (-1.0, 0.0),
            "nw" => (-1.0, 1.0),
            "c" | "center" => (0.0, 0.0),
            _ => return None,
        };
        Some(Edge::Compass(x, y))
    }

    /// The compass angle of a side or a corner.
    pub(super) fn angle(self) -> Option<f64> {
        match self {
            Edge::Compass(x, y) if (x, y) != (0.0, 0.0) => Some(x.atan2(y).to_degrees()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Class {
    Arc,
    Arrow,
    Box,
    Circle,
    Cylinder,
    Diamond,
    Dot,
    Ellipse,
    File,
    Line,
    Move,
    Oval,
    Spline,
    Text,
    /// A block `[...]`.
    Block,
    /// A label for a position. No ordinal counts it.
    Place,
}

impl Class {
    pub(super) fn parse(word: &str) -> Option<Class> {
        Some(weavon_ast::match_name! { word,
            "arc" => Class::Arc,
            "arrow" => Class::Arrow,
            "box" => Class::Box,
            "circle" => Class::Circle,
            "cylinder" => Class::Cylinder,
            "diamond" => Class::Diamond,
            "dot" => Class::Dot,
            "ellipse" => Class::Ellipse,
            "file" => Class::File,
            "line" => Class::Line,
            "move" => Class::Move,
            "oval" => Class::Oval,
            "spline" => Class::Spline,
            "text" => Class::Text,
            _ => return None,
        })
    }

    pub(super) fn is_line(self) -> bool {
        matches!(
            self,
            Class::Arc | Class::Arrow | Class::Line | Class::Move | Class::Spline
        )
    }
}

/// The horizontal place of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Justify {
    #[default]
    Center,
    Left,
    Right,
}

/// The vertical place of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    Above,
    Center,
    Below,
}

#[derive(Debug, Clone)]
pub(super) struct Label {
    pub(super) text: String,
    /// `None` when the source does not set the row.
    pub(super) row: Option<Row>,
    pub(super) justify: Justify,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) mono: bool,
    pub(super) aligned: bool,
    /// From -2 (`small small`) to 2 (`big big`).
    pub(super) size: i32,
}

impl Label {
    pub(super) fn new(text: String) -> Label {
        Label {
            text,
            row: None,
            justify: Justify::Center,
            bold: false,
            italic: false,
            mono: false,
            aligned: false,
            size: 0,
        }
    }
}

/// The font and the pixels of the drawing at one place of the source.
#[derive(Debug, Clone, Copy)]
pub(super) struct Metrics {
    /// The pixels of one inch.
    pub(super) pixels: f64,
    /// The variable `fontscale`.
    pub(super) font: f64,
    /// The variable `charwid`, as a part of its default value.
    pub(super) wide: f64,
    /// The variable `charht`, as a part of its default value.
    pub(super) high: f64,
}

impl Metrics {
    /// The font size of a label in pixels.
    pub(super) fn font_size(&self, label: &Label) -> f64 {
        FONT_SIZE * self.font * 1.25f64.powi(label.size)
    }

    /// The width and the height of a label in inches.
    fn label_size(&self, label: &Label) -> Point {
        let width = if label.mono {
            mono_text_width(&label.text)
        } else if label.bold {
            bold_text_width(&label.text)
        } else {
            text_width(&label.text)
        };
        let part = self.font_size(label) / FONT_SIZE / self.pixels;
        (width * part * self.wide, LINE_HEIGHT * part * self.high)
    }

    /// The width of one character in inches.
    fn char_width(&self) -> f64 {
        8.0 * self.font * self.wide / self.pixels
    }
}

/// One label with its place relative to the anchor point of the texts.
pub(super) struct Placed<'a> {
    pub(super) label: &'a Label,
    /// The distance of its middle above the anchor point.
    pub(super) rise: f64,
    pub(super) size: Point,
}

/// Puts the labels in rows. Labels of one row group stand below each other
/// when they have the same justification.
pub(super) fn place_labels<'a>(
    labels: &'a [Label],
    metrics: &Metrics,
    gap: f64,
) -> Vec<Placed<'a>> {
    let count = labels.len();
    let marked = labels.iter().any(|label| label.row.is_some());
    let row = |index: usize, label: &Label| {
        label.row.unwrap_or_else(|| {
            if marked {
                let other = labels.get(1usize.wrapping_sub(index)).and_then(|l| l.row);
                return match other.filter(|_| count == 2) {
                    Some(Row::Above) => Row::Below,
                    Some(Row::Below) => Row::Above,
                    _ => Row::Center,
                };
            }
            match (2 * index + 1).cmp(&count) {
                std::cmp::Ordering::Less => Row::Above,
                std::cmp::Ordering::Equal => Row::Center,
                std::cmp::Ordering::Greater => Row::Below,
            }
        })
    };
    let placed: Vec<(Row, Placed<'a>)> = labels
        .iter()
        .enumerate()
        .map(|(index, label)| {
            let size = metrics.label_size(label);
            (
                row(index, label),
                Placed {
                    label,
                    rise: 0.0,
                    size,
                },
            )
        })
        .collect();
    // Without a mark the labels are one stack, also with another
    // justification.
    let same_stack = |a: &Placed<'_>, b: &Placed<'_>| !marked || a.label.justify == b.label.justify;
    let height = |of: Row, item: &Placed<'_>, range: std::ops::Range<usize>| -> f64 {
        placed[range]
            .iter()
            .filter(|(row, other)| *row == of && same_stack(item, other))
            .map(|(_, other)| other.size.1)
            .sum()
    };
    let center = placed
        .iter()
        .filter(|(row, _)| *row == Row::Center)
        .map(|(_, item)| height(Row::Center, item, 0..count))
        .fold(2.0 * gap, f64::max)
        / 2.0;
    placed
        .iter()
        .enumerate()
        .map(|(index, (row, item))| {
            let before = height(*row, item, 0..index);
            let after = height(*row, item, index + 1..count);
            let rise = match row {
                Row::Above => center + after + item.size.1 / 2.0,
                Row::Center => (after - before) / 2.0,
                Row::Below => -center - before - item.size.1 / 2.0,
            };
            Placed {
                label: item.label,
                rise,
                size: item.size,
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
pub(super) struct Object {
    pub(super) class: Class,
    pub(super) name: Option<String>,
    pub(super) labels: Vec<Label>,
    pub(super) center: Point,
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) radius: f64,
    pub(super) thickness: f64,
    pub(super) color: f64,
    pub(super) fill: f64,
    /// The length of a dash, or 0.
    pub(super) dashed: f64,
    /// The distance between two dots, or 0.
    pub(super) dotted: f64,
    pub(super) start_arrow: bool,
    pub(super) end_arrow: bool,
    pub(super) clockwise: bool,
    pub(super) closed: bool,
    pub(super) invisible: bool,
    /// The direction at the start and at the end.
    pub(super) enter: Direction,
    pub(super) exit: Direction,
    /// The points of a line object.
    pub(super) path: Vec<Point>,
    /// The size of one step of a line object without a path.
    pub(super) step: Point,
    /// Whether the source gives the path.
    pub(super) has_path: bool,
    /// The objects of a block.
    pub(super) children: Vec<usize>,
    /// Objects with a lower layer are drawn first.
    pub(super) layer: i64,
}

impl Object {
    pub(super) fn new(class: Class, direction: Direction) -> Object {
        Object {
            class,
            name: None,
            labels: Vec::new(),
            center: (0.0, 0.0),
            width: 0.0,
            height: 0.0,
            radius: 0.0,
            thickness: 0.0,
            color: 0.0,
            fill: -1.0,
            dashed: 0.0,
            dotted: 0.0,
            start_arrow: false,
            end_arrow: class == Class::Arrow,
            clockwise: false,
            closed: false,
            invisible: false,
            enter: direction,
            exit: direction,
            path: Vec::new(),
            step: (0.0, 0.0),
            has_path: false,
            children: Vec::new(),
            layer: 0,
        }
    }

    pub(super) fn move_by(&mut self, delta: Point) {
        self.center = add(self.center, delta);
        for point in &mut self.path {
            *point = add(*point, delta);
        }
    }

    /// The radius of the corners, not more than the size permits.
    pub(super) fn corner(&self) -> f64 {
        let half = self.width.min(self.height) / 2.0;
        match self.class {
            Class::Box => self.radius.clamp(0.0, half.max(0.0)),
            Class::Oval => half,
            _ => 0.0,
        }
    }

    /// The size of the folded corner of a file.
    pub(super) fn fold(&self) -> f64 {
        let half = (self.width.min(self.height) / 2.0).max(0.0);
        self.radius.clamp(0.0, half)
    }

    /// The half height of the ellipse at the top of a cylinder.
    pub(super) fn rim(&self) -> f64 {
        self.radius.clamp(0.0, (self.height / 4.0).max(0.0))
    }

    /// The center of the texts.
    pub(super) fn text_anchor(&self) -> Point {
        let down = if self.class == Class::Cylinder {
            0.75 * self.rim()
        } else {
            0.0
        };
        (self.center.0, self.center.1 - down)
    }

    pub(super) fn anchor(&self, edge: Edge) -> Point {
        let outward = |direction: Direction, sign: f64| {
            let (x, y) = direction.vector();
            self.anchor(Edge::Compass(x * sign, y * sign))
        };
        let (x, y) = match edge {
            Edge::Start => {
                return match self.path.first() {
                    Some(&start) => start,
                    None => outward(self.enter, -1.0),
                };
            }
            Edge::End => {
                return match self.path.last() {
                    Some(&end) if !self.closed => end,
                    _ => outward(self.exit, 1.0),
                };
            }
            Edge::Compass(x, y) => (x, y),
        };
        let (mut half_x, mut half_y) = (self.width / 2.0, self.height / 2.0);
        if x != 0.0 && y != 0.0 {
            // The part of a rounded corner that a diagonal cuts away.
            let cut = 1.0 - std::f64::consts::FRAC_1_SQRT_2;
            match self.class {
                Class::Circle | Class::Ellipse | Class::Dot => {
                    half_x -= half_x * cut;
                    half_y -= half_y * cut;
                }
                Class::Diamond => (half_x, half_y) = (half_x / 2.0, half_y / 2.0),
                Class::Cylinder => half_y -= self.rim(),
                Class::File if x > 0.0 && y > 0.0 => {
                    half_x -= self.fold() / 2.0;
                    half_y -= self.fold() / 2.0;
                }
                _ => {
                    half_x -= self.corner() * cut;
                    half_y -= self.corner() * cut;
                }
            }
        }
        add(self.center, (x * half_x, y * half_y))
    }

    /// Whether the outline of a block object holds a point.
    fn holds(&self, point: Point) -> bool {
        let (x, y) = sub(point, self.center);
        let (x, y) = (x.abs(), y.abs());
        let (half_x, half_y) = (self.width / 2.0, self.height / 2.0);
        match self.class {
            Class::Circle | Class::Ellipse => (x / half_x).hypot(y / half_y) <= 1.0,
            Class::Diamond => x / half_x + y / half_y <= 1.0,
            Class::Cylinder => {
                let rim = self.rim() * (1.0 - (x / half_x).powi(2)).max(0.0).sqrt();
                x <= half_x && y <= half_y - self.rim() + rim
            }
            _ => {
                let corner = self.corner();
                let (over_x, over_y) = (x - half_x + corner, y - half_y + corner);
                x <= half_x
                    && y <= half_y
                    && (over_x <= 0.0 || over_y <= 0.0 || over_x.hypot(over_y) <= corner)
            }
        }
    }

    /// Whether `chop` shortens a line that ends at the center.
    pub(super) fn chops(&self) -> bool {
        matches!(
            self.class,
            Class::Box
                | Class::Circle
                | Class::Cylinder
                | Class::Diamond
                | Class::Ellipse
                | Class::File
                | Class::Oval
        ) && self.width > 0.0
            && self.height > 0.0
    }

    /// The point where a line from the center to `target` leaves the
    /// outline.
    pub(super) fn border(&self, target: Point) -> Point {
        let way = sub(target, self.center);
        let length = way.0.hypot(way.1);
        if length <= 0.0 || !length.is_finite() {
            return target;
        }
        let part = (self.width + self.height) / length;
        let (mut inside, mut outside) = (0.0, part);
        for _ in 0..40 {
            let middle = f64::midpoint(inside, outside);
            if self.holds(between(middle, self.center, target)) {
                inside = middle;
            } else {
                outside = middle;
            }
        }
        between(inside, self.center, target)
    }

    /// Sets the size to the size of the texts. `wide` and `high` tell which
    /// sides change.
    pub(super) fn fit(&mut self, metrics: &Metrics, wide: bool, high: bool) {
        let gap = self.text_gap();
        let placed = place_labels(&self.labels, metrics, gap);
        if placed.is_empty() {
            return;
        }
        let part = |of: Justify| {
            placed
                .iter()
                .filter(|item| item.label.justify == of)
                .map(|item| item.size.0)
                .fold(0.0, f64::max)
        };
        // Texts at the two sides do not touch the text in the center.
        let sides = part(Justify::Left).max(part(Justify::Right));
        let center = part(Justify::Center);
        let row_mates = placed.iter().enumerate().any(|(index, a)| {
            placed[..index]
                .iter()
                .any(|b| (a.rise - b.rise).abs() < (a.size.1 + b.size.1) / 2.0 - 1e-6)
        });
        let mut width = if row_mates {
            center + 2.0 * (sides + metrics.char_width())
        } else {
            center.max(sides)
        };
        let reach = placed
            .iter()
            .map(|item| item.rise.abs() + item.size.1 / 2.0)
            .fold(0.0, f64::max);
        let mut height = 2.0 * reach;
        if self.class != Class::Text {
            width += 1.5 * metrics.char_width();
            height += 0.75 * metrics.char_width();
        }
        match self.class {
            Class::Circle => {
                let size = width.hypot(height);
                (width, height) = (size, size);
            }
            Class::Ellipse => {
                width *= std::f64::consts::SQRT_2;
                height *= std::f64::consts::SQRT_2;
            }
            Class::Diamond => {
                (width, height) = (width + 2.0 * height, height + width / 2.0);
            }
            Class::Oval => width += height / 2.0,
            Class::Cylinder => height += 3.0 * self.radius,
            Class::File => height += 2.0 * self.radius,
            _ => {}
        }
        if wide {
            self.width = width;
        }
        if high {
            self.height = height;
        }
        if self.class == Class::Circle {
            self.radius = width / 2.0;
        }
    }

    /// The free space between the anchor of the texts and a text above it.
    pub(super) fn text_gap(&self) -> f64 {
        if self.class.is_line() && !self.invisible {
            self.thickness / 2.0
        } else {
            0.0
        }
    }

    /// The place of a label with its justification applied. It is the
    /// left edge, the middle or the right edge of the text.
    pub(super) fn label_x(&self, justify: Justify, metrics: &Metrics) -> f64 {
        let side = match self.class {
            Class::Box | Class::Cylinder | Class::File => (self.width - metrics.char_width()) / 2.0,
            // The text stands beside the dot.
            Class::Dot => -(self.width + self.thickness) / 2.0,
            _ => 0.0,
        };
        match justify {
            Justify::Center => 0.0,
            Justify::Left => -side,
            Justify::Right => side,
        }
    }
}
