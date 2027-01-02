use super::*;
use crate::direction::{self, Direction};
use alloc::collections::{BTreeMap, BTreeSet};
use font::Font;
use layers::{Layer, Layers};
use paint::{Alpha, Brush, Canvas, Ink, Space};
use syntax::{BAD, Lexer, Objects, Value};
mod annotations;
mod encoding;
mod font;
mod layers;
mod paint;
pub(crate) mod syntax;

fn pt(v: f64) -> Result<i32> {
    if !v.is_finite() || v.abs() > 40_000.0 {
        return Err(BAD);
    }
    Ok((v * 1000.0 + if v < 0.0 { -0.5 } else { 0.5 }) as i32)
}

#[derive(Clone, Copy)]
struct Matrix {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    x: f64,
    y: f64,
}
impl Matrix {
    const ID: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        x: 0.0,
        y: 0.0,
    };
    fn read(args: &[Value]) -> Result<Self> {
        let [a, b, c, d, x, y] = numbers(args)?;
        Ok(Self { a, b, c, d, x, y })
    }
    fn concat(self, r: Self) -> Self {
        Self {
            a: self.a * r.a + self.c * r.b,
            b: self.b * r.a + self.d * r.b,
            c: self.a * r.c + self.c * r.d,
            d: self.b * r.c + self.d * r.d,
            x: self.x + self.a * r.x + self.c * r.y,
            y: self.y + self.b * r.x + self.d * r.y,
        }
    }
    fn shift(&mut self, x: f64, y: f64) {
        self.x += x * self.a + y * self.c;
        self.y += y * self.d + x * self.b;
    }
    fn point(&self, x: f64, y: f64, height: i32) -> Result<(i32, i32)> {
        Ok((
            pt(self.x + self.a * x + self.c * y)?,
            height - pt(self.y + self.d * y + self.b * x)?,
        ))
    }
    /// Bounds of a box after this transform, clamped to valid coordinates.
    fn bounds(&self, [x0, y0, x1, y1]: [f64; 4], height: i32) -> Rect {
        let milli = |v: f64| (v * 1000.0).clamp(-4e7, 4e7) as i32;
        [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
            .map(|(x, y)| {
                let at = (
                    milli(self.x + self.a * x + self.c * y),
                    height - milli(self.y + self.d * y + self.b * x),
                );
                rect(at, at)
            })
            .into_iter()
            .fold(None, |sum: Option<Rect>, r| {
                Some(sum.map_or(r, |s| s.union(r)))
            })
            .unwrap_or_default()
    }
    fn upright(&self) -> bool {
        self.b.abs() <= 1e-6 && self.c.abs() <= 1e-6
    }
}
fn numbers<const N: usize>(args: &[Value]) -> Result<[f64; N]> {
    if args.len() != N {
        return Err(BAD);
    }
    let mut out = [0.0; N];
    for (n, v) in out.iter_mut().zip(args) {
        *n = v.num()?;
    }
    Ok(out)
}
fn rect((x, y): (i32, i32), (r, b): (i32, i32)) -> Rect {
    Rect {
        x: x.min(r),
        y: y.min(b),
        w: (x - r).abs(),
        h: (y - b).abs(),
    }
}
#[derive(Clone)]
struct State {
    clip: Option<usize>,
    /// The part of the page that clips, form boxes and the crop box leave.
    window: Option<Rect>,
    /// A clip that is not one upright box. The window is then only its bounds.
    loose: bool,
    ctm: Matrix,
    tm: Matrix,
    line: Matrix,
    font: String,
    size: f64,
    leading: f64,
    rise: f64,
    scale: f64,
    word: f64,
    letter: f64,
    mode: u32,
    fill: Brush,
    stroke: Brush,
    blended: bool,
    masked: bool,
    /// The most opaque result that the enclosing transparency groups allow.
    veil: Alpha,
    pen: f64,
    dashed: bool,
}
impl State {
    fn new(ctm: Matrix, window: Option<Rect>) -> Self {
        Self {
            ctm,
            window,
            loose: false,
            clip: None,
            tm: Matrix::ID,
            line: Matrix::ID,
            font: String::new(),
            size: 0.0,
            leading: 0.0,
            rise: 0.0,
            scale: 1.0,
            word: 0.0,
            letter: 0.0,
            mode: 0,
            fill: Brush::BLACK,
            stroke: Brush::BLACK,
            blended: false,
            masked: false,
            veil: Alpha::Opaque,
            pen: 1.0,
            dashed: false,
        }
    }
    fn move_line(&mut self, x: f64, y: f64) {
        self.line.shift(x, y);
        self.tm = self.line
    }
    fn narrow(&mut self, area: Rect) {
        self.window = self.window.and_then(|w| w.intersect(area));
    }
    /// The brush after the blend mode and the soft mask.
    fn effective(&self, brush: Brush) -> Brush {
        let limit = if self.blended || self.masked {
            Alpha::Partial
        } else {
            Alpha::Opaque
        };
        Brush {
            alpha: brush.alpha.min(limit).min(self.veil),
            ..brush
        }
    }
    fn text_ink(&self) -> Result<(Ink, Alpha)> {
        let (fill, stroke) = (self.effective(self.fill), self.effective(self.stroke));
        match self.mode {
            0 => Ok((fill.ink, fill.alpha)),
            1 => Ok((stroke.ink, stroke.alpha)),
            2 if fill.ink == stroke.ink => Ok((fill.ink, fill.alpha)),
            2 => Ok((None, fill.alpha)),
            3 | 7 => Err(Error::Unsupported("invisible text")),
            _ => Err(Error::Unsupported("text clipping path")),
        }
    }
    fn show(
        &mut self,
        bytes: &[u8],
        font: &Font,
        layer: Layer,
        canvas: &mut Canvas,
        f: &mut Fuel,
    ) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let (ink, alpha) = self.text_ink()?;
        let (mut text, glyphs) = font.decode(bytes, f)?;
        let height = canvas.page.height;
        let m = self.ctm.concat(self.tm);
        let rotated = !m.upright() || m.a * self.size <= 0.0 || m.d * self.size <= 0.0;
        let mag = weavon_base::math::hypot(m.a, m.b);
        let size = pt(weavon_base::math::hypot(m.c, m.d) * self.size.abs())?;
        if size <= 0 || size > 1_000_000 || mag * self.scale <= 0.0 {
            return Err(BAD);
        }
        let (x, baseline) = m.point(0.0, self.rise, height)?;
        let along = if rotated { mag } else { m.a };
        let mut advances = Vec::new();
        let mut sum = 0.0;
        let mut start = 0;
        for glyph in &glyphs {
            let word = if glyph.word_space { self.word } else { 0.0 };
            let step =
                (f64::from(glyph.width) * self.size / 1000.0 + self.letter + word) * self.scale;
            let count = text[start..glyph.end].chars().count();
            let share = pt(step * along / count as f64)?.max(0);
            advances.extend(core::iter::repeat_n(share, count));
            sum += step;
            start = glyph.end;
        }
        let certain = direction::certain(&text);
        if Direction::of(&text) == Direction::Right {
            (text, advances) = reorder(&text, &glyphs, &advances);
        }
        self.tm.shift(sum, 0.0);
        let bounds = if rotated {
            let mut bounds = rect((x, baseline), m.point(sum, self.rise, height)?);
            for dx in [0., sum] {
                for dy in [-0.2, 0.8] {
                    let point = m.point(dx, self.rise + self.size * dy, height)?;
                    bounds = bounds.union(rect(point, point));
                }
            }
            bounds
        } else {
            Rect {
                x,
                y: baseline - size * 4 / 5,
                w: pt(sum * m.a)?.max(1),
                h: size,
            }
        };
        f.reserve(512 + font.name.len())?;
        let shown = self.window.and_then(|w| w.intersect(bounds));
        let whole = shown.is_some_and(|r| r.w >= bounds.w - size / 10 && r.h >= bounds.h * 3 / 5);
        let atom = Atom {
            clip: self.clip,
            bounds,
            paint: Paint::Text(Run {
                text,
                rotated,
                font: font.name.clone(),
                size,
                baseline,
                advances,
                unproven: !certain
                    || !whole
                    || self.loose
                    || layer != Layer::On
                    || alpha != Alpha::Opaque
                    || size < 1000,
            }),
        };
        if shown.is_none() || layer == Layer::Off || alpha == Alpha::Clear {
            canvas.page.unpainted.push(atom)
        } else {
            canvas.text(atom, ink)
        }
        Ok(())
    }
}
/// Rewrite glyphs from paint order into reading order.
fn reorder(text: &str, glyphs: &[font::Glyph], advances: &[i32]) -> (String, Vec<i32>) {
    let mut parts = Vec::new();
    let (mut start, mut at) = (0, 0);
    for glyph in glyphs {
        let part = &text[start..glyph.end];
        let count = part.chars().count();
        parts.push((part, &advances[at..at + count]));
        start = glyph.end;
        at += count;
    }
    let directions = parts.iter().map(|p| Direction::of(p.0)).collect::<Vec<_>>();
    let mut out = (String::new(), Vec::new());
    for i in direction::logical(&directions) {
        out.0.push_str(parts[i].0);
        out.1.extend(parts[i].1);
    }
    out
}

