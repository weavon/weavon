//! Bounded import of single-page PDFs and individual PDF Form streams.
//!
//! The adapter resolves generation-zero objects across revisions. It reads
//! plain and FlateDecode streams, rectangular clips, and device colours.
//! Unsupported font mappings return [RefusalReason::UnsupportedPdf].
mod document;
mod font;
mod inflate;
mod lexer;
mod objects;

use crate::{
    Color, Command, Figure, Path, Point, Rect, RefusalReason, TextSpan, UnplotOutcome,
    geometry::{MAX_DEPTH, MAX_ELEMENTS, MAX_TEXT},
    unplot,
};
use RefusalReason::{BudgetExceeded, InvalidPdf, UnsupportedPdf};
use lexer::{Lexer, Token};
type Result<T> = std::result::Result<T, RefusalReason>;

/// Extract the only chart on a single PDF page.
pub fn unplot_pdf(bytes: &[u8]) -> UnplotOutcome {
    match parse_pdf(bytes) {
        Ok(fig) => unplot(&fig),
        Err(reason) => UnplotOutcome::Refused(reason),
    }
}
/// Read one PDF page with its inherited rotation and resources.
pub fn parse_pdf(bytes: &[u8]) -> Result<Figure> {
    document::page(bytes, None)
}

/// Read a page and its displayed width and height in points.
pub fn parse_sized_page(bytes: &[u8]) -> Result<(Figure, f64, f64)> {
    let mut size = (0., 0.);
    let figure = document::page(bytes, Some(&mut size))?;
    Ok((figure, size.0, size.1))
}
/// Read one Form XObject by object number, in its local coordinates.
pub fn parse_pdf_form(bytes: &[u8], object: u32) -> Result<Figure> {
    document::form(bytes, object)
}

