//! The attributes of an object, the path of a line and the place of the
//! finished object.

use super::Parser;
use super::lex::{Parsed, Tok};
use super::shape::{
    Class, Direction, Edge, Justify, Label, Point, Row, add, arc_center, between, heading, sub,
};

/// The largest number of texts of one object.
const MAX_TEXTS: usize = 5;
/// The largest thickness of a line.
const MAX_THICKNESS: f64 = 10.0;
/// The number of points that give the box of an arc.
const ARC_POINTS: u32 = 16;

/// One step of the path of a line object.
enum Step {
    To(Point),
    By(Point),
    /// The line goes on until it is at the same level as the point.
    Even(Direction, Point),
}

/// The parts of a line object that the source has set so far.
#[derive(Default)]
pub(super) struct Path {
    from: Option<Point>,
    /// The steps. `true` means that the step belongs to the segment of the
    /// step before it.
    steps: Vec<(Step, bool)>,
    /// Whether the last clause is a direction, so the next direction belongs
    /// to the same segment.
    open: bool,
    /// The direction of the last step.
    direction: Option<Direction>,
    chop: bool,
}

/// The place that the source gives to a block object.
pub(super) struct Place {
    edge: Edge,
    at: Point,
}

/// The width or the height, whichever a line in this direction uses.
fn along(direction: Direction, (width, height): Point) -> f64 {
    if direction.horizontal() {
        width
    } else {
        height
    }
}