/// The current path as exact boxes and as the bounds of its other segments.
#[derive(Default)]
struct Outline {
    edges: Vec<Rect>,
    curves: Vec<Rect>,
    boxes: Vec<(Rect, bool)>,
    pen: Option<(i32, i32)>,
    start: Option<(i32, i32)>,
    lines: usize,
    moves: usize,
    rotated_box: bool,
}
impl Outline {
    fn bounds(&self) -> Option<Rect> {
        self.edges
            .iter()
            .chain(&self.curves)
            .copied()
            .reduce(Rect::union)
    }
    /// Whether the path is one box with upright sides.
    fn upright_box(&self, ctm: Matrix) -> bool {
        if !self.curves.is_empty() || self.rotated_box {
            return false;
        }
        if self.lines == 0 {
            return self.boxes.len() == 1 && ctm.upright();
        }
        if self.moves != 1 || !self.boxes.is_empty() || !(3..=4).contains(&self.lines) {
            return false;
        }
        let (Some(start), Some(end), Some(b)) = (self.start, self.pen, self.bounds()) else {
            return false;
        };
        let opposite = (b.x + b.w, b.y + b.h);
        let sides = [
            rect((b.x, b.y), (opposite.0, b.y)),
            rect((b.x, b.y), (b.x, opposite.1)),
            rect((opposite.0, b.y), opposite),
            rect((b.x, opposite.1), opposite),
        ];
        let closed = self.lines == 4 && start == end;
        (closed || self.lines == 3)
            && sides
                .iter()
                .all(|side| self.edges.contains(side) || !closed && *side == rect(start, end))
    }
    fn line(&mut self, to: (i32, i32)) -> Result<()> {
        self.edges.push(rect(self.pen.ok_or(BAD)?, to));
        self.lines += 1;
        self.pen = Some(to);
        Ok(())
    }
    /// Record the filled areas. A box is exact when no other shape can cut it.
    fn fill(&self, even_odd: bool, s: &State, canvas: &mut Canvas) {
        let brush = s.effective(s.fill);
        let known = brush.ink.is_some();
        let area = |r: Rect| s.window.and_then(|w| w.intersect(r));
        if self.lines == 0 && self.curves.is_empty() {
            let same_way = self.boxes.windows(2).all(|w| w[0].1 == w[1].1);
            let exact = self.boxes.len() == 1 || same_way && !even_odd;
            for &(r, _) in &self.boxes {
                canvas.mark(
                    area(r),
                    brush,
                    known && exact && !s.loose && s.ctm.upright(),
                );
            }
        } else if let Some(r) = self.bounds() {
            let exact = self.curves.is_empty()
                && self.boxes.is_empty()
                && (3..=4).contains(&self.lines)
                && self.edges.iter().all(|e| e.w == 0 || e.h == 0);
            canvas.mark(area(r), brush, known && exact && !s.loose);
        }
    }
    fn stroke(&self, s: &State, canvas: &mut Canvas) -> Result<()> {
        let width = pt(s.pen * weavon_base::math::hypot(s.ctm.a, s.ctm.b))?;
        if width < 3000 {
            return Ok(());
        }
        let brush = s.effective(s.stroke);
        for (r, straight) in self
            .edges
            .iter()
            .map(|r| (r, r.w == 0 || r.h == 0))
            .chain(self.curves.iter().map(|r| (r, false)))
        {
            let (dx, dy) = match (straight, r.w == 0) {
                (true, true) => (width / 2, 0),
                (true, false) => (0, width / 2),
                _ => (width / 2, width / 2),
            };
            let wide = Rect {
                x: r.x - dx,
                y: r.y - dy,
                w: r.w + 2 * dx,
                h: r.h + 2 * dy,
            };
            canvas.mark(
                s.window.and_then(|w| w.intersect(wide)),
                brush,
                straight && !s.dashed && !s.loose && brush.ink.is_some(),
            );
        }
        Ok(())
    }
}

