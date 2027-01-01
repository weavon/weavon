//! The visible widget annotations of a page (ISO 32000-1, 12.5 and 12.7).

use super::*;
use std::collections::HashSet;
use weavon_archive::gather::Gather as _;

use crate::reader::text::text_string;
use weavon_ast::SortCold as _;

/// The most annotations of a page that the reader looks at.
const MAX_ANNOTATIONS: usize = 10_000;
/// The flags that hide an annotation on the screen (ISO 32000-1, Table 165).
const HIDDEN: i64 = 1 << 1;
const NO_VIEW: i64 = 1 << 5;
/// The most `/Parent` steps from a widget to the field that holds `/V`, and
/// the most `/Kids` steps from the `/AcroForm` to a widget.
const MAX_FIELD_DEPTH: usize = 32;
/// The most fields and widgets that the reader takes from an `/AcroForm`.
const MAX_FORM_NODES: usize = 100_000;

impl Interpreter<'_, '_> {
    /// Draws the normal appearance of each visible widget, so the value of
    /// a filled form field is text of the page. A widget without an
    /// appearance shows the text value of its field at its `/Rect`.
    #[inline(never)]
    pub(super) fn run_widgets(&mut self, page: &Page, initial: &GraphicsState) -> Result<()> {
        let nodes = self.form_nodes()?;
        if nodes.is_empty() {
            return Ok(());
        }
        let annotations = self.document.lookup(&page.dict, "Annots")?;
        let annotations = annotations.as_array().unwrap_or_default();
        for annotation in annotations.iter().take(MAX_ANNOTATIONS) {
            if self.stopped {
                break;
            }
            // Only a widget of the form is read, so other annotations cost
            // nothing.
            if annotation
                .ref_id()
                .is_none_or(|id| nodes.binary_search(&id).is_err())
            {
                continue;
            }
            let Some(widget) = self.document.resolve(annotation)?.shared_dict().cloned() else {
                continue;
            };
            let flags = self.document.lookup(&widget, "F")?.as_i64().unwrap_or(0);
            if widget.get("Subtype").and_then(Object::as_name) != Some("Widget")
                || flags & (HIDDEN | NO_VIEW) != 0
            {
                continue;
            }
            let Some([x0, y0, x1, y1]) = self
                .document
                .rectangle(widget.get("Rect").unwrap_or(&Object::Null))?
            else {
                continue;
            };
            let rect = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
            let drawn = match self.appearance(&widget)? {
                Some((form, bbox)) => form_on_rect(bbox, rect).map(|cm| {
                    let mut xobjects = Dict::new();
                    xobjects.insert("W".to_owned(), form);
                    (say!("q {} cm /W Do Q", cm), ("XObject", xobjects))
                }),
                None => self.field_text(&widget)?.map(|(text, size)| {
                    let mut fonts = Dict::new();
                    fonts.insert("F".to_owned(), Object::Dict(Rc::new(unicode_font())));
                    (text_content(&text, size, rect), ("Font", fonts))
                }),
            };
            let Some((content, (kind, entries))) = drawn else {
                continue;
            };
            let mut resources = Dict::new();
            resources.insert(kind.to_owned(), Object::Dict(Rc::new(entries)));
            self.state = initial.clone();
            self.marked.clear();
            self.run(content.as_bytes(), &Rc::new(resources), 0)?;
        }
        Ok(())
    }

    /// The object numbers of the fields and widgets that the `/AcroForm`
    /// reaches through `/Fields` and `/Kids`, sorted. The document reads
    /// them once.
    #[inline(never)]
    fn form_nodes(&mut self) -> Result<Rc<[u32]>> {
        if let Some(nodes) = &self.cache.form_nodes {
            return Ok(Rc::clone(nodes));
        }
        let catalog = self.document.catalog()?;
        let form = self.document.lookup_dict(&catalog, "AcroForm")?;
        let fields = self.document.lookup(&form, "Fields")?;
        let mut stack: Vec<(Object, usize)> = fields
            .as_array()
            .unwrap_or_default()
            .iter()
            .map(|field| (field.clone(), 0))
            .collect();
        let mut nodes = HashSet::new();
        while let Some((field, depth)) = stack.pop() {
            let Some(id) = field.ref_id() else {
                continue;
            };
            if nodes.len() >= MAX_FORM_NODES || depth >= MAX_FIELD_DEPTH || !nodes.insert(id) {
                continue;
            }
            let Some(dict) = self.document.resolve(&field)?.shared_dict().cloned() else {
                continue;
            };
            let kids = self.document.lookup(&dict, "Kids")?;
            let room = MAX_FORM_NODES.saturating_sub(stack.len());
            let kids = kids.as_array().unwrap_or_default().iter().take(room);
            stack.extend(kids.map(|kid| (kid.clone(), depth + 1)));
        }
        let mut nodes: Vec<u32> = nodes.into_iter().gather();
        nodes.sort_cold();
        let nodes: Rc<[u32]> = nodes.into();
        self.cache.form_nodes = Some(Rc::clone(&nodes));
        Ok(nodes)
    }