impl Parser<'_> {
    /// Reads one attribute. The result is `false` when the object cannot
    /// have it.
    pub(super) fn attribute(
        &mut self,
        index: usize,
        path: &mut Path,
        place: &mut Option<Place>,
    ) -> Parsed<bool> {
        let is_line = self.objects[index].class.is_line();
        let word = match self.peek().clone() {
            Tok::Text(text) => {
                self.next();
                return self.text(index, text).map(|()| true);
            }
            Tok::Symbol(arrow @ ("<-" | "->" | "<->")) if is_line => {
                self.next();
                let object = &mut self.objects[index];
                object.start_arrow = arrow != "->";
                object.end_arrow = arrow != "<-";
                return Ok(true);
            }
            Tok::Word(word) => word,
            _ => String::new(),
        };
        if is_line {
            if self.path_attribute(index, &word, path)? {
                return Ok(true);
            }
        } else if let Some(found) = self.place_attribute(&word)? {
            *place = Some(found);
            return Ok(true);
        }
        if self.size_attribute(index, &word)? {
            return Ok(true);
        }
        if word.is_empty() {
            return Ok(false);
        }
        self.next();
        weavon_ast::match_name! { word.as_str(),
            "same" => {
                let source = if self.take_word("as") {
                    self.object()?
                } else {
                    let class = self.objects[index].class;
                    let Some(source) = self.find_nth(1, true, Some(class), None) else {
                        return self.fail("there is no object of the same class before this place");
                    };
                    source
                };
                self.count_points(self.objects[source].path.len())?;
                self.copy_style(source, index);
            },
            "behind" => {
                let target = self.object()?;
                let layer = self.layer(target).saturating_sub(1);
                self.set_layer(index, layer);
            },
            "color" => self.objects[index].color = self.number()?,
            "fill" => self.objects[index].fill = self.number()?,
            "dashed" => {
                let length = self.dash()?;
                let object = &mut self.objects[index];
                (object.dashed, object.dotted) = (length, 0.0);
            },
            "dotted" => {
                let length = self.dash()?;
                let object = &mut self.objects[index];
                (object.dashed, object.dotted) = (0.0, length);
            },
            "solid" => {
                let object = &mut self.objects[index];
                (object.dashed, object.dotted) = (0.0, 0.0);
                object.invisible = false;
            },
            "invis" | "invisible" => self.objects[index].invisible = true,
            "thick" => self.scale_thickness(index, 1.5),
            "thin" => self.scale_thickness(index, 0.67),
            "cw" => self.objects[index].clockwise = true,
            "ccw" => self.objects[index].clockwise = false,
            "fit" => {
                if is_line {
                    return self.fail("a line has no 'fit'");
                }
                let metrics = self.metrics();
                self.objects[index].fit(&metrics, true, true);
            },
            _ => {
                return self.fail(&weavon_ast::join_text!(
                    "the attribute '",
                    word,
                    "' is not known or not possible here"
                ));
            }
        }
        Ok(true)
    }

    /// The length after `dashed` or `dotted`.
    fn dash(&mut self) -> Parsed<f64> {
        let default = self.variable("dashwid");
        Ok(self.optional_length(default)?.unwrap_or(default).max(0.0))
    }

    fn scale_thickness(&mut self, index: usize, factor: f64) {
        let object = &mut self.objects[index];
        object.thickness = (object.thickness * factor).min(MAX_THICKNESS);
    }

    /// Reads `at POSITION` or `with EDGE at POSITION`.
    fn place_attribute(&mut self, word: &str) -> Parsed<Option<Place>> {
        let mut edge = Edge::Compass(0.0, 0.0);
        if word == "with" {
            self.next();
            self.take_symbol(".");
            let Some(found) = (match self.peek() {
                Tok::Word(word) => Edge::parse(word),
                _ => None,
            }) else {
                return self.fail("'with' must have an edge after it");
            };
            self.next();
            edge = found;
        } else if word != "at" {
            return Ok(None);
        }
        self.expect_word("at")?;
        let at = self.position()?;
        Ok(Some(Place { edge, at }))
    }

    /// Reads a width, a height, a radius, a diameter or a thickness.
    fn size_attribute(&mut self, index: usize, word: &str) -> Parsed<bool> {
        let object = &self.objects[index];
        let class = object.class;
        let radius = if class == Class::Arc && object.radius == 0.0 {
            self.variable("arcrad")
        } else {
            object.radius
        };
        let base = weavon_ast::match_name! { word,
            "wid" | "width" => object.width,
            "ht" | "height" => object.height,
            "rad" | "radius" => radius,
            "diameter" => 2.0 * radius,
            "thickness" => object.thickness,
            _ => return Ok(false),
        };
        self.next();
        if class == Class::Block {
            return self.fail("a block has the size of its objects");
        }
        let value = self.length(base)?.max(0.0);
        let object = &mut self.objects[index];
        // The sizes of a circle depend on each other.
        let round = matches!(class, Class::Circle | Class::Dot);
        weavon_ast::match_name! { word,
            "thickness" => object.thickness = value.min(MAX_THICKNESS),
            "wid" | "width" => {
                object.width = value;
                object.step.0 = value;
                if round {
                    (object.height, object.radius) = (value, value / 2.0);
                }
            },
            "ht" | "height" => {
                object.height = value;
                object.step.1 = value;
                if round {
                    (object.width, object.radius) = (value, value / 2.0);
                }
            },
            _ => {
                let radius = if word == "diameter" { value / 2.0 } else { value };
                object.radius = radius;
                if round {
                    (object.width, object.height) = (2.0 * radius, 2.0 * radius);
                }
            }
        }
        Ok(true)
    }

    /// Adds a text and reads the attributes after it.
    fn text(&mut self, index: usize, text: String) -> Parsed<()> {
        if self.objects[index].labels.len() >= MAX_TEXTS {
            return self.fail(&weavon_ast::join_text!(
                "an object has more than ",
                MAX_TEXTS,
                " texts (the text limit)"
            ));
        }
        let mut label = Label::new(text);
        while let Tok::Word(word) = self.peek() {
            weavon_ast::match_name! { word.as_str(),
                "above" => label.row = Some(Row::Above),
                "below" => label.row = Some(Row::Below),
                "center" => {
                    label.row = Some(Row::Center);
                    label.justify = Justify::Center;
                },
                "ljust" => label.justify = Justify::Left,
                "rjust" => label.justify = Justify::Right,
                "bold" => label.bold = true,
                "italic" => label.italic = true,
                "mono" | "monospace" => label.mono = true,
                "aligned" => label.aligned = true,
                "big" => label.size = (label.size.max(0) + 1).min(2),
                "small" => label.size = (label.size.min(0) - 1).max(-2),
                _ => break,
            }
            self.next();
        }
        self.objects[index].labels.push(label);
        Ok(())
    }

    /// Copies the size and the paint of an object, but not its texts.
    fn copy_style(&mut self, source: usize, index: usize) {
        let source = self.objects[source].clone();
        let object = &mut self.objects[index];
        object.thickness = source.thickness;
        object.color = source.color;
        object.fill = source.fill;
        object.dashed = source.dashed;
        object.dotted = source.dotted;
        object.invisible = source.invisible;
        object.layer = source.layer;
        if object.class.is_line() != source.class.is_line() || object.class == Class::Text {
            return;
        }
        object.radius = source.radius;
        object.width = source.width;
        object.height = source.height;
        if matches!(object.class, Class::Circle | Class::Dot) {
            object.radius = source.width / 2.0;
            object.height = source.width;
        }
        object.step = source.step;
        object.start_arrow = source.start_arrow;
        object.end_arrow = source.end_arrow;
        object.clockwise = source.clockwise;
        object.closed = source.closed;
        object.has_path = source.has_path;
        if source.has_path {
            object.path = source.path;
        }
    }

    /// The lowest layer of an object and its children.
    fn layer(&self, index: usize) -> i64 {
        let object = &self.objects[index];
        let children = object.children.iter().map(|&child| self.layer(child));
        children.min().unwrap_or(object.layer)
    }

    fn set_layer(&mut self, index: usize, layer: i64) {
        self.objects[index].layer = layer;
        for child in self.objects[index].children.clone() {
            self.set_layer(child, layer);
        }
    }

    /// Reads one part of the path of a line object. The result is `false`
    /// when the attribute is not about the path.
    fn path_attribute(&mut self, index: usize, word: &str, path: &mut Path) -> Parsed<bool> {
        let step = self.objects[index].step;
        if let Some(direction) = Direction::parse(word) {
            self.next();
            let joined = std::mem::replace(&mut path.open, true);
            let until = self.take_word("until");
            let next = if until || self.peek() == &Tok::Word("even".to_owned()) {
                self.expect_word("even")?;
                self.expect_word("with")?;
                Step::Even(direction, self.position()?)
            } else {
                self.step_by(direction, step)?
            };
            path.steps.push((next, joined));
            path.direction = Some(direction);
            return Ok(true);
        }
        match word {
            "from" => {
                self.next();
                path.from = Some(self.position()?);
            }
            "to" => {
                self.next();
                path.steps.push((Step::To(self.position()?), false));
                path.open = false;
            }
            "close" => {
                self.next();
                self.objects[index].closed = true;
                path.open = false;
            }
            "chop" => {
                self.next();
                path.chop = true;
            }
            "then" | "go" => {
                self.next();
                path.open &= word == "go";
                let next = match self.peek() {
                    Tok::Word(next) => next.as_str(),
                    _ => "",
                };
                if Direction::parse(next).is_some() || matches!(next, "to" | "go") {
                    return Ok(true);
                }
                let length = self.optional_length(step.0)?.unwrap_or(step.0);
                let angle = if self.take_word("heading") {
                    self.number()?
                } else {
                    let edge = match self.peek() {
                        Tok::Word(word) => Edge::parse(word).and_then(Edge::angle),
                        _ => None,
                    };
                    let Some(angle) = edge else {
                        return self.fail("a direction or an angle is expected");
                    };
                    self.next();
                    angle
                };
                let vector = heading(angle, length);
                path.steps.push((Step::By(vector), false));
                path.direction = Some(Direction::of(vector));
                path.open = false;
            }
            _ => {
                // A length alone goes in the direction of the drawing.
                let direction = self.direction;
                let base = along(direction, step);
                let Some(length) = self.optional_length(base)? else {
                    return Ok(false);
                };
                let (x, y) = direction.vector();
                path.steps
                    .push((Step::By((x * length, y * length)), path.open));
                path.open = false;
            }
        }
        Ok(true)
    }

    /// A step in a direction with an optional length after it.
    fn step_by(&mut self, direction: Direction, step: Point) -> Parsed<Step> {
        let base = along(direction, step);
        let length = self.optional_length(base)?.unwrap_or(base);
        let (x, y) = direction.vector();
        Ok(Step::By((x * length, y * length)))
    }

    /// Gives a line object its points and its box.
    pub(super) fn finish_line(
        &mut self,
        index: usize,
        path: Path,
        before: Option<usize>,
    ) -> Parsed<()> {
        let start = path
            .from
            .or(before.map(|last| self.objects[last].anchor(Edge::End)));
        let start = start.unwrap_or_default();
        let arc_radius = self.variable("arcrad");
        let object = &mut self.objects[index];
        let has_path = !path.steps.is_empty();
        let mut points = vec![start];
        if !has_path && object.has_path {
            let delta = sub(start, object.path.first().copied().unwrap_or(start));
            points = object.path.iter().map(|&point| add(point, delta)).collect();
            self.direction = object.exit;
        } else if !has_path && object.class == Class::Arc {
            let radius = if object.radius > 0.0 {
                object.radius
            } else {
                arc_radius
            };
            let side = if object.clockwise { 1.0 } else { -1.0 };
            let (x, y) = self.direction.vector();
            let turned = (y * side, -x * side);
            points.push(add(
                start,
                ((x + turned.0) * radius, (y + turned.1) * radius),
            ));
            self.direction = Direction::of(turned);
        } else if !has_path {
            let (x, y) = self.direction.vector();
            points.push(add(start, (x * object.step.0, y * object.step.1)));
        }
        for (step, joined) in path.steps {
            let last = points.last().copied().unwrap_or(start);
            let next = match step {
                Step::To(point) => point,
                Step::By(vector) => add(last, vector),
                Step::Even(direction, point) if direction.horizontal() => (point.0, last.1),
                Step::Even(_, point) => (last.0, point.1),
            };
            if joined && points.len() > 1 {
                points.pop();
            }
            points.push(next);
        }
        self.count_points(points.len())?;
        let object = &mut self.objects[index];
        object.has_path |= has_path;
        if object.closed {
            object.exit = self.direction;
        } else {
            self.direction = path.direction.unwrap_or(self.direction);
            object.exit = self.direction;
        }
        if points
            .iter()
            .any(|&(x, y)| !(x.is_finite() && y.is_finite()))
        {
            return self.fail("a number is too large");
        }
        if path.chop {
            self.chop(index, &mut points);
        }
        let object = &mut self.objects[index];
        if object.class == Class::Arc
            && let (Some(&first), Some(&last)) = (points.first(), points.last())
        {
            points = vec![first, last];
        }
        object.path = points;
        self.measure_line(index);
        Ok(())
    }

    /// Sets the center and the size of a line object from its points.
    fn measure_line(&mut self, index: usize) {
        let object = &mut self.objects[index];
        let mut points = object.path.clone();
        if object.class == Class::Arc
            && let [from, to] = points[..]
            && let Some((center, radius)) = arc_center(object, from, to)
        {
            let start = sub(from, center);
            let turn = {
                let end = sub(to, center);
                let cross = start.0 * end.1 - start.1 * end.0;
                cross.atan2(start.0 * end.0 + start.1 * end.1)
            };
            object.radius = radius;
            for step in 1..ARC_POINTS {
                let (sin, cos) = (turn * f64::from(step) / f64::from(ARC_POINTS)).sin_cos();
                points.push(add(
                    center,
                    (start.0 * cos - start.1 * sin, start.0 * sin + start.1 * cos),
                ));
            }
        }
        let mut low = points.first().copied().unwrap_or_default();
        let mut high = low;
        for (x, y) in points {
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        object.center = between(0.5, low, high);
        (object.width, object.height) = sub(high, low);
    }

    /// Moves each end of a line from the center of an object to its
    /// outline.
    fn chop(&self, index: usize, points: &mut [Point]) {
        let first = self
            .scopes
            .last()
            .and_then(|scope| self.first_object(scope));
        let candidates = &self.objects[first.unwrap_or(index)..index];
        let shorten = |end: Point, next: Point| {
            candidates
                .iter()
                .rev()
                .find(|object| {
                    let way = sub(object.center, end);
                    object.chops() && way.0.hypot(way.1) < 1e-6
                })
                .map_or(end, |object| object.border(next))
        };
        let count = points.len();
        if count < 2 {
            return;
        }
        let start = shorten(points[0], points[1]);
        let end = shorten(points[count - 1], points[count - 2]);
        points[0] = start;
        points[count - 1] = end;
    }

    /// The lowest index of some objects and the objects inside them. The
    /// objects of a block come before the block.
    fn first_object(&self, objects: &[usize]) -> Option<usize> {
        let mut first = *objects.first()?;
        while let Some(&child) = self.objects[first].children.first() {
            first = child;
        }
        Some(first)
    }

    /// Gives a block object its size and its place.
    pub(super) fn finish_block(
        &mut self,
        index: usize,
        place: Option<Place>,
        before: Option<usize>,
    ) {
        let metrics = self.metrics();
        let previous = before.map(|last| self.objects[last].anchor(Edge::End));
        let object = &mut self.objects[index];
        if object.class != Class::Block && !object.labels.is_empty() {
            let (wide, high) = (object.width <= 0.0, object.height <= 0.0);
            if wide || high {
                object.fit(&metrics, wide, high);
            }
        }
        let (edge, at) = match (place, previous) {
            (Some(place), _) => (place.edge, place.at),
            (None, Some(end)) => (Edge::Start, end),
            (None, None) => (Edge::Compass(0.0, 0.0), (0.0, 0.0)),
        };
        let delta = sub(at, object.anchor(edge));
        self.move_object(index, delta);
    }

    fn move_object(&mut self, index: usize, delta: Point) {
        self.objects[index].move_by(delta);
        for child in self.objects[index].children.clone() {
            self.move_object(child, delta);
        }
    }
}