struct Interpreter<'a, 'b> {
    objects: &'a Objects<'b>,
    layers: &'a Layers,
    layer: Layer,
    resources: &'a Value,
    canvas: &'a mut Canvas,
    fonts: BTreeMap<String, Font>,
}
impl Interpreter<'_, '_> {
    /// Run a form object. The caller has placed its coordinate system.
    fn form(&mut self, id: &Value, mut state: State, layer: Layer, f: &mut Fuel) -> Result<()> {
        let objects = self.objects;
        let desc = objects.resolve(id)?;
        let resources = objects.get(desc, "Resources")?.unwrap_or(self.resources);
        if objects.get(desc, "Group")?.is_some() {
            state.veil = state.effective(state.fill).alpha;
            state.fill.alpha = Alpha::Opaque;
            state.stroke.alpha = Alpha::Opaque;
            state.blended = false;
            state.masked = false;
        }
        if let Some(m) = objects.get(desc, "Matrix")? {
            state.ctm = state.ctm.concat(Matrix::read(m.array()?)?)
        }
        if let Some(b) = objects.get(desc, "BBox")? {
            let area = state
                .ctm
                .bounds(numbers(b.array()?)?, self.canvas.page.height);
            state.loose |= !state.ctm.upright();
            state.narrow(area);
        }
        let raw = objects.stream(id, f)?;
        nested(f, |f| {
            Interpreter {
                objects,
                resources,
                layer,
                layers: self.layers,
                canvas: self.canvas,
                fonts: BTreeMap::new(),
            }
            .run(&raw, state, f)
        })
    }
    fn xobject(&mut self, key: &str, s: &State, layer: Layer, f: &mut Fuel) -> Result<()> {
        let objects = self.objects;
        let height = self.canvas.page.height;
        let resource = objects
            .get(self.resources, "XObject")?
            .ok_or(BAD)?
            .get(key)
            .ok_or(BAD)?;
        let desc = objects.resolve(resource)?;
        let layer = match desc.get("OC") {
            Some(group) => layer.max(self.layers.state(objects, group)?),
            None => layer,
        };
        if desc.is("Subtype", "Image") {
            let bounds = rect(
                s.ctm.point(0.0, 0.0, height)?,
                s.ctm.point(1.0, 1.0, height)?,
            );
            let width = desc.get("Width").ok_or(BAD)?.int()?;
            let pixel_height = desc.get("Height").ok_or(BAD)?.int()?;
            let bytes = objects.object(resource)?.stream.ok_or(BAD)?;
            if width == 0 || pixel_height == 0 || bytes.is_empty() {
                return Err(BAD);
            }
            let shown = s.window.and_then(|w| w.intersect(bounds));
            if layer == Layer::Off || shown.is_none() {
                return Ok(());
            }
            charge(f, bytes.len(), 1, 1)?;
            let holes = ["ImageMask", "Mask", "SMask"]
                .iter()
                .any(|k| desc.get(k).is_some())
                || objects
                    .get(desc, "SMaskInData")?
                    .is_some_and(|kind| kind.int().ok() != Some(0));
            let brush = Brush {
                ink: None,
                ..s.effective(s.fill)
            };
            self.canvas.mark(
                shown,
                brush,
                !holes && !s.loose && s.ctm.upright() && layer == Layer::On,
            );
            self.canvas.page.atoms.push(Atom {
                clip: s.clip,
                bounds,
                paint: Paint::Image {
                    width,
                    height: pixel_height,
                    data: bytes.to_vec(),
                },
            });
        } else if desc.is("Subtype", "Form") {
            self.form(resource, s.clone(), layer, f)?;
        } else {
            return Err(Error::Unsupported("XObject"));
        }
        Ok(())
    }
    fn graphics_state(&self, key: &str, s: &mut State) -> Result<()> {
        let objects = self.objects;
        let Some(states) = objects.get(self.resources, "ExtGState")? else {
            return Ok(());
        };
        let Some(set) = objects.get(states, key)? else {
            return Ok(());
        };
        if set.get("Font").is_some() {
            return Err(Error::Unsupported("font in graphics state"));
        }
        if let Some(width) = set.get("LW") {
            s.pen = width.num()?;
        }
        if let Some(mode) = objects.get(set, "BM")? {
            s.blended = !matches!(mode, Value::Name(m) if m == "Normal" || m == "Compatible");
        }
        if let Some(mask) = objects.get(set, "SMask")? {
            s.masked = mask.name().ok() != Some("None");
        }
        for (key, brush) in [("ca", &mut s.fill), ("CA", &mut s.stroke)] {
            if let Some(alpha) = objects.get(set, key)? {
                let alpha = alpha.num()?;
                brush.alpha = if alpha <= 0.0 {
                    Alpha::Clear
                } else if alpha < 1.0 {
                    Alpha::Partial
                } else {
                    Alpha::Opaque
                };
            }
        }
        Ok(())
    }
    fn property(&self, args: &[Value]) -> Result<Layer> {
        let [tag, list] = args else {
            return Err(BAD);
        };
        if tag.name()? != "OC" {
            return Ok(Layer::On);
        }
        let named = match (list, self.objects.get(self.resources, "Properties")?) {
            (Value::Name(key), Some(properties)) => properties.get(key),
            _ => None,
        };
        named.map_or(Ok(Layer::Unknown), |group| {
            self.layers.state(self.objects, group)
        })
    }
    fn run(&mut self, bytes: &[u8], mut s: State, f: &mut Fuel) -> Result<()> {
        let mut p = Lexer(bytes);
        let mut stack = Vec::new();
        let mut args = Vec::new();
        let mut path = Outline::default();
        let mut text = false;
        let mut clip = false;
        let mut content = Vec::new();
        let h = self.canvas.page.height;
        loop {
            p.skip(f)?;
            if p.0.is_empty() {
                break;
            }
            let token = p.read(false, f)?;
            let Value::Word(op) = token else {
                args.push(token);
                continue;
            };
            if self.canvas.page.atoms.len() >= 200_000 {
                return Err(Error::Limit);
            }
            let arity = match op.as_str() {
                "q" | "Q" | "BT" | "ET" | "T*" | "h" | "W" | "W*" | "n" | "S" | "s" | "f" | "F"
                | "f*" | "B" | "B*" | "b" | "b*" | "EMC" | "BX" | "EX" => Some(0),
                "Tj" | "TJ" | "'" | "Do" | "Tr" | "TL" | "Ts" | "Tz" | "Tw" | "Tc" | "w" | "gs"
                | "g" | "G" | "J" | "j" | "M" | "i" | "ri" | "CS" | "cs" | "BMC" | "MP" => Some(1),
                "BDC" | "DP" | "d" => Some(2),
                "rg" | "RG" => Some(3),
                "k" | "K" => Some(4),
                _ => None,
            };
            if arity.is_some_and(|n| args.len() != n) {
                return Err(BAD);
            }
            let one = || args.first().ok_or(BAD);
            let layer = content.last().copied().unwrap_or(self.layer);
            match op.as_str() {
                "q" => {
                    if stack.len() >= 64 {
                        return Err(Error::Limit);
                    }
                    f.reserve(1024)?;
                    stack.push(s.clone())
                }
                "Q" => s = stack.pop().ok_or(BAD)?,
                "cm" => s.ctm = s.ctm.concat(Matrix::read(&args)?),
                "BT" if !text => {
                    text = true;
                    s.tm = Matrix::ID;
                    s.line = s.tm;
                }
                "ET" if text => text = false,
                "Tf" => {
                    let [name, size] = args.as_slice() else {
                        return Err(BAD);
                    };
                    s.font = name.name()?.into();
                    s.size = size.num()?;
                    if !self.fonts.contains_key(&s.font) {
                        f.reserve(768)?;
                        self.fonts.insert(
                            s.font.clone(),
                            Font::read(self.objects, self.resources, &s.font, f)?,
                        );
                    }
                }
                "Tm" => {
                    s.tm = Matrix::read(&args)?;
                    s.line = s.tm;
                }
                "Td" | "TD" => {
                    let [x, y] = numbers(&args)?;
                    if op == "TD" {
                        s.leading = -y
                    }
                    s.move_line(x, y)
                }
                "TL" => s.leading = one()?.num()?,
                "Ts" => s.rise = one()?.num()?,
                "Tz" => s.scale = one()?.num()? / 100.0,
                "Tw" => s.word = one()?.num()?,
                "Tc" => s.letter = one()?.num()?,
                "Tr" => s.mode = one()?.int()?,
                "T*" => s.move_line(0.0, -s.leading),
                "Tj" | "TJ" | "'" | "\"" if text => {
                    if op == "\"" {
                        let [word, letter, _] = args.as_slice() else {
                            return Err(BAD);
                        };
                        s.word = word.num()?;
                        s.letter = letter.num()?;
                    }
                    if op == "'" || op == "\"" {
                        s.move_line(0.0, -s.leading)
                    }
                    let font = self.fonts.get(&s.font).ok_or(BAD)?;
                    if op == "TJ" {
                        for v in one()?.array()? {
                            if let Value::Num(n) = v {
                                s.tm.shift(-n * s.size * s.scale / 1000.0, 0.0)
                            } else {
                                s.show(v.bytes()?, font, layer, self.canvas, f)?
                            }
                        }
                    } else {
                        let bytes = args.last().ok_or(BAD)?.bytes()?;
                        s.show(bytes, font, layer, self.canvas, f)?
                    }
                }
                "Do" => self.xobject(one()?.name()?, &s, layer, f)?,
                "v" | "y" | "c" => {
                    let mut a = path.pen.ok_or(BAD)?;
                    let mut bounds = rect(a, a);
                    if args.len() != if op == "c" { 6 } else { 4 } {
                        return Err(BAD);
                    }
                    for xy in args.as_chunks::<2>().0 {
                        a = s.ctm.point(xy[0].num()?, xy[1].num()?, h)?;
                        bounds = bounds.union(rect(a, a));
                    }
                    path.pen = Some(a);
                    path.curves.push(bounds);
                }
                "m" | "l" => {
                    let [x, y] = numbers(&args)?;
                    let here = s.ctm.point(x, y, h)?;
                    if op == "m" {
                        path.moves += 1;
                        path.start = Some(here);
                        path.pen = Some(here);
                    } else {
                        path.line(here)?;
                    }
                }
                "re" => {
                    let [x, y, w, d] = numbers(&args)?;
                    let a = s.ctm.point(x, y, h)?;
                    let b = s.ctm.point(x + w, y + d, h)?;
                    let r = rect(a, b);
                    path.rotated_box |= !s.ctm.upright();
                    path.boxes.push((r, w * d >= 0.0));
                    if r.h <= 2000 || r.w <= 2000 {
                        path.edges.push(r)
                    } else {
                        path.edges.extend([
                            rect(a, (b.0, a.1)),
                            rect((b.0, a.1), b),
                            rect(b, (a.0, b.1)),
                            rect((a.0, b.1), a),
                        ]);
                    }
                    path.pen = Some(a);
                    path.start = Some(a);
                }
                "h" => {
                    if let (Some(a), Some(b)) = (path.pen, path.start)
                        && a != b
                    {
                        path.line(b)?
                    }
                    path.pen = path.start;
                }
                "W" | "W*" => clip = true,
                "n" | "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                    charge(f, path.edges.len() + path.curves.len(), 640, 8)?;
                    if op != "n" && layer != Layer::Off {
                        if layer == Layer::On {
                            if !matches!(op.as_str(), "S" | "s") {
                                path.fill(op.ends_with('*'), &s, self.canvas);
                            }
                            if !matches!(op.as_str(), "f" | "F" | "f*") {
                                path.stroke(&s, self.canvas)?;
                            }
                        }
                        self.paint(&path, s.clip);
                    }
                    if clip {
                        let bounds = path.bounds().ok_or(BAD)?;
                        self.canvas.page.atoms.push(Atom {
                            clip: s.clip,
                            bounds,
                            paint: Paint::Clip,
                        });
                        s.clip = Some(self.canvas.page.atoms.len() - 1);
                        s.loose |= !path.upright_box(s.ctm);
                        s.narrow(bounds);
                        clip = false;
                    }
                    path = Outline::default();
                }
                "g" | "rg" | "k" | "G" | "RG" | "K" => {
                    let space = match args.len() {
                        1 => Space::Gray,
                        3 => Space::Rgb,
                        _ => Space::Cmyk,
                    };
                    let brush = if op.starts_with(char::is_lowercase) {
                        &mut s.fill
                    } else {
                        &mut s.stroke
                    };
                    brush.set(space, &args);
                }
                "cs" | "CS" => {
                    let space = Space::read(self.objects, self.resources, one()?.name()?)?;
                    let brush = if op == "cs" {
                        &mut s.fill
                    } else {
                        &mut s.stroke
                    };
                    brush.space = space;
                    brush.ink = space.initial();
                }
                "sc" | "scn" => s.fill.set(s.fill.space, &args),
                "SC" | "SCN" => s.stroke.set(s.stroke.space, &args),
                "gs" => self.graphics_state(one()?.name()?, &mut s)?,
                "w" => s.pen = one()?.num()?,
                "d" => s.dashed = !one()?.array()?.is_empty(),
                "BMC" => {
                    f.reserve(8)?;
                    content.push(layer)
                }
                "BDC" => {
                    f.reserve(8)?;
                    content.push(layer.max(self.property(&args)?))
                }
                "EMC" => {
                    content.pop();
                }
                "J" | "j" | "M" | "i" | "ri" | "MP" | "DP" | "BX" | "EX" => {}
                _ => return Err(Error::Unsupported("content operator")),
            }
            args.clear()
        }
        if text || !stack.is_empty() || !args.is_empty() || clip {
            return Err(BAD);
        }
        Ok(())
    }
    /// Keep the painted path as one shape, or as rules when it has no curve.
    fn paint(&mut self, path: &Outline, clip: Option<usize>) {
        if !path.curves.is_empty() {
            self.canvas
                .page
                .atoms
                .extend(path.bounds().map(|bounds| Atom {
                    clip,
                    bounds,
                    paint: Paint::Path,
                }));
            return;
        }
        self.canvas
            .page
            .atoms
            .extend(path.edges.iter().map(|&bounds| Atom {
                clip,
                bounds,
                paint: if bounds.w.min(bounds.h) > 2000 {
                    Paint::Path
                } else {
                    Paint::Rule
                },
            }))
    }
}