#[derive(Clone, Copy)]
struct Matrix([f64; 6]);
impl Default for Matrix {
    fn default() -> Self {
        Self([1., 0., 0., 1., 0., 0.])
    }
}
impl Matrix {
    fn map(self, x: f64, y: f64) -> Point {
        let [a, b, c, d, e, f] = self.0;
        Point::new(a * x + c * y + e, b * x + d * y + f)
    }
    fn point(self, x: f64, y: f64) -> Result<Point> {
        let p = self.map(x, y);
        if !p.valid() {
            return Err(RefusalReason::InvalidGeometry);
        }
        Ok(p)
    }
    fn concat(self, [a, b, c, d, e, f]: [f64; 6]) -> Result<Self> {
        let [u, v, w, z, _, _] = self.0;
        let p = self.map(e, f);
        let m = Self([
            u * a + w * b,
            v * a + z * b,
            u * c + w * d,
            v * c + z * d,
            p.x,
            p.y,
        ]);
        if m.0.iter().any(|n| n.abs() > 1e7 || !n.is_finite()) {
            return Err(InvalidPdf);
        }
        Ok(m)
    }
    fn shift(self, x: f64, y: f64) -> Result<Self> {
        self.concat([1., 0., 0., 1., x, y])
    }
}
#[derive(Clone)]
struct State {
    transform: Matrix,
    fill: Color,
    stroke: Color,
    dash: Vec<f64>,
    clip: Option<Rect>,
    fill_visible: bool,
    stroke_visible: bool,
    font: String,
    encoding: font::Encoding,
    size: f64,
    leading: f64,
}
impl Default for State {
    fn default() -> Self {
        Self {
            transform: Matrix::default(),
            fill: Color::Gray(0.),
            stroke: Color::Gray(0.),
            dash: vec![],
            clip: None,
            fill_visible: true,
            stroke_visible: true,
            font: String::new(),
            encoding: font::Encoding::default(),
            size: 10.,
            leading: 0.,
        }
    }
}
struct Run {
    end: Matrix,
    size: f64,
    font: String,
}
impl Run {
    fn offset(&self, m: Matrix) -> Option<(f64, f64)> {
        let [a, b, c, d, x, y] = self.end.0;
        if self.end.0[..4] != m.0[..4] {
            return None;
        }
        let det = (a * d - b * c) * self.size;
        if det == 0. {
            return None;
        }
        let dx = m.0[4] - x;
        let dy = m.0[5] - y;
        Some(((dx * d - dy * c) / det, (dy * a - dx * b) / det))
    }
}
#[derive(Default)]
struct Text {
    line: Matrix,
    position: Matrix,
    last: Option<Run>,
    moved: bool,
    active: bool,
}
impl Text {
    fn show(&mut self, s: &State, bytes: &[u8], out: &mut Vec<TextSpan>) -> Result<()> {
        if !self.active {
            return Err(InvalidPdf);
        }
        let text = s.encoding.text(bytes)?;
        if text.is_empty() {
            return Ok(());
        }
        let m = s.transform.concat(self.position.0)?;
        let width = text.chars().count() as f64 * s.size * 0.5;
        let bounds =
            Rect::from_points(m.point(0., -0.15 * s.size)?, m.point(width, 0.82 * s.size)?);
        self.position = self.position.shift(width, 0.)?;
        if !bounds.valid() {
            return Err(InvalidPdf);
        }
        let moved = std::mem::take(&mut self.moved);
        let previous = self.last.take();
        if !s.fill_visible || s.clip.is_some_and(|r| r.intersection(bounds).is_none()) {
            return Ok(());
        }
        self.last = Some(Run {
            end: m.shift(width, 0.)?,
            size: s.size,
            font: s.font.clone(),
        });
        if let (Some(prev), Some(old)) = (previous, out.last_mut())
            && let Some((gap, rise)) = prev.offset(m)
        {
            let power = old.text == "10" || old.text.ends_with("×10");
            let exponent = power
                && (0.1..=0.9).contains(&rise)
                && (-0.25..=0.45).contains(&gap)
                && s.size < prev.size
                && text
                    .chars()
                    .all(|c| c.is_ascii_digit() || "+-−".contains(c));
            let signed = ["^−", "^-", "^+"]
                .iter()
                .any(|suffix| old.text.ends_with(suffix))
                && text.bytes().all(|b| b.is_ascii_digit());
            let glyph =
                text.chars().count() == 1 && !text.starts_with(|c: char| c.is_ascii_digit());
            let continuous = if moved && glyph {
                (-0.4..=0.5).contains(&gap)
            } else {
                (-0.35..=0.12).contains(&gap) && (!moved || text.chars().count() == 1)
            };
            if exponent
                || (continuous
                    && rise.abs() <= 0.1
                    && s.size == prev.size
                    && (s.font == prev.font || signed))
            {
                if old.text.len() + text.len() + usize::from(exponent) > MAX_TEXT {
                    return Err(BudgetExceeded);
                }
                if exponent {
                    old.text.push('^')
                }
                old.text.push_str(&text);
                let r = old.bounds;
                old.bounds = Rect::new(
                    r.left.min(bounds.left),
                    r.bottom.min(bounds.bottom),
                    r.right.max(bounds.right),
                    r.top.max(bounds.top),
                );
                return Ok(());
            }
        }
        if text.trim().is_empty() {
            self.last = None
        } else {
            if out.len() >= 2048 {
                return Err(BudgetExceeded);
            }
            out.push(TextSpan { text, bounds });
        }
        Ok(())
    }
}
fn numbers<const N: usize>(args: &[Token]) -> Result<[f64; N]> {
    if args.len() != N {
        return Err(InvalidPdf);
    }
    let mut values = [0.; N];
    for (v, t) in values.iter_mut().zip(args) {
        *v = t.number()?
    }
    Ok(values)
}
fn name<'a>(args: &[Token<'a>]) -> Result<&'a str> {
    match args {
        [Token::Word(s)] if s.starts_with('/') => Ok(s),
        _ => Err(InvalidPdf),
    }
}
fn current(commands: &[Command]) -> Result<Point> {
    match commands.last() {
        Some(Command::MoveTo(p) | Command::LineTo(p) | Command::CurveTo(_, _, p)) => Ok(*p),
        _ => Err(InvalidPdf),
    }
}
fn paint(
    op: &str,
    commands: &mut Vec<Command>,
    s: &mut State,
    clip: &mut bool,
    fig: &mut Figure,
) -> Result<()> {
    if *clip {
        let r = match commands.as_slice() {
            [Command::Rect(r)] => *r,
            _ => Path {
                commands: commands.clone(),
                ..Path::default()
            }
            .rectangle()
            .ok_or(UnsupportedPdf)?,
        };
        s.clip = Some(match s.clip {
            Some(old) => old.intersection(r).ok_or(UnsupportedPdf)?,
            None => r,
        });
        *clip = false;
    }
    if op == "n" || commands.is_empty() {
        commands.clear();
        return Ok(());
    }
    if matches!(op, "s" | "b" | "b*") {
        commands.push(Command::Close)
    }
    let path = Path {
        commands: std::mem::take(commands),
        stroke: (s.stroke_visible && matches!(op, "s" | "S" | "B" | "B*" | "b" | "b*"))
            .then_some(s.stroke),
        fill: (s.fill_visible && !matches!(op, "s" | "S")).then_some(s.fill),
        dash: s.dash.clone(),
        clip: s.clip,
    };
    if path.stroke.or(path.fill).is_some()
        && path
            .bounds()
            .is_some_and(|r| r.width() > 0. || r.height() > 0.)
    {
        if fig.paths.len() >= 16384 {
            return Err(BudgetExceeded);
        }
        fig.paths.push(path)
    }
    Ok(())
}

