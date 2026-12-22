//! The color layers of a glyph (`COLR`) as PDF operators.
//!
//! `COLR` and PDF use the same rules for compositing. A layer that needs
//! more than one group writes its two parts as form XObjects one time, so
//! the output stays as small as the font.

use weavon_font::{
    Affine, Color, ColorStop, CompositeMode, Extend, Fill, GlyphId, PaintOp, PathSink, Point,
};

use super::pictures::push_matrix;
use super::*;

/// A rectangle in the units of the current transformation: the smallest and
/// the largest position in each direction.
type Area = [f64; 4];

/// The area of a glyph without an outer limit, in font units.
const FONT_AREA: Area = [-32768.0, -32768.0, 32767.0, 32767.0];

/// The largest number of times that a gradient repeats in each direction.
const MAX_REPEATS: f64 = 64.0;

/// The largest number of stops of a gradient that repeats.
const MAX_STOPS: usize = 4096;

/// The number of wedges of a gradient around a center.
const WEDGES: u16 = 180;

/// The paint steps of a glyph as a tree.
pub(super) enum Node<'a> {
    Transform(Affine, Vec<Node<'a>>),
    ClipGlyph(GlyphId, Vec<Node<'a>>),
    ClipBox(Area, Vec<Node<'a>>),
    Layer(CompositeMode, Vec<Node<'a>>),
    Fill(&'a Fill),
    /// A fill with the color of the text.
    TextColor,
}

/// Returns the steps as a tree. `other` has the steps for a different text
/// color, so a step that is not equal paints with the text color.
pub(super) fn tree<'a>(ops: &'a [PaintOp], other: &[PaintOp]) -> Vec<Node<'a>> {
    let mut open: Vec<(&PaintOp, Vec<Node<'a>>)> = Vec::new();
    let mut nodes = Vec::new();
    for (index, op) in ops.iter().enumerate() {
        match op {
            PaintOp::Fill(fill) => {
                let text = matches!(fill, Fill::Solid(_)) && other.get(index) != Some(op);
                nodes.push(if text {
                    Node::TextColor
                } else {
                    Node::Fill(fill)
                });
            }
            PaintOp::PopTransform | PaintOp::PopClip | PaintOp::PopLayer => {
                let Some((opener, parent)) = open.pop() else {
                    continue;
                };
                let children = std::mem::replace(&mut nodes, parent);
                nodes.push(match opener {
                    PaintOp::PushTransform(matrix) => Node::Transform(*matrix, children),
                    PaintOp::PushClipGlyph(glyph) => Node::ClipGlyph(*glyph, children),
                    PaintOp::PushClipBox(rect) => {
                        let sides = [rect.x_min, rect.y_min, rect.x_max, rect.y_max];
                        Node::ClipBox(sides.map(f64::from), children)
                    }
                    PaintOp::PushLayer(mode) => Node::Layer(*mode, children),
                    _ => continue,
                });
            }
            _ => open.push((op, std::mem::take(&mut nodes))),
        }
    }
    nodes
}

/// The part of a color that a shading shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Channel {
    Color,
    Alpha,
}

/// The color space of a transparency group, and the kind of mask that the
/// group can be.
#[derive(Clone, Copy)]
enum Space {
    Rgb,
    Gray,
}

/// Writes the layers of the glyphs of one font. All its streams share one
/// resource dictionary.
pub(super) struct Painter<'a> {
    pub(super) file: &'a mut PdfFile,
    data: weavon_font::Face<'a>,
    resources: u32,
    gstates: Vec<String>,
    shadings: Vec<String>,
    xobjects: Vec<u32>,
}

impl<'a> Painter<'a> {
    pub(super) fn new(file: &'a mut PdfFile, data: weavon_font::Face<'a>) -> Self {
        let resources = file.alloc();
        Self {
            file,
            data,
            resources,
            gstates: Vec::new(),
            shadings: Vec::new(),
            xobjects: Vec::new(),
        }
    }

    /// Returns the resource name of an XObject.
    pub(super) fn xobject(&mut self, id: u32) -> String {
        self.xobjects.push(id);
        format!("X{}", self.xobjects.len() - 1)
    }

    /// Writes the resource dictionary and returns its object.
    pub(super) fn finish(self) -> Result<u32> {
        let mut body = String::from("<<");
        for (kind, prefix, entries) in [
            ("ExtGState", 'G', &self.gstates),
            ("Shading", 'S', &self.shadings),
        ] {
            let _ = write!(body, " /{kind} <<");
            for (index, entry) in entries.iter().enumerate() {
                let _ = write!(body, " /{prefix}{index} << {entry} >>");
            }
            body.push_str(" >>");
        }
        body.push_str(" /XObject <<");
        for (index, id) in self.xobjects.iter().enumerate() {
            let _ = write!(body, " /X{index} {id} 0 R");
        }
        body.push_str(" >> >>");
        self.file.object(self.resources, &body)?;
        Ok(self.resources)
    }

    /// Writes the layers of a glyph in font units.
    pub(super) fn paint(&mut self, out: &mut String, nodes: &[Node<'_>]) -> Result<()> {
        self.nodes(out, nodes, FONT_AREA)
    }

    fn nodes(&mut self, out: &mut String, nodes: &[Node<'_>], area: Area) -> Result<()> {
        // A layer mixes with all the content before it.
        let last = nodes.iter().rposition(
            |node| matches!(node, Node::Layer(mode, _) if *mode != CompositeMode::SourceOver),
        );
        let mut rest = nodes;
        if let Some(last) = last
            && let Some((backdrop, after)) = nodes.split_at_checked(last)
            && let Some((Node::Layer(mode, source), after)) = after.split_first()
        {
            self.composite(out, *mode, source, backdrop, area)?;
            rest = after;
        }
        rest.iter().try_for_each(|node| self.node(out, node, area))
    }

    fn node(&mut self, out: &mut String, node: &Node<'_>, area: Area) -> Result<()> {
        match node {
            Node::Fill(Fill::Solid(color)) => {
                out.push_str("q ");
                self.push_color(out, *color);
                push_box(out, area);
                out.push_str("f Q\n");
            }
            Node::Fill(fill) => self.gradient(out, fill, area)?,
            Node::TextColor => {
                push_box(out, area);
                out.push_str("f\n");
            }
            Node::Layer(_, children) => self.nodes(out, children, area)?,
            Node::Transform(matrix, children) => {
                if let Some(area) = area_before(matrix, area) {
                    out.push_str("q ");
                    push_matrix(out, matrix);
                    self.nodes(out, children, area)?;
                    out.push_str("Q\n");
                }
            }
            Node::ClipBox(sides, children) => {
                if let Some(area) = common(area, *sides) {
                    out.push_str("q ");
                    push_box(out, area);
                    out.push_str("W n\n");
                    self.nodes(out, children, area)?;
                    out.push_str("Q\n");
                }
            }
            Node::ClipGlyph(glyph, children) => {
                let mut path = Outline::default();
                // An outline that the font cannot give shows nothing.
                if self.data.outline(*glyph, &mut path).is_err() {
                    return Ok(());
                }
                let Some(area) = path.area.and_then(|inner| common(area, inner)) else {
                    return Ok(());
                };
                match children.as_slice() {
                    [Node::TextColor] => push_parts(out, &[&path.ops, "f\n"]),
                    [Node::Fill(Fill::Solid(color))] => {
                        out.push_str("q ");
                        self.push_color(out, *color);
                        push_parts(out, &[&path.ops, "f Q\n"]);
                    }
                    _ => {
                        push_parts(out, &["q ", &path.ops, "W n\n"]);
                        self.nodes(out, children, area)?;
                        out.push_str("Q\n");
                    }
                }
            }
        }
        Ok(())
    }

    /// Writes `source` on `backdrop` with a mode that is not
    /// [`CompositeMode::SourceOver`].
    fn composite(
        &mut self,
        out: &mut String,
        mode: CompositeMode,
        source: &[Node<'_>],
        backdrop: &[Node<'_>],
        area: Area,
    ) -> Result<()> {
        use CompositeMode as Mode;
        let mut write = |nodes| -> Result<u32> {
            let mut content = String::new();
            self.nodes(&mut content, nodes, area)?;
            self.group(&content, Space::Rgb, area)
        };
        let (source, backdrop) = (write(source)?, write(backdrop)?);
        // Each step paints a part, all of it or only inside or outside of the
        // other part.
        let steps: &[(u32, Option<(u32, bool)>)] = match mode {
            Mode::Clear => &[],
            Mode::Source => &[(source, None)],
            Mode::Destination => &[(backdrop, None)],
            Mode::DestinationOver => &[(source, None), (backdrop, None)],
            Mode::SourceIn => &[(source, Some((backdrop, true)))],
            Mode::DestinationIn => &[(backdrop, Some((source, true)))],
            Mode::SourceOut => &[(source, Some((backdrop, false)))],
            Mode::DestinationOut => &[(backdrop, Some((source, false)))],
            Mode::SourceAtop => &[(backdrop, None), (source, Some((backdrop, true)))],
            Mode::DestinationAtop => &[(source, None), (backdrop, Some((source, true)))],
            Mode::Xor => &[
                (source, Some((backdrop, false))),
                (backdrop, Some((source, false))),
            ],
            mode => {
                let blend = format!("/BM /{}", blend_mode(mode));
                let mut content = String::new();
                self.push_group(&mut content, backdrop, None);
                self.push_group(&mut content, source, Some(blend));
                let both = self.group(&content, Space::Rgb, area)?;
                self.push_group(out, both, None);
                return Ok(());
            }
        };
        for &(part, mask) in steps {
            let mask = mask.map(|(shape, inside)| {
                let invert = " /TR << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0] /N 1 >>";
                soft_mask("Alpha", shape, if inside { "" } else { invert })
            });
            self.push_group(out, part, mask);
        }
        Ok(())
    }

    /// Writes an isolated transparency group and returns its object.
    fn group(&mut self, content: &str, space: Space, [x1, y1, x2, y2]: Area) -> Result<u32> {
        let id = self.file.alloc();
        let resources = self.resources;
        let space = match space {
            Space::Rgb => "RGB",
            Space::Gray => "Gray",
        };
        self.file.flate_stream_fmt(
            id,
            format_args!(
                " /Type /XObject /Subtype /Form /BBox [{} {} {} {}] /Group << /S /Transparency /I true /CS /Device{space} >> /Resources {resources} 0 R",
                Num(x1.floor()),
                Num(y1.floor()),
                Num(x2.ceil()),
                Num(y2.ceil())
            ),
            content.as_bytes(),
        )?;
        Ok(id)
    }

    /// Draws a group with one entry of the graphics state.
    fn push_group(&mut self, out: &mut String, id: u32, state: Option<String>) {
        out.push_str("q ");
        if let Some(state) = state {
            self.push_state(out, state);
        }
        let name = self.xobject(id);
        push_parts(out, &["/", &name, " Do Q\n"]);
    }

    fn push_state(&mut self, out: &mut String, state: String) {
        let index = match self.gstates.iter().position(|known| *known == state) {
            Some(index) => index,
            None => {
                self.gstates.push(state);
                self.gstates.len() - 1
            }
        };
        let _ = write!(out, "/G{index} gs ");
    }

    fn push_color(&mut self, out: &mut String, color: Color) {
        if color.alpha < 1.0 {
            self.push_state(out, format!("/ca {}", Real(f64::from(color.alpha))));
        }
        push_parts(out, &[&components(color, Channel::Color), "rg "]);
    }

    /// Paints the visible area with a gradient. Transparent colors need a
    /// second gradient as the mask of the first one.
    fn gradient(&mut self, out: &mut String, fill: &Fill, area: Area) -> Result<()> {
        let (Fill::Linear { line, .. } | Fill::Radial { line, .. } | Fill::Sweep { line, .. }) =
            fill
        else {
            return Ok(());
        };
        let Some(first) = line.stops.first() else {
            return Ok(());
        };
        out.push_str("q ");
        let alpha = first.color.alpha;
        if line.stops.iter().any(|stop| stop.color.alpha != alpha) {
            let mut content = String::new();
            self.shade(&mut content, fill, Channel::Alpha, area);
            let mask = self.group(&content, Space::Gray, area)?;
            self.push_state(out, soft_mask("Luminosity", mask, ""));
        } else if alpha < 1.0 {
            self.push_state(out, format!("/ca {}", Real(f64::from(alpha))));
        }
        self.shade(out, fill, Channel::Color, area);
        out.push_str("Q\n");
        Ok(())
    }

    fn shade(&mut self, out: &mut String, fill: &Fill, channel: Channel, area: Area) {
        let (kind, coords, stops) = match fill {
            Fill::Solid(_) => return,
            Fill::Linear { start, end, line } => {
                let axis = [f64::from(end.x - start.x), f64::from(end.y - start.y)];
                let length = axis[0] * axis[0] + axis[1] * axis[1];
                let offsets = corners(area).map(|[x, y]| {
                    ((x - f64::from(start.x)) * axis[0] + (y - f64::from(start.y)) * axis[1])
                        / length
                });
                let stops = extended(&line.stops, line.extend, span(offsets));
                let (from, to) = ends(&stops);
                let [x1, y1] = between(start, end, from);
                let [x2, y2] = between(start, end, to);
                (2, vec![x1, y1, x2, y2], stops)
            }
            Fill::Radial {
                start,
                start_radius,
                end,
                end_radius,
                line,
            } => {
                let first = f64::from(*start_radius);
                let growth = f64::from(end_radius - start_radius);
                let shift = f64::from(end.x - start.x).hypot(f64::from(end.y - start.y));
                let far = corners(area)
                    .map(|[x, y]| (x - f64::from(start.x)).hypot(y - f64::from(start.y)))
                    .into_iter()
                    .fold(first, f64::max);
                let speed = growth.abs() - shift;
                let reach = if speed > 0.0 {
                    (far + first) / speed
                } else {
                    f64::INFINITY
                };
                let stops = extended(&line.stops, line.extend, [-reach, reach]);
                let stops = with_circles(stops, first, growth);
                let (from, to) = ends(&stops);
                let [x1, y1] = between(start, end, from);
                let [x2, y2] = between(start, end, to);
                let radius = |offset: f64| (first + growth * offset).max(0.0);
                (3, vec![x1, y1, radius(from), x2, y2, radius(to)], stops)
            }
            Fill::Sweep {
                center,
                start_angle,
                end_angle,
                line,
            } => {
                let angles = [f64::from(*start_angle), f64::from(*end_angle)];
                sweep(out, center, angles, line, channel, area);
                return;
            }
        };
        let (from, to) = ends(&stops);
        let mut body = format!(
            "/ShadingType {kind} /ColorSpace /Device{} /Coords [",
            match channel {
                Channel::Color => "RGB",
                Channel::Alpha => "Gray",
            }
        );
        for value in coords {
            let _ = write!(body, "{} ", Real(value));
        }
        let _ = write!(
            body,
            "] /Domain [{} {}] /Extend [true true] /Function {}",
            Real(from),
            Real(to),
            ramp(&stops, channel)
        );
        self.shadings.push(body);
        let _ = write!(out, "/S{} sh ", self.shadings.len() - 1);
    }
}

fn soft_mask(kind: &str, group: u32, more: &str) -> String {
    format!("/SMask << /Type /Mask /S /{kind} /G {group} 0 R{more} >>")
}

/// Returns the name of a mode that mixes the colors. PDF has no sum of two
/// layers, and `Screen` is the nearest mode.
fn blend_mode(mode: CompositeMode) -> String {
    match mode {
        CompositeMode::Plus => "Screen".to_owned(),
        mode => format!("{mode:?}"),
    }
}

/// Returns the operands of a color operator.
fn components(color: Color, channel: Channel) -> String {
    match channel {
        Channel::Alpha => format!("{} ", Real(f64::from(color.alpha))),
        Channel::Color => [color.red, color.green, color.blue]
            .map(|value| format!("{} ", Real(f64::from(value) / 255.0)))
            .concat(),
    }
}

/// Returns the function of the colors between the stops.
fn ramp(stops: &[ColorStop], channel: Channel) -> String {
    let (mut functions, mut bounds, mut encode) = (String::new(), String::new(), String::new());
    for pair in stops.windows(2) {
        let [a, b] = pair else { continue };
        if a.offset >= b.offset {
            continue;
        }
        // A transparent color does not tint the colors next to it.
        let tint = |own: &ColorStop, other: &ColorStop| {
            let visible = channel == Channel::Alpha || own.color.alpha > 0.0;
            components(if visible { own.color } else { other.color }, channel)
        };
        if !functions.is_empty() {
            let _ = write!(bounds, "{} ", Real(f64::from(a.offset)));
        }
        let _ = write!(
            functions,
            "<< /FunctionType 2 /Domain [0 1] /N 1 /C0 [{}] /C1 [{}] >> ",
            tint(a, b),
            tint(b, a)
        );
        encode.push_str("0 1 ");
    }
    let (from, to) = ends(stops);
    format!(
        "<< /FunctionType 3 /Domain [{} {}] /Functions [{functions}] /Bounds [{bounds}] /Encode [{encode}] >>",
        Real(from),
        Real(to)
    )
}

fn ends(stops: &[ColorStop]) -> (f64, f64) {
    let offset = |stop: Option<&ColorStop>| stop.map_or(0.0, |stop| f64::from(stop.offset));
    (offset(stops.first()), offset(stops.last()))
}

/// Returns stops that cover the offsets `from` to `to`, with a length that
/// is not zero.
fn extended(stops: &[ColorStop], extend: Extend, [from, to]: [f64; 2]) -> Vec<ColorStop> {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return Vec::new();
    };
    let length = last.offset - first.offset;
    if length <= 0.0 {
        let mut stops = stops.to_vec();
        stops.insert(0, moved(first, first.offset - 1.0));
        stops.push(moved(last, last.offset + 1.0));
        return stops;
    }
    if extend == Extend::Pad {
        return stops.to_vec();
    }
    let most = (MAX_STOPS / stops.len()) as f64;
    let turn = |offset: f64| {
        let turn = (offset - f64::from(first.offset)) / f64::from(length);
        let limit = MAX_REPEATS.min(most);
        turn.floor().clamp(-limit, limit) as i32
    };
    let mut all = Vec::new();
    for turn in turn(from)..=turn(to) {
        let shift = turn as f32 * length;
        if extend == Extend::Reflect && turn % 2 != 0 {
            let mirror = first.offset + last.offset + shift;
            let stops = stops.iter().rev();
            all.extend(stops.map(|stop| moved(stop, mirror - stop.offset)));
        } else {
            all.extend(stops.iter().map(|stop| moved(stop, stop.offset + shift)));
        }
    }
    all
}

fn moved(stop: &ColorStop, offset: f32) -> ColorStop {
    ColorStop {
        offset,
        color: stop.color,
    }
}

/// Returns the stops for which the radius `first + growth * offset` is not
/// negative.
fn with_circles(mut stops: Vec<ColorStop>, first: f64, growth: f64) -> Vec<ColorStop> {
    let zero = (-first / growth) as f32;
    let hidden = |stop: &ColorStop| first + growth * f64::from(stop.offset) < 0.0;
    if !stops.iter().any(hidden) {
        return stops;
    }
    let cut = stops.windows(2).find_map(|pair| match pair {
        [a, b] if hidden(a) != hidden(b) => {
            let share = (zero - a.offset) / (b.offset - a.offset);
            Some(ColorStop {
                offset: zero,
                color: mix(a.color, b.color, share),
            })
        }
        _ => None,
    });
    let outer = if growth > 0.0 {
        stops.last()
    } else {
        stops.first()
    }
    .copied();
    stops.retain(|stop| !hidden(stop));
    if let Some(stop) = cut.or(outer.map(|stop| moved(&stop, zero))) {
        let at = if growth > 0.0 { 0 } else { stops.len() };
        stops.insert(at, stop);
    }
    if let [only] = stops.as_slice() {
        let next = moved(only, only.offset + growth.signum() as f32);
        stops.insert(usize::from(growth > 0.0), next);
    }
    stops
}

fn mix(a: Color, b: Color, share: f32) -> Color {
    let mix = |a: f32, b: f32| a + (b - a) * share.clamp(0.0, 1.0);
    let byte = |a: u8, b: u8| mix(f32::from(a), f32::from(b)).round() as u8;
    Color {
        red: byte(a.red, b.red),
        green: byte(a.green, b.green),
        blue: byte(a.blue, b.blue),
        alpha: mix(a.alpha, b.alpha),
    }
}

/// Paints a gradient around a center as wedges. PDF has no such gradient.
/// Each wedge goes below the next one, so no gap shows between them.
fn sweep(
    out: &mut String,
    center: &Point,
    [start, end]: [f64; 2],
    line: &weavon_font::ColorLine,
    channel: Channel,
    area: Area,
) {
    let turn = if (end - start).abs() < 1e-3 {
        1e-3
    } else {
        end - start
    };
    let offset = |angle: f64| (angle - start) / turn;
    let stops = extended(&line.stops, line.extend, span([offset(0.0), offset(360.0)]));
    let [x, y] = [f64::from(center.x), f64::from(center.y)];
    let far = corners(area)
        .map(|[cx, cy]| (cx - x).hypot(cy - y))
        .into_iter()
        .fold(1.0, f64::max);
    let step = 360.0 / f64::from(WEDGES);
    // The corner of a wedge is outside of the circle around the area.
    let radius = far / step.to_radians().cos();
    let operator = match channel {
        Channel::Color => "rg ",
        Channel::Alpha => "g ",
    };
    for wedge in 0..WEDGES {
        let angle = f64::from(wedge) * step;
        let color = color_at(&stops, offset(angle + step / 2.0) as f32);
        push_parts(out, &[&components(color, channel), operator]);
        let _ = write!(out, "{} {} m ", Num(x), Num(y));
        for angle in [angle, angle + step, (angle + 2.0 * step).min(360.0)] {
            let (sin, cos) = angle.to_radians().sin_cos();
            let _ = write!(
                out,
                "{} {} l ",
                Num(x + radius * cos),
                Num(y + radius * sin)
            );
        }
        out.push_str("f\n");
    }
}

fn color_at(stops: &[ColorStop], offset: f32) -> Color {
    let after = stops.partition_point(|stop| stop.offset <= offset);
    let before = after.checked_sub(1).and_then(|index| stops.get(index));
    match (before, stops.get(after)) {
        (Some(a), Some(b)) => {
            let share = (offset - a.offset) / (b.offset - a.offset);
            mix(a.color, b.color, share)
        }
        (Some(stop), None) | (None, Some(stop)) => stop.color,
        (None, None) => Color::BLACK,
    }
}

fn between(start: &Point, end: &Point, offset: f64) -> [f64; 2] {
    let at = |a: f32, b: f32| f64::from(a) + (f64::from(b) - f64::from(a)) * offset;
    [at(start.x, end.x), at(start.y, end.y)]
}

fn corners([x1, y1, x2, y2]: Area) -> [[f64; 2]; 4] {
    [[x1, y1], [x2, y1], [x1, y2], [x2, y2]]
}

fn span<const N: usize>(values: [f64; N]) -> [f64; 2] {
    let smallest = values.into_iter().fold(f64::INFINITY, f64::min);
    [
        smallest,
        values.into_iter().fold(f64::NEG_INFINITY, f64::max),
    ]
}

/// Returns the common part of two areas, or `None` when it is empty.
fn common(a: Area, b: Area) -> Option<Area> {
    let area = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (area[0] < area[2] && area[1] < area[3]).then_some(area)
}

/// Returns the area that `matrix` moves to an area that contains `area`, or
/// `None` when the transformation makes each area empty.
fn area_before(matrix: &Affine, area: Area) -> Option<Area> {
    let [xx, yx, xy, yy, dx, dy] = [
        matrix.xx, matrix.yx, matrix.xy, matrix.yy, matrix.dx, matrix.dy,
    ]
    .map(f64::from);
    let determinant = xx * yy - xy * yx;
    if determinant.abs() < 1e-9 || !determinant.is_finite() {
        return None;
    }
    let points = corners(area).map(|[x, y]| {
        let (x, y) = (x - dx, y - dy);
        [
            (yy * x - xy * y) / determinant,
            (xx * y - yx * x) / determinant,
        ]
    });
    let [x1, x2] = span(points.map(|[x, _]| x));
    let [y1, y2] = span(points.map(|[_, y]| y));
    Some([x1, y1, x2, y2])
}

fn push_box(out: &mut String, [x1, y1, x2, y2]: Area) {
    let _ = write!(
        out,
        "{} {} {} {} re ",
        Num(x1),
        Num(y1),
        Num(x2 - x1),
        Num(y2 - y1)
    );
}

/// The path of a glyph as PDF operators, and the area that contains it.
#[derive(Default)]
struct Outline {
    ops: String,
    area: Option<Area>,
    last: (f32, f32),
}

impl Outline {
    fn push(&mut self, points: &[(f32, f32)], operator: &str) {
        for &(x, y) in points {
            let (px, py) = (f64::from(x), f64::from(y));
            push_num(&mut self.ops, px);
            self.ops.push(' ');
            push_num(&mut self.ops, py);
            self.ops.push(' ');
            let [x1, y1, x2, y2] = self.area.unwrap_or([px, py, px, py]);
            self.area = Some([x1.min(px), y1.min(py), x2.max(px), y2.max(py)]);
            self.last = (x, y);
        }
        self.ops.push_str(operator);
    }
}

impl PathSink for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.push(&[(x, y)], "m ");
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(&[(x, y)], "l ");
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x0, y0) = self.last;
        let near = |from: f32, control: f32| from + (control - from) * 2.0 / 3.0;
        self.cubic_to(near(x0, x1), near(y0, y1), near(x, x1), near(y, y1), x, y);
    }

    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.push(&[(x1, y1), (x2, y2), (x, y)], "c ");
    }

    fn close(&mut self) {
        self.ops.push_str("h ");
    }
}