/// Page attributes that a node inherits from its parents.
#[derive(Clone, Copy, Default)]
struct Inherited<'a> {
    media: Option<&'a Value>,
    crop: Option<&'a Value>,
    resources: Option<&'a Value>,
    rotate: i32,
}
/// Place the page so that its rotated media box starts at the origin.
fn placement(rotate: i32, [x, y, r, b]: [f64; 4]) -> Result<(Matrix, f64, f64)> {
    let (w, h) = ((r - x).abs(), (b - y).abs());
    let turn = |a, b, c, d, x, y| Matrix { a, b, c, d, x, y };
    let (mut ctm, width, height) = match rotate {
        0 => (Matrix::ID, w, h),
        90 => (turn(0.0, -1.0, 1.0, 0.0, 0.0, w), h, w),
        180 => (turn(-1.0, 0.0, 0.0, -1.0, w, h), w, h),
        270 => (turn(0.0, 1.0, -1.0, 0.0, h, 0.0), h, w),
        _ => return Err(BAD),
    };
    ctm.shift(-x.min(r), -y.min(b));
    Ok((ctm, width, height))
}
struct Tree<'a, 'b> {
    objects: &'a Objects<'b>,
    layers: &'a Layers,
    /// The form asks each reader to draw its fields again.
    redrawn: bool,
    pages: Vec<Page>,
    seen: BTreeSet<(u32, u32)>,
    count: usize,
}
impl<'a> Tree<'a, '_> {
    fn walk(&mut self, id: &'a Value, above: Inherited<'a>, f: &mut Fuel) -> Result<()> {
        charge(f, 1, 768, 24)?;
        let Value::Ref(i, g) = id else {
            return Err(BAD);
        };
        if !self.seen.insert((*i, *g)) {
            return Err(BAD);
        }
        let o = self.objects;
        let node = o.resolve(id)?;
        let here = Inherited {
            media: o.get(node, "MediaBox")?.or(above.media),
            crop: o.get(node, "CropBox")?.or(above.crop),
            resources: o.get(node, "Resources")?.or(above.resources),
            rotate: node
                .get("Rotate")
                .map(Value::num)
                .transpose()?
                .map_or(above.rotate, |a| a as i32)
                .rem_euclid(360),
        };
        if node.is("Type", "Pages") {
            let before = self.pages.len();
            for child in o.get(node, "Kids")?.ok_or(BAD)?.array()? {
                nested(f, |f| self.walk(child, here, f))?;
            }
            if self.pages.len() - before != node.get("Count").ok_or(BAD)?.int()? as usize {
                return Err(BAD);
            }
            return Ok(());
        }
        if !node.is("Type", "Page") {
            return Err(BAD);
        }
        if self.pages.len() >= 5000 {
            return Err(Error::Limit);
        }
        let page = self.page(node, here, f)?;
        self.count = self
            .count
            .checked_add(page.atoms.len() + page.unpainted.len())
            .ok_or(Error::Limit)?;
        if self.count > 200_000 {
            return Err(Error::Limit);
        }
        self.pages.push(page);
        Ok(())
    }
    fn page(&self, node: &'a Value, from: Inherited<'a>, f: &mut Fuel) -> Result<Page> {
        let o = self.objects;
        let media = numbers(from.media.ok_or(BAD)?.array()?)?;
        let (ctm, width, height) = placement(from.rotate, media)?;
        let mut canvas = Canvas::new(pt(width)?, pt(height)?);
        let (width, height) = (canvas.page.width, canvas.page.height);
        if width <= 0 || height <= 0 {
            return Err(BAD);
        }
        let sheet = rect((0, 0), (width, height));
        let shown = match from.crop {
            Some(crop) => sheet.intersect(ctm.bounds(numbers(crop.array()?)?, height)),
            None => None,
        };
        let state = State::new(ctm, Some(shown.unwrap_or(sheet)));
        let mut interpreter = Interpreter {
            objects: o,
            layers: self.layers,
            layer: Layer::On,
            resources: from.resources.unwrap_or(node),
            canvas: &mut canvas,
            fonts: BTreeMap::new(),
        };
        if let Some(value) = node.get("Contents") {
            let mut bytes = Vec::new();
            let streams = match o.resolve(value)? {
                Value::Array(a) => a.as_slice(),
                _ => core::slice::from_ref(value),
            };
            for stream in streams {
                let part = o.stream(stream, f)?;
                charge(f, part.len() + 1, 2, 1)?;
                bytes.extend(part);
                bytes.push(b'\n');
            }
            interpreter.run(&bytes, state.clone(), f)?;
        }
        if let Some(list) = node.get("Annots") {
            interpreter.annotations(list, self.redrawn, &state, f)?;
        }
        canvas.finish(f)
    }
}

