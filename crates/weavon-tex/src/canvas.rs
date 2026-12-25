//! The specials that draw. `packs/latex/pgfsys-weavon.def` writes the text
//! `weavon:pgf:` and operations, and the color package writes `color` and a
//! color in the form of dvips.
//!
//! An operation has its numbers first and its name last, as in PDF. The names
//! `m l c re h W W* n S f f* B B* q Q cm w J j M d G g RG rg K k CA ca` have
//! their meaning of PDF, with these differences.
//!
//! - A length is a number of scaled points, and a larger `y` is further up.
//! - The point (0, 0) is the current point of TeX at the special.
//! - The numbers of `d` are the lengths and then the phase.
//! - `reset` removes the colors of `G g RG rg K k`. A line or a fill without
//!   an own color has the color of the text. In the PDF mode the text has the
//!   color of `g rg k`, so `reset` does nothing and the color package writes
//!   color stacks.
//! - `x0 y0 x1 y1 dx dy a b c d e f [` starts a tile and `]` ends it. The
//!   tile is the new color of `f`.
//! - `w h x0 y0 x1 y1` and stops before `axial`, and `w h fx fy x y r` and
//!   stops before `radial`, paint a [`Shading`]. A stop has its distance from
//!   the start, and its red, green and blue.
//!
//! `packs/latex/shims/CJK.sty` writes `weavon:char:`, the code point and
//! the size in scaled points, both as decimal numbers.

#![allow(
    unexpected_cfgs,
    reason = "the Kani verifier sets the configuration `kani`"
)]

use std::rc::Rc;

use crate::budget::{Meter, MeteredVec};
use crate::color::{color_defined, color_named, color_of, number, part};
use crate::drawing::{
    Color, Dash, Drawing, Fill, FillRule, Gradient, Graphic, Ink, LineCap, LineJoin, Matrix, Paint,
    Segment, Shading, Stroke, Tiles,
};
use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::files::BYTES_PER_STEP;
use crate::scaled::Scaled;
use crate::ship::{Item, Point};

/// The colors of the `color` specials, which continue on the next page.
#[derive(Debug)]
pub(crate) struct TextColor {
    pub(crate) current: Color,
    outer: MeteredVec<Color>,
}

impl TextColor {
    pub(crate) fn new(meter: &Meter) -> Self {
        TextColor {
            current: Color::BLACK,
            outer: MeteredVec::new(meter),
        }
    }
}

#[derive(Debug, Clone)]
struct State {
    /// Only a scope with a transformation or a clip needs a [`Graphic::Save`].
    has_save: bool,
    stroke: Option<Color>,
    fill: Option<Filling>,
    stroke_opacity: f32,
    fill_opacity: f32,
    width: Scaled,
    cap: LineCap,
    join: LineJoin,
    miter_limit: f32,
    dash: Dash,
    /// The point (0, 0) of the literals.
    zero: Point,
}

#[derive(Debug, Clone)]
pub(crate) enum Filling {
    Color(Color),
    Tiles(Rc<Tiles>),
    /// The name of a pattern or of a color space of the PDF file.
    Resource(Rc<str>),
}

