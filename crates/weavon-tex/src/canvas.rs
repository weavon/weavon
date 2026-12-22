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
//!   an own color has the color of the text.
//! - `x0 y0 x1 y1 dx dy a b c d e f [` starts a tile and `]` ends it. The
//!   tile is the new color of `f`.
//! - `w h x0 y0 x1 y1` and stops before `axial`, and `w h fx fy x y r` and
//!   stops before `radial`, paint a [`Shading`]. A stop has its distance from
//!   the start, and its red, green and blue.

#![allow(
    unexpected_cfgs,
    reason = "the Kani verifier sets the configuration `kani`"
)]

use std::rc::Rc;

use crate::budget::{Meter, MeteredVec};
use crate::drawing::{
    Color, Dash, Drawing, Fill, FillRule, Gradient, Ink, LineCap, LineJoin, Matrix, Paint, Segment,
    Shading, Stroke, Tiles,
};
use crate::engine::{Engine, Run};
use crate::error::Problem;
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

/// The values that `q` saves and `Q` restores.
#[derive(Debug, Clone)]
struct State {
    /// Whether the scope has an [`Item::Save`], which only a scope with a
    /// transformation or a clip needs.
    is_saved: bool,
    stroke: Option<Color>,
    fill: Option<Filling>,
    stroke_opacity: f32,
    fill_opacity: f32,
    width: Scaled,
    cap: LineCap,
    join: LineJoin,
    miter_limit: f32,
    dash: Dash,
}

#[derive(Debug, Clone)]
enum Filling {
    Color(Color),
    Tiles(Rc<Tiles>),
}

impl State {
    fn new() -> Self {
        /// 0.4pt
        const WIDTH: Scaled = Scaled(26_214);
        State {
            is_saved: false,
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
        }
    }
}

/// The parts of a page and the state of its drawings.
#[derive(Debug)]
pub(crate) struct Canvas {
    pub(crate) items: MeteredVec<Item>,
    /// The ink of the last [`Item::Ink`].
    ink: Ink,
    state: State,
    outer: MeteredVec<State>,
    path: MeteredVec<Segment>,
    clip: Option<FillRule>,
}

impl Canvas {
    pub(crate) fn new(meter: &Meter) -> Self {
        Canvas {
            items: MeteredVec::new(meter),
            ink: Ink::BLACK,
            state: State::new(),
            outer: MeteredVec::new(meter),
            path: MeteredVec::new(meter),
            clip: None,
        }
    }

    /// Adds a glyph or a rule.
    pub(crate) fn add_text(&mut self, item: Item, color: Color) -> Run<()> {
        let ink = Ink {
            color,
            opacity: self.state.fill_opacity,
        };
        if ink != self.ink {
            self.items.push(Item::Ink(ink))?;
            self.ink = ink;
        }
        self.items.push(item)
    }

    /// Adds a transformation or a clip, which ends with the scope.
    fn add_scoped(&mut self, item: Item) -> Run<()> {
        if !self.outer.is_empty() && !self.state.is_saved {
            self.items.push(Item::Save)?;
            self.state.is_saved = true;
        }
        self.items.push(item)
    }

    fn save(&mut self) -> Run<()> {
        let inner = State {
            is_saved: false,
            ..self.state.clone()
        };
        self.outer.push(std::mem::replace(&mut self.state, inner))
    }

    fn restore(&mut self) -> Run<bool> {
        let Some(outer) = self.outer.pop() else {
            return Ok(false);
        };
        if self.state.is_saved {
            self.items.push(Item::Restore)?;
        }
        self.state = outer;
        Ok(true)
    }

    /// Continues the path. Only a [`Segment::Move`] can start one.
    fn extend(&mut self, segment: Segment) -> Run<bool> {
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
        };
        Fill { paint, rule }
    }
}

/// A tile that is not complete, and the canvas around it.
struct Tile {
    outer: Canvas,
    corners: [Point; 2],
    step: Point,
    matrix: Matrix,
}

/// Returns the nearest length to `value`.
fn length(value: f64) -> Scaled {
    let max = f64::from(Scaled::MAX.0);
    Scaled(value.clamp(-max, max) as i32)
}

