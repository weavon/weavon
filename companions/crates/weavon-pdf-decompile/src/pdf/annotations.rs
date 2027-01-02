//! Paint annotations and form fields through their normal appearance.

use super::*;

const HIDDEN: u32 = 1 << 1;
const NO_VIEW: u32 = 1 << 5;

/// A field inherits its value from the fields above it.
fn inherited<'a>(
    objects: &'a Objects<'_>,
    field: &'a Value,
    key: &str,
) -> Result<Option<&'a Value>> {
    let mut node = field;
    for _ in 0..32 {
        if let Some(value) = objects.get(node, key)? {
            return Ok(Some(value));
        }
        let Some(parent) = objects.get(node, "Parent")? else {
            return Ok(None);
        };
        node = parent;
    }
    Err(Error::Limit)
}
/// Whether a field without an appearance has nothing to show.
fn blank_field(objects: &Objects<'_>, field: &Value) -> Result<bool> {
    const PUSH_BUTTON: u32 = 1 << 16;
    const COMBO: u32 = 1 << 17;
    let kind = inherited(objects, field, "FT")?.and_then(|k| k.name().ok());
    if kind == Some("Sig") {
        return Ok(true);
    }
    let flags = inherited(objects, field, "Ff")?.map_or(Ok(0), Value::int)?;
    let label = match kind {
        Some("Btn") if flags & PUSH_BUTTON != 0 => match objects.get(field, "MK")? {
            Some(look) => objects.get(look, "CA")?,
            None => None,
        },
        Some("Ch") if flags & COMBO == 0 => inherited(objects, field, "Opt")?,
        _ => None,
    };
    if label.is_some() {
        return Ok(false);
    }
    Ok(match inherited(objects, field, "V")? {
        None => true,
        Some(Value::Bytes(text)) => text.is_empty() || text == b"\xfe\xff",
        Some(Value::Name(state)) => state == "Off",
        Some(Value::Array(items)) => items.is_empty(),
        Some(_) => false,
    })
}

enum Appearance<'a> {
    Form(&'a Value),
    /// The current state of a button draws nothing.
    Blank,
    Missing,
}

impl Interpreter<'_, '_> {
    /// Paint every annotation that a reader sees on this page.
    pub fn annotations(
        &mut self,
        list: &Value,
        redrawn: bool,
        page: &State,
        f: &mut Fuel,
    ) -> Result<()> {
        for item in self.objects.resolve(list)?.array()? {
            charge(f, 1, 64, 64)?;
            self.annotation(item, redrawn, page, f)?;
        }
        Ok(())
    }
    fn annotation(
        &mut self,
        item: &Value,
        redrawn: bool,
        page: &State,
        f: &mut Fuel,
    ) -> Result<()> {
        let objects = self.objects;
        let note = objects.resolve(item)?;
        let flags = objects.get(note, "F")?.map_or(Ok(0.0), Value::num)? as i64 as u32;
        let widget = note.is("Subtype", "Widget");
        if flags & (HIDDEN | NO_VIEW) != 0 || note.is("Subtype", "Popup") {
            return Ok(());
        }
        let mut layer = match note.get("OC") {
            Some(group) => self.layers.state(objects, group)?,
            None => Layer::On,
        };
        if layer == Layer::Off {
            return Ok(());
        }
        let form = match self.appearance(note)? {
            Appearance::Form(form) => form,
            Appearance::Blank => return Ok(()),
            Appearance::Missing if widget => {
                return if blank_field(objects, note)? {
                    Ok(())
                } else {
                    Err(Error::Unsupported("form field without appearance"))
                };
            }
            Appearance::Missing if note.is("Subtype", "Link") => return Ok(()),
            Appearance::Missing => {
                return Err(Error::Unsupported("annotation without appearance"));
            }
        };
        if widget && redrawn {
            layer = layer.max(Layer::Unknown);
        }
        let desc = objects.resolve(form)?;
        let area = objects.get(note, "Rect")?.ok_or(BAD)?.array()?;
        let [x, y, r, b] = numbers(area)?;
        let (left, low) = (x.min(r), y.min(b));
        let (width, height) = ((r - x).abs(), (b - y).abs());
        let matrix = match objects.get(desc, "Matrix")? {
            Some(m) => Matrix::read(m.array()?)?,
            None => Matrix::ID,
        };
        let [x0, y0, x1, y1] = numbers(objects.get(desc, "BBox")?.ok_or(BAD)?.array()?)?;
        let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| {
            (
                matrix.a * x + matrix.c * y + matrix.x,
                matrix.b * x + matrix.d * y + matrix.y,
            )
        });
        let span = |pick: fn(&(f64, f64)) -> f64| {
            let values = corners.iter().map(pick);
            let low = values.clone().fold(f64::INFINITY, f64::min);
            (low, values.fold(f64::NEG_INFINITY, f64::max) - low)
        };
        let ((box_x, box_w), (box_y, box_h)) = (span(|p| p.0), span(|p| p.1));
        if box_w <= 0.0 || box_h <= 0.0 || width <= 0.0 || height <= 0.0 {
            return Ok(());
        }
        let (sx, sy) = (width / box_w, height / box_h);
        let mut state = page.clone();
        state.ctm = state.ctm.concat(Matrix {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            x: left - box_x * sx,
            y: low - box_y * sy,
        });
        self.form(form, state, layer, f)
    }
    fn appearance<'v>(&self, note: &'v Value) -> Result<Appearance<'v>>
    where
        Self: 'v,
    {
        let objects = self.objects;
        let Some(normal) = objects.get(note, "AP")?.and_then(|ap| ap.get("N")) else {
            return Ok(Appearance::Missing);
        };
        if objects.object(normal).is_ok_and(|o| o.stream.is_some()) {
            return Ok(Appearance::Form(normal));
        }
        let state = objects.get(note, "AS")?.map(Value::name).transpose()?;
        Ok(
            match (objects.resolve(normal)?.get(state.unwrap_or("Off")), state) {
                (Some(form), _) => Appearance::Form(form),
                (None, None | Some("Off")) => Appearance::Blank,
                (None, Some(_)) => Appearance::Missing,
            },
        )
    }
}