impl State {
    fn new(zero: Point) -> Self {
        /// 0.4pt
        const WIDTH: Scaled = Scaled(26_214);
        State {
            has_save: false,
            stroke: None,
            fill: None,
            stroke_opacity: 1.0,
            fill_opacity: 1.0,
            width: WIDTH,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 10.0,
            dash: Dash {
                lengths: Rc::new([]),
                phase: Scaled::ZERO,
            },
            zero,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Canvas {
    pub(crate) items: MeteredVec<Item>,
    ink: Ink,
    state: State,
    outer: MeteredVec<State>,
    path: MeteredVec<Segment>,
    clip: Option<FillRule>,
    /// The point (0, 0) of the literals after a glyph in the PDF mode. The text
    /// then has the color of `g`, `rg` and `k`.
    text_zero: Option<Point>,
    /// The entries of the resource dictionary of the page or of the form.
    pub(crate) resources: Rc<str>,
}

/// The width of a line at the start of a PDF page, which is 1/72 inch.
const BIG_POINT: Scaled = Scaled(65_782);

impl Canvas {
    pub(crate) fn new(meter: &Meter) -> Self {
        Canvas {
            items: MeteredVec::new(meter),
            ink: Ink::BLACK,
            state: State::new(Point::default()),
            outer: MeteredVec::new(meter),
            path: MeteredVec::new(meter),
            clip: None,
            text_zero: None,
            resources: "".into(),
        }
    }

    pub(crate) fn for_pdf(meter: &Meter, corner: Point, resources: Rc<str>) -> Self {
        Canvas {
            state: State {
                width: BIG_POINT,
                ..State::new(corner)
            },
            text_zero: Some(corner),
            resources,
            ..Canvas::new(meter)
        }
    }

    pub(crate) fn set_text_zero(&mut self, at: Point) {
        self.text_zero = Some(at);
    }

    pub(crate) fn zero(&self) -> Point {
        self.state.zero
    }

    pub(crate) fn set_zero(&mut self, at: Point) {
        self.state.zero = at;
    }

    /// Adds a glyph.
    pub(crate) fn add_glyph(&mut self, glyph: Item, color: Color) -> Run<()> {
        self.state.zero = self.text_zero.unwrap_or_default();
        self.add_text(glyph, color)
    }

    /// Moves all later parts from the point `there` to the point `here`.
    pub(crate) fn shift_from(&mut self, here: Point, there: Point) -> Run<()> {
        self.state.zero = there;
        if here == there {
            return Ok(());
        }
        let distance = |here: Scaled, there: Scaled| f64::from(here.0) - f64::from(there.0);
        let (x, y) = (distance(here.x, there.x), distance(here.y, there.y));
        let values = [1.0, 0.0, 0.0, 1.0, x, y];
        self.add_scoped(Graphic::Transform(Matrix { values }.into()))
    }

    pub(crate) fn add_literal(&mut self, text: Rc<str>) -> Run<()> {
        let at = self.state.zero;
        self.start_scope()?;
        self.items.push(Item::Literal { at, text })
    }

    pub(crate) fn set_fill(&mut self, fill: Filling) {
        self.state.fill = Some(fill);
    }

    pub(crate) fn fills_with_resource(&self) -> bool {
        matches!(self.state.fill, Some(Filling::Resource(_)))
    }

    pub(crate) fn set_stroke(&mut self, color: Color) {
        self.state.stroke = Some(color);
    }

    pub(crate) fn set_opacity(&mut self, fill: Option<f32>, stroke: Option<f32>) {
        self.state.fill_opacity = fill.unwrap_or(self.state.fill_opacity);
        self.state.stroke_opacity = stroke.unwrap_or(self.state.stroke_opacity);
    }

    /// Returns the point where the next part of the path starts.
    pub(crate) fn current_point(&self) -> Option<Point> {
        match *self.path.last()? {
            Segment::Move(end) | Segment::Line(end) | Segment::Curve(_, _, end) => Some(end),
            Segment::Close => self.path.iter().rev().find_map(|segment| match segment {
                Segment::Move(start) => Some(*start),
                _ => None,
            }),
        }
    }

    pub(crate) fn add_text(&mut self, item: Item, color: Color) -> Run<()> {
        let color = match self.state.fill {
            Some(Filling::Color(own)) if self.text_zero.is_some() => own,
            _ => color,
        };
        let ink = Ink {
            color,
            opacity: self.state.fill_opacity,
        };
        if ink != self.ink {
            self.items.push(Item::Graphic(Graphic::Ink(ink)))?;
            self.ink = ink;
        }
        self.items.push(item)
    }

    fn start_scope(&mut self) -> Run<()> {
        if !self.outer.is_empty() && !self.state.has_save {
            self.items.push(Item::Graphic(Graphic::Save))?;
            self.state.has_save = true;
        }
        Ok(())
    }

    fn add_scoped(&mut self, graphic: Graphic) -> Run<()> {
        self.start_scope()?;
        self.items.push(Item::Graphic(graphic))
    }

    pub(crate) fn save(&mut self) -> Run<()> {
        let inner = State {
            has_save: false,
            ..self.state.clone()
        };
        self.outer.push(std::mem::replace(&mut self.state, inner))
    }

    /// Ends a scope and returns the point (0, 0) of the literals at its start.
    pub(crate) fn restore(&mut self) -> Run<Option<Point>> {
        let Some(outer) = self.outer.pop() else {
            return Ok(None);
        };
        if self.state.has_save {
            self.items.push(Item::Graphic(Graphic::Restore))?;
        }
        let zero = self.state.zero;
        let start = outer.zero;
        self.state = State { zero, ..outer };
        Ok(Some(start))
    }

    pub(crate) fn extend(&mut self, segment: Segment) -> Run<bool> {
        if self.path.is_empty() && !matches!(segment, Segment::Move(_)) {
            return Ok(false);
        }
        self.path.push(segment)?;
        Ok(true)
    }

    fn stroke(&self, color: Color) -> Stroke {
        let state = &self.state;
        Stroke {
            ink: Ink {
                color: state.stroke.unwrap_or(color),
                opacity: state.stroke_opacity,
            },
            width: state.width,
            cap: state.cap,
            join: state.join,
            miter_limit: state.miter_limit,
            dash: state.dash.clone(),
        }
    }

    fn fill(&self, color: Color, rule: FillRule) -> Fill {
        let opacity = self.state.fill_opacity;
        let ink = |color| Paint::Ink(Ink { color, opacity });
        let paint = match &self.state.fill {
            None => ink(color),
            Some(Filling::Color(color)) => ink(*color),
            Some(Filling::Tiles(tiles)) => Paint::Tiles {
                tiles: tiles.clone(),
                opacity,
            },
            Some(Filling::Resource(name)) => Paint::Resource(name.clone()),
        };
        Fill { paint, rule }
    }
}

struct Tile {
    outer: Canvas,
    corners: [Point; 2],
    step: Point,
    matrix: Matrix,
}

fn length(value: f64) -> Scaled {
    let max = f64::from(Scaled::MAX.0);
    Scaled(value.clamp(-max, max) as i32)
}

/// Returns the point with this distance to the right and up.
pub(crate) fn point_at(zero: Point, x: f64, y: f64) -> Point {
    Point {
        x: zero.x + length(x),
        y: zero.y - length(y),
    }
}

fn character_of(text: &str) -> Option<(char, Scaled)> {
    let (code, size) = text.split_once(' ')?;
    let character = char::from_u32(code.parse().ok()?)?;
    let size = Scaled(size.parse().ok()?);
    let is_shown = !character.is_control() && Scaled::ZERO < size && size <= Scaled::MAX;
    is_shown.then_some((character, size))
}

/// Reads the stops of a shading. The last place becomes 1.
fn stops_of(numbers: &[f64]) -> Option<Vec<(f32, Color)>> {
    let (stops @ [_, .., [end, ..]], []) = numbers.as_chunks::<4>() else {
        return None;
    };
    let mut last = 0.0;
    let stops = stops.iter().map(|[place, color @ ..]| {
        last = part(place / end).max(last);
        (last, Color::Rgb(color.map(part)))
    });
    (*end > 0.0).then(|| stops.collect())
}

impl Engine<'_> {
    /// Runs a special that draws. Returns `false` for a different special.
    pub(crate) fn draw_special(&mut self, canvas: &mut Canvas, at: Point, text: &str) -> Run<bool> {
        if let Some(operations) = text.strip_prefix("weavon:pgf:") {
            self.draw(canvas, at, operations)?;
        } else if let Some(text) = text.strip_prefix("weavon:char:") {
            match character_of(text) {
                Some((character, size)) => {
                    let graphic = Graphic::Character {
                        character,
                        size,
                        at,
                    };
                    canvas.add_glyph(Item::Graphic(graphic), self.text_color.current)?;
                }
                None => self.report(Problem::BadSpecial, text)?,
            }
        } else if let Some(color) = text.strip_prefix("color ")
            && canvas.text_zero.is_none()
        {
            self.set_text_color(color)?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    fn set_text_color(&mut self, text: &str) -> Run<()> {
        let text = text.trim();
        if text == "pop" {
            return match self.text_color.outer.pop() {
                Some(color) => {
                    self.text_color.current = color;
                    Ok(())
                }
                None => self.report(Problem::BadSpecial, "color pop"),
            };
        }
        let name = match text.strip_prefix("push ") {
            Some(name) => {
                self.text_color.outer.push(self.text_color.current)?;
                name
            }
            None => text,
        };
        match self.named_color(name)? {
            Some(color) => {
                self.text_color.current = color;
                Ok(())
            }
            None => self.report(Problem::BadSpecial, text),
        }
    }

    fn named_color(&mut self, name: &str) -> Run<Option<Color>> {
        let file = format!("{}.xcp", self.config.job_name);
        let size = self.written.get(&file).map_or(0, Vec::len);
        self.charge(size / BYTES_PER_STEP)?;
        let lines = self
            .written
            .get(&file)
            .map(|text| String::from_utf8_lossy(text));
        let defined = lines.and_then(|lines| color_defined(&lines, name));
        Ok(defined.or_else(|| color_named(name)))
    }

    fn draw(&mut self, canvas: &mut Canvas, at: Point, text: &str) -> Run<()> {
        let mut numbers = MeteredVec::new(&self.meter);
        let mut tile = None;
        for word in text.split_ascii_whitespace() {
            self.charge(1)?;
            if let Some(number) = number(word) {
                numbers.push(number)?;
                continue;
            }
            let at = if tile.is_some() { Point::default() } else { at };
            let is_done = match word {
                "[" | "]" => self.draw_tile(canvas, &mut tile, &numbers)?,
                _ => self.draw_operation(canvas, at, word, &numbers)?,
            };
            if !is_done {
                self.report(Problem::BadSpecial, word)?;
            }
            numbers.truncate(0);
        }
        if let Some(Tile { outer, .. }) = tile {
            *canvas = outer;
            self.report(Problem::BadSpecial, "[")?;
        }
        Ok(())
    }

    pub(crate) fn finish_canvas(&mut self, canvas: &mut Canvas) -> Run<()> {
        let problem = match canvas.text_zero {
            Some(_) => Problem::UnbalancedSave,
            None => Problem::BadSpecial,
        };
        while canvas.restore()?.is_some() {
            self.report(problem, "q")?;
        }
        Ok(())
    }

    fn draw_tile(
        &mut self,
        canvas: &mut Canvas,
        open: &mut Option<Tile>,
        numbers: &[f64],
    ) -> Run<bool> {
        match (open.take(), numbers) {
            (None, &[x0, y0, x1, y1, dx, dy, a, b, c, d, e, f]) if dx.min(dy) >= 1.0 => {
                let Some(matrix) = Matrix::upward([a, b, c, d, e, f], Point::default()) else {
                    return Ok(false);
                };
                let [x0, y0, x1, y1, dx, dy] = [x0, y0, x1, y1, dx, dy].map(length);
                *open = Some(Tile {
                    outer: std::mem::replace(canvas, Canvas::new(&self.meter)),
                    corners: [Point { x: x0, y: -y1 }, Point { x: x1, y: -y0 }],
                    step: Point { x: dx, y: dy },
                    matrix,
                });
                Ok(true)
            }
            (Some(tile), []) => {
                self.finish_canvas(canvas)?;
                let inner = std::mem::replace(canvas, tile.outer).items;
                self.add_output(size_of::<Tiles>() + inner.len() * size_of::<Item>())?;
                let graphics = inner.into_vec().into_iter().filter_map(|item| match item {
                    Item::Graphic(graphic) => Some(graphic),
                    _ => None,
                });
                canvas.state.fill = Some(Filling::Tiles(Rc::new(Tiles {
                    items: graphics.collect(),
                    corners: tile.corners,
                    step: tile.step,
                    matrix: tile.matrix,
                })));
                Ok(true)
            }
            (tile, _) => {
                *open = tile;
                Ok(false)
            }
        }
    }

    pub(crate) fn draw_operation(
        &mut self,
        canvas: &mut Canvas,
        at: Point,
        name: &str,
        numbers: &[f64],
    ) -> Run<bool> {
        let point = |x: f64, y: f64| point_at(at, x, y);
        let state = &mut canvas.state;
        match (name, numbers) {
            ("m", &[x, y]) => return canvas.extend(Segment::Move(point(x, y))),
            ("l", &[x, y]) => return canvas.extend(Segment::Line(point(x, y))),
            ("c", &[x1, y1, x2, y2, x3, y3]) => {
                let curve = Segment::Curve(point(x1, y1), point(x2, y2), point(x3, y3));
                return canvas.extend(curve);
            }
            ("re", &[x, y, width, height]) => {
                for segment in [
                    Segment::Move(point(x, y)),
                    Segment::Line(point(x + width, y)),
                    Segment::Line(point(x + width, y + height)),
                    Segment::Line(point(x, y + height)),
                    Segment::Close,
                ] {
                    canvas.extend(segment)?;
                }
            }
            ("h", []) => return canvas.extend(Segment::Close),
            ("W", []) => canvas.clip = Some(FillRule::NonZero),
            ("W*", []) => canvas.clip = Some(FillRule::EvenOdd),
            ("n", []) => self.paint(canvas, None, false)?,
            ("S", []) => self.paint(canvas, None, true)?,
            ("f", []) => self.paint(canvas, Some(FillRule::NonZero), false)?,
            ("f*", []) => self.paint(canvas, Some(FillRule::EvenOdd), false)?,
            ("B", []) => self.paint(canvas, Some(FillRule::NonZero), true)?,
            ("B*", []) => self.paint(canvas, Some(FillRule::EvenOdd), true)?,
            ("q", []) => canvas.save()?,
            ("Q", []) => return Ok(canvas.restore()?.is_some()),
            ("cm", &[a, b, c, d, e, f]) => {
                let Some(matrix) = Matrix::upward([a, b, c, d, e, f], at) else {
                    return Ok(false);
                };
                self.add_output(size_of::<Matrix>())?;
                canvas.add_scoped(Graphic::Transform(matrix.into()))?;
            }
            ("w", &[width]) => state.width = length(width.max(0.0)),
            ("J", &[0.0]) => state.cap = LineCap::Butt,
            ("J", &[1.0]) => state.cap = LineCap::Round,
            ("J", &[2.0]) => state.cap = LineCap::Square,
            ("j", &[0.0]) => state.join = LineJoin::Miter,
            ("j", &[1.0]) => state.join = LineJoin::Round,
            ("j", &[2.0]) => state.join = LineJoin::Bevel,
            ("M", &[limit]) => state.miter_limit = limit.clamp(1.0, 1e6) as f32,
            ("d", [lengths @ .., phase]) => {
                let is_dashed = lengths.iter().any(|length| *length >= 1.0);
                let used = if is_dashed { lengths } else { &[] };
                // As in PDF, the lengths of an odd list change from a dash to a
                // space each time that the list starts again.
                let turns = 1 + used.len() % 2;
                self.add_output(turns * size_of_val(used))?;
                let used = used.repeat(turns);
                state.dash = Dash {
                    lengths: used.iter().map(|value| length(value.max(0.0))).collect(),
                    phase: length(*phase),
                };
            }
            ("G", [_]) | ("RG", [_, _, _]) | ("K", [_, _, _, _]) => {
                state.stroke = color_of(numbers);
            }
            ("g", [_]) | ("rg", [_, _, _]) | ("k", [_, _, _, _]) => {
                state.fill = color_of(numbers).map(Filling::Color);
            }
            ("reset", []) if canvas.text_zero.is_some() => {}
            ("reset", []) => (state.stroke, state.fill) = (None, None),
            ("CA", &[opacity]) => state.stroke_opacity = part(opacity),
            ("ca", &[opacity]) => state.fill_opacity = part(opacity),
            ("axial", &[width, height, x0, y0, x1, y1, ref stops @ ..]) => {
                let gradient = Gradient::Linear(point(x0, y0), point(x1, y1));
                return self.shade(canvas, at, [width, height], gradient, stops);
            }
            ("radial", &[width, height, fx, fy, x, y, radius, ref stops @ ..]) => {
                let gradient = Gradient::Radial {
                    focus: point(fx, fy),
                    center: point(x, y),
                    radius: length(radius.max(0.0)),
                };
                return self.shade(canvas, at, [width, height], gradient, stops);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn paint(&mut self, canvas: &mut Canvas, fill: Option<FillRule>, stroke: bool) -> Run<()> {
        let clip = canvas.clip.take();
        if canvas.path.is_empty() {
            return Ok(());
        }
        let is_drawn = stroke || fill.is_some();
        if is_drawn || clip.is_some() {
            let color = self.text_color.current;
            let path: Rc<[Segment]> = Rc::from(&canvas.path[..]);
            self.add_output(size_of_val(&*path) + size_of::<Drawing>())?;
            if is_drawn {
                let drawing = Drawing {
                    path: path.clone(),
                    fill: fill.map(|rule| canvas.fill(color, rule)),
                    stroke: stroke.then(|| canvas.stroke(color)),
                };
                canvas
                    .items
                    .push(Item::Graphic(Graphic::Drawing(drawing.into())))?;
            }
            if let Some(rule) = clip {
                canvas.add_scoped(Graphic::Clip { path, rule })?;
            }
        }
        canvas.path.truncate(0);
        Ok(())
    }

    fn shade(
        &mut self,
        canvas: &mut Canvas,
        at: Point,
        size: [f64; 2],
        gradient: Gradient,
        stops: &[f64],
    ) -> Run<bool> {
        self.add_output(size_of::<Shading>() + size_of_val(stops))?;
        let Some(stops) = stops_of(stops) else {
            return Ok(false);
        };
        let [width, height] = size.map(|size| length(size.max(0.0)));
        let shading = Shading {
            at,
            width,
            height,
            gradient,
            stops,
            opacity: canvas.state.fill_opacity,
        };
        canvas
            .items
            .push(Item::Graphic(Graphic::Shading(shading.into())))?;
        Ok(true)
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    fn each_length_and_each_part_is_in_its_range() {
        let value: f64 = kani::any();
        kani::assume(value.is_finite());
        let length = length(value);
        assert!(-Scaled::MAX <= length && length <= Scaled::MAX);
        let part = part(value);
        assert!((0.0..=1.0).contains(&part));
    }
}