/// Returns the nearest number to `value` from 0 to 1.
fn part(value: f64) -> f32 {
    value.clamp(0.0, 1.0) as f32
}

fn color_of(numbers: &[f64]) -> Option<Color> {
    match *numbers {
        [gray] => Some(Color::Gray(part(gray))),
        [r, g, b] => Some(Color::Rgb([r, g, b].map(part))),
        [c, m, y, k] => Some(Color::Cmyk([c, m, y, k].map(part))),
        _ => None,
    }
}

/// Changes a hue, a saturation and a brightness to red, green and blue.
fn from_hsb(numbers: &[f64]) -> Option<Color> {
    let [hue, saturation, brightness] = *<&[f64; 3]>::try_from(numbers).ok()?;
    let channel = |offset: f64| {
        let place = (offset + 6.0 * hue.clamp(0.0, 1.0)) % 6.0;
        let dark = saturation.clamp(0.0, 1.0) * place.min(4.0 - place).clamp(0.0, 1.0);
        part(brightness.clamp(0.0, 1.0) * (1.0 - dark))
    };
    Some(Color::Rgb([5.0, 3.0, 1.0].map(channel)))
}

/// Reads a color in the form of dvips, such as `rgb 1 0 0`.
fn color_named(text: &str) -> Option<Color> {
    let (model, rest) = text.trim_start().split_once(' ')?;
    let numbers: Vec<f64> = rest
        .split_ascii_whitespace()
        .take(5)
        .map(number)
        .collect::<Option<_>>()?;
    match (model, numbers.len()) {
        ("hsb", _) => from_hsb(&numbers),
        ("gray", 1) | ("rgb", 3) | ("cmyk", 4) => color_of(&numbers),
        _ => None,
    }
}

fn number(text: &str) -> Option<f64> {
    text.parse().ok().filter(|value: &f64| value.is_finite())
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
        } else if let Some(color) = text.strip_prefix("color ") {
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
        match color_named(name) {
            Some(color) => {
                self.text_color.current = color;
                Ok(())
            }
            None => self.report(Problem::BadSpecial, text),
        }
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

    /// Reports each scope that is open at the end of a page, and closes it.
    pub(crate) fn finish_canvas(&mut self, canvas: &mut Canvas) -> Run<()> {
        while canvas.restore()? {
            self.report(Problem::BadSpecial, "q")?;
        }
        Ok(())
    }

    /// Starts a tile or ends the open tile. A tile has no tile in it.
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
                let items = std::mem::replace(canvas, tile.outer).items.into_vec();
                self.add_output(size_of::<Tiles>() + items.len() * size_of::<Item>())?;
                canvas.state.fill = Some(Filling::Tiles(Rc::new(Tiles {
                    items,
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

    /// Runs one operation. Returns `false` when it is not correct.
    fn draw_operation(
        &mut self,
        canvas: &mut Canvas,
        at: Point,
        name: &str,
        numbers: &[f64],
    ) -> Run<bool> {
        let point = |x: f64, y: f64| Point {
            x: at.x + length(x),
            y: at.y - length(y),
        };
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
            ("Q", []) => return canvas.restore(),
            ("cm", &[a, b, c, d, e, f]) => {
                let Some(matrix) = Matrix::upward([a, b, c, d, e, f], at) else {
                    return Ok(false);
                };
                self.add_output(size_of::<Matrix>())?;
                canvas.add_scoped(Item::Transform(matrix.into()))?;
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
                if lengths.len() % 2 == 1 {
                    return Ok(false);
                }
                let is_dashed = lengths.iter().any(|length| *length >= 1.0);
                let used = if is_dashed { lengths } else { &[] };
                self.add_output(size_of_val(used))?;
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

    /// Paints the path, uses it for a clip that waits, and removes it.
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
                canvas.items.push(Item::Drawing(drawing.into()))?;
            }
            if let Some(rule) = clip {
                canvas.add_scoped(Item::Clip { path, rule })?;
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
        canvas.items.push(Item::Shading(Rc::new(Shading {
            at,
            width,
            height,
            gradient,
            stops,
            opacity: canvas.state.fill_opacity,
        })))?;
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