/// Interpret one decoded PDF content stream. Text bounds use half-em advances
/// when the stream does not give separate glyph positions.
pub fn parse_content(bytes: &[u8]) -> Result<Figure> {
    if bytes.len() > document::LIMIT {
        return Err(BudgetExceeded);
    }
    let mut fig = Figure::default();
    let mut reader = document::Reader::default();
    interpret(bytes, State::default(), &mut fig, &mut reader, None, 0)?;
    fig.validate()?;
    Ok(fig)
}

fn interpret(
    bytes: &[u8],
    mut state: State,
    fig: &mut Figure,
    reader: &mut document::Reader<'_>,
    parent: Option<usize>,
    depth: usize,
) -> Result<()> {
    let mut lexer = Lexer {
        data: bytes,
        pos: 0,
        left: MAX_ELEMENTS * 12,
    };
    let mut args = Vec::new();
    let mut array = false;
    let mut array_len = None;

    let mut stack = Vec::new();
    let mut commands = Vec::new();
    let mut clip = false;

    let mut text = Text::default();

    while let Some(token) = lexer.next()? {
        let op = match token.word() {
            Some("[") if !array && array_len.is_none() && args.is_empty() => {
                array = true;
                continue;
            }
            Some("]") if array => {
                array = false;
                array_len = Some(args.len());
                continue;
            }
            Some("[" | "]") => return Err(InvalidPdf),
            Some(w) if !w.starts_with('/') && !array => w,
            _ => {
                if args.len() >= 2048 {
                    return Err(BudgetExceeded);
                }
                args.push(token);
                continue;
            }
        };
        match (op, array_len.take()) {
            ("d", Some(len)) if len + 1 == args.len() => {}
            ("TJ", Some(len)) if len == args.len() => {}
            ("d" | "TJ", _) | (_, Some(_)) => return Err(InvalidPdf),
            _ => {}
        }
        reader.count += 1;
        if reader.count > MAX_ELEMENTS {
            return Err(BudgetExceeded);
        }
        let m = state.transform;
        if matches!(op, "l" | "c" | "v" | "y" | "h") && commands.is_empty() {
            return Err(InvalidPdf);
        }
        match op {
            "q" => {
                if stack.len() >= MAX_DEPTH {
                    return Err(BudgetExceeded);
                }
                stack.push(state.clone())
            }
            "Q" => state = stack.pop().ok_or(InvalidPdf)?,
            "cm" => state.transform = m.concat(numbers(&args)?)?,
            "m" | "l" => {
                let [x, y] = numbers(&args)?;
                let p = m.point(x, y)?;
                commands.push(if op == "m" {
                    Command::MoveTo(p)
                } else {
                    Command::LineTo(p)
                })
            }
            "c" => {
                let [a, b, c, d, x, y] = numbers(&args)?;
                commands.push(Command::CurveTo(
                    m.point(a, b)?,
                    m.point(c, d)?,
                    m.point(x, y)?,
                ))
            }
            "v" | "y" => {
                let [a, b, x, y] = numbers(&args)?;
                let (p, q) = (m.point(a, b)?, m.point(x, y)?);
                commands.push(if op == "v" {
                    Command::CurveTo(current(&commands)?, p, q)
                } else {
                    Command::CurveTo(p, q, q)
                })
            }
            "re" => {
                let [x, y, w, h] = numbers(&args)?;
                let a = m.point(x, y)?;
                let b = m.point(x + w, y + h)?;
                if w == 0. || h == 0. {
                    commands.extend([Command::MoveTo(a), Command::LineTo(b)])
                } else if (m.0[1] == 0. && m.0[2] == 0.) || (m.0[0] == 0. && m.0[3] == 0.) {
                    commands.push(Command::Rect(Rect::from_points(a, b)))
                } else {
                    commands.extend([
                        Command::MoveTo(a),
                        Command::LineTo(m.point(x + w, y)?),
                        Command::LineTo(b),
                        Command::LineTo(m.point(x, y + h)?),
                        Command::Close,
                    ])
                }
            }
            "h" => commands.push(Command::Close),
            "W" | "W*" => clip = true,
            "s" | "S" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" => {
                paint(op, &mut commands, &mut state, &mut clip, fig)?
            }
            "gs" => {
                reader.graphics(parent.ok_or(UnsupportedPdf)?, name(&args)?, &mut state)?;
            }
            "cs" | "CS" => {
                let initial = match name(&args)? {
                    "/DeviceGray" => Color::Gray(0.),
                    "/DeviceRGB" => Color::Rgb(0., 0., 0.),
                    "/DeviceCMYK" => Color::Cmyk(0., 0., 0., 1.),
                    _ => return Err(UnsupportedPdf),
                };
                if op == "CS" {
                    state.stroke = initial
                } else {
                    state.fill = initial
                }
            }
            "G" | "g" | "RG" | "rg" | "K" | "k" | "SC" | "sc" | "SCN" | "scn" => {
                let target = if op.as_bytes()[0].is_ascii_uppercase() {
                    &mut state.stroke
                } else {
                    &mut state.fill
                };
                let components = match op {
                    "G" | "g" => 1,
                    "RG" | "rg" => 3,
                    "K" | "k" => 4,
                    _ => match target {
                        Color::Gray(_) => 1,
                        Color::Rgb(..) => 3,
                        Color::Cmyk(..) => 4,
                    },
                };
                *target = match components {
                    1 => Color::Gray(numbers::<1>(&args)?[0]),
                    3 => {
                        let [r, g, b] = numbers(&args)?;
                        Color::Rgb(r, g, b)
                    }
                    _ => {
                        let [c, m, y, k] = numbers(&args)?;
                        Color::Cmyk(c, m, y, k)
                    }
                };
                target.rgb()?;
            }
            "d" => {
                let (phase, dash) = args.split_last().ok_or(InvalidPdf)?;
                phase.number()?;
                if dash.len() > 64 {
                    return Err(BudgetExceeded);
                }
                state.dash = dash.iter().map(Token::number).collect::<Result<Vec<_>>>()?;
            }
            "BT" => {
                if text.active {
                    return Err(InvalidPdf);
                }
                text = Text {
                    active: true,
                    ..Text::default()
                }
            }
            "ET" => {
                if !text.active {
                    return Err(InvalidPdf);
                }
                text.active = false
            }
            "Tm" => {
                text.line = Matrix(numbers(&args)?);
                text.position = text.line;
                text.moved = true
            }
            "Td" | "TD" | "T*" => {
                let [x, y] = if op == "T*" {
                    [0., -state.leading]
                } else {
                    numbers(&args)?
                };
                if op == "TD" {
                    state.leading = -y
                }
                text.moved = true;
                if op == "T*" {
                    text.last = None
                }
                text.line = text.line.shift(x, y)?;
                text.position = text.line;
            }
            "Tf" => {
                let (size, names) = args.split_last().ok_or(InvalidPdf)?;
                let font = name(names)?;
                state.font = font.to_owned();
                state.encoding = match parent {
                    Some(id) => reader.font(id, font)?,
                    None => font::Encoding::Direct,
                };
                state.size = size.number()?;
                if !(0.0..=1e5).contains(&state.size) {
                    return Err(InvalidPdf);
                }
            }
            "TL" => state.leading = numbers::<1>(&args)?[0],
            "Tj" | "TJ" => {
                for t in &args {
                    match t {
                        Token::Text(b) => text.show(&state, b, &mut fig.text)?,
                        Token::Number(n) if op == "TJ" => {
                            text.position = text.position.shift(-n * state.size / 1000., 0.)?
                        }
                        _ => return Err(InvalidPdf),
                    }
                }
            }
            "Do" => {
                let name = name(&args)?;
                if depth >= 8 {
                    return Err(BudgetExceeded);
                }
                if let Some(parent) = parent {
                    if let Some(child) = reader.child(parent, name, &state)? {
                        interpret(
                            &child.data,
                            child.state,
                            fig,
                            reader,
                            Some(child.resources),
                            depth + 1,
                        )?
                    } else {
                        fig.raster = true
                    }
                } else if name.starts_with("/Im") {
                    fig.raster = true
                } else {
                    return Err(UnsupportedPdf);
                }
            }
            "w" | "j" | "J" | "M" | "i" | "ri" | "BMC" | "EMC" => {}
            _ => return Err(UnsupportedPdf),
        }
        args.clear();
    }
    if !stack.is_empty()
        || array
        || array_len.is_some()
        || clip
        || !args.is_empty()
        || !commands.is_empty()
        || text.active
    {
        return Err(InvalidPdf);
    }
    Ok(())
}