    /// The normal appearance of a widget: the reference to its form XObject
    /// and the `/BBox` of the form under its `/Matrix`. A widget with
    /// appearance states takes the state of its `/AS`.
    #[inline(never)]
    fn appearance(&mut self, widget: &Dict) -> Result<Option<(Object, [f64; 4])>> {
        let appearances = self.document.lookup_dict(widget, "AP")?;
        let Some(normal) = appearances.get("N") else {
            return Ok(None);
        };
        let entry = match self.document.resolve(normal)? {
            Object::Stream(_) => normal.clone(),
            Object::Dict(states) => {
                let state = self.document.lookup(widget, "AS")?;
                match state.as_name().and_then(|state| states.get(state)) {
                    Some(entry) => entry.clone(),
                    None => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        let Object::Stream(form) = self.document.resolve(&entry)? else {
            return Ok(None);
        };
        let Some(bbox) = self
            .document
            .rectangle(form.dict.get("BBox").unwrap_or(&Object::Null))?
        else {
            return Ok(None);
        };
        let matrix = self
            .document
            .lookup(&form.dict, "Matrix")?
            .as_array()
            .and_then(matrix_of)
            .unwrap_or(IDENTITY);
        Ok(Some((entry, transformed_box(bbox, &matrix))))
    }

    /// The text value of the field of a widget and the font size of its
    /// `/DA`, from the widget or its nearest ancestor that sets them. Only
    /// a text field and a choice field show a text value.
    #[inline(never)]
    fn field_text(&mut self, widget: &Rc<Dict>) -> Result<Option<(String, f64)>> {
        let (mut kind, mut value, mut appearance) = (None, None, None);
        let mut node = Some(Rc::clone(widget));
        for _ in 0..MAX_FIELD_DEPTH {
            let Some(field) = node else {
                break;
            };
            let mut own = |key| -> Result<Option<Object>> {
                Ok(Some(self.document.lookup(&field, key)?).filter(|value| !value.is_null()))
            };
            kind = kind.or(own("FT")?);
            value = value.or(own("V")?);
            appearance = appearance.or(own("DA")?);
            node = self
                .document
                .lookup(&field, "Parent")?
                .shared_dict()
                .cloned();
        }
        if !matches!(kind.as_ref().and_then(Object::as_name), Some("Tx" | "Ch")) {
            return Ok(None);
        }
        let text = match value {
            Some(Object::Str(bytes)) => text_string(&bytes),
            Some(Object::Array(items)) => items
                .iter()
                .filter_map(Object::as_bytes)
                .map(text_string)
                .gather()
                .join("\n"),
            _ => return Ok(None),
        };
        let size = appearance
            .as_ref()
            .and_then(Object::as_bytes)
            .and_then(font_size);
        Ok((!text.trim().is_empty()).then(|| (text, size.unwrap_or(0.0))))
    }
}

/// The `cm` operands that put a form with the transformed `bbox` on the
/// `rect` of its widget (ISO 32000-1, 12.5.5).
#[inline(never)]
fn form_on_rect(bbox: [f64; 4], rect: [f64; 4]) -> Option<String> {
    let (width, height) = (bbox[2] - bbox[0], bbox[3] - bbox[1]);
    if width.abs() < 1e-9 || height.abs() < 1e-9 {
        return None;
    }
    let sx = (rect[2] - rect[0]) / width;
    let sy = (rect[3] - rect[1]) / height;
    let operands = [
        sx,
        0.0,
        0.0,
        sy,
        rect[0] - bbox[0] * sx,
        rect[1] - bbox[1] * sy,
    ];
    operands
        .iter()
        .all(|value| value.is_finite())
        .then(|| operands.map(|value| value.to_string()).join(" "))
}

/// The smallest box that holds `bbox` under `matrix`.
fn transformed_box([x0, y0, x1, y1]: [f64; 4], matrix: &Matrix) -> [f64; 4] {
    let corners = [(x0, y0), (x0, y1), (x1, y0), (x1, y1)].map(|(x, y)| {
        (
            matrix[0] * x + matrix[2] * y + matrix[4],
            matrix[1] * x + matrix[3] * y + matrix[5],
        )
    });
    corners.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[a, b, c, d], &(x, y)| [a.min(x), b.min(y), c.max(x), d.max(y)],
    )
}

/// The font size of a `/DA` string such as `/Helv 12 Tf 0 g`. Zero is
/// the automatic size.
fn font_size(appearance: &[u8]) -> Option<f64> {
    let text = std::str::from_utf8(appearance).ok()?;
    let words: Vec<&str> = text.split_whitespace().collect();
    let at = words.iter().position(|word| *word == "Tf")?;
    words.get(at.checked_sub(1)?)?.parse().ok()
}

/// A font whose codes are UTF-16 text, so a field value of any script
/// keeps its text.
fn unicode_font() -> Dict {
    let mut descendant = Dict::new();
    descendant.insert("Subtype".to_owned(), Object::Name("CIDFontType2".into()));
    let mut font = Dict::new();
    font.insert("Subtype".to_owned(), Object::Name("Type0".into()));
    font.insert("Encoding".to_owned(), Object::Name("UniGB-UTF16-H".into()));
    font.insert(
        "DescendantFonts".to_owned(),
        Object::Array(Rc::from([Object::Dict(Rc::new(descendant))])),
    );
    font
}

/// Content that shows each line of `text` in the `rect` of a widget, from
/// its top line down.
#[inline(never)]
fn text_content(text: &str, size: f64, [x0, y0, _, y1]: [f64; 4]) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let height = y1 - y0;
    let size = match size {
        size if size > 0.0 => size,
        _ => (height * 0.7).clamp(1.0, 12.0),
    };
    let leading = size * 1.15;
    let top = match lines.len() {
        1 => y0 + (height - size) / 2.0 + size * 0.2,
        _ => y1 - 2.0 - size,
    };
    let mut content = say!("BT /F {} Tf {} {} Td {} TL", size, x0 + 2.0, top, leading);
    for (index, line) in lines.iter().enumerate() {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        content.push_str(if index == 0 { " <" } else { " T* <" });
        for byte in line.encode_utf16().flat_map(u16::to_be_bytes) {
            content.push(char::from(HEX[usize::from(byte >> 4)]));
            content.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        content.push_str("> Tj");
    }
    content.push_str(" ET");
    content
}