/// Decode a complete PDF. Unsupported paint and broken references fail closed.
///
/// `Page::atoms` holds what the page shows in the default view: the content
/// stream, then the normal appearance of each visible annotation and form
/// field. Text outside the page, under a clip, on a hidden layer, covered, or
/// in the color of its background goes to `Page::unpainted`.
pub fn extract_pdf(bytes: &[u8], f: &mut Fuel) -> Result<Pdf> {
    let (objects, root) = Objects::parse(bytes, f)?;
    let catalog = objects.resolve(&root)?;
    if !catalog.is("Type", "Catalog") {
        return Err(BAD);
    }
    let layers = Layers::read(&objects, catalog, f)?;
    let redrawn = match objects.get(catalog, "AcroForm")? {
        Some(form) => objects
            .get(form, "NeedAppearances")?
            .is_some_and(|v| matches!(v, Value::Word(word) if word == "true")),
        None => false,
    };
    let mut tree = Tree {
        layers: &layers,
        redrawn,
        objects: &objects,
        pages: Vec::new(),
        seen: BTreeSet::new(),
        count: 0,
    };
    tree.walk(catalog.get("Pages").ok_or(BAD)?, Inherited::default(), f)?;
    if tree.pages.is_empty() {
        return Err(BAD);
    }
    Ok(Pdf {
        digest: Sha256::digest(bytes),
        pages: tree.pages,
    })
}
