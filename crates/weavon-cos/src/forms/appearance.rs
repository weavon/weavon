use crate::content::{self, Item};
use crate::error::{Fault, Result, skip_damage};
use crate::font::{Font, StandardFont};
use crate::forms::{FieldTree, TerminalField};
use crate::gather::{Gather as _, one};
use crate::geometry::{Bounds, Matrix, number};
use crate::object::{Dict, Name, ObjRef, Object, PdfString};
use crate::overlay::{Overlay, Stream};
use crate::pdfx::StandardClaims;
use crate::serialize::write_object;
use crate::stamp_font::EmbeddedFont;

pub(crate) enum Shown {
    /// One line, or the lines of a multiline field.
    Text { text: String, multiline: bool },
    /// One character in each of `cells` equal cells (ISO 32000-1, Table
    /// 228, the `Comb` flag).
    Comb { text: String, cells: usize },
    /// The options of a list box from `top`, with the selected ones
    /// marked.
    List {
        options: Vec<String>,
        selected: Vec<usize>,
        top: usize,
    },
}

impl Shown {
    /// The texts that the appearance encodes, with no line break.
    fn texts(&self) -> Vec<&str> {
        match self {
            Shown::Text { text, .. } | Shown::Comb { text, .. } => text.split('\n').collect(),
            Shown::List { options, .. } => options.iter().map(String::as_str).collect(),
        }
    }
}

/// The font for a value that the font of a field cannot show. It goes
/// into the file once, at its first use.
pub(crate) struct Fallback<'f> {
    font: Option<&'f EmbeddedFont>,
    embedded: Option<ObjRef>,
    needs_embedded_fonts: bool,
}

impl<'f> Fallback<'f> {
    pub(crate) fn new(overlay: &Overlay<'_, '_>, font: Option<&'f EmbeddedFont>) -> Result<Self> {
        // PDF/A and PDF/UA need each font of the text in the file.
        let claims = StandardClaims::of(overlay.doc())?;
        Ok(Fallback {
            font,
            embedded: None,
            needs_embedded_fonts: font.is_some() && claims != StandardClaims::default(),
        })
    }

    fn embed(&mut self, overlay: &mut Overlay<'_, '_>, font: &EmbeddedFont) -> Result<ObjRef> {
        match self.embedded {
            Some(r) => Ok(r),
            None => {
                let r = font.embed(overlay)?;
                self.embedded = Some(r);
                Ok(r)
            }
        }
    }
}

const DEFAULT_SIZE: f64 = 12.0;
const MIN_SIZE: f64 = 4.0;
const LEADING: f64 = 1.15;
const HIGHLIGHT: &[u8] = b"0.6 0.75 0.85 rg\n";

struct Style {
    name: Name,
    resource: Object,
    font: Font,
    size: f64,
    color: Vec<Item>,
}

impl Style {
    /// Returns the codes of `text`, which [`style`] checked.
    fn encode(&self, text: &str) -> Vec<u8> {
        self.font.encode(text).unwrap_or_default()
    }
}

/// Returns the style of the `/DA` of a field, in a font that encodes each
/// character of `shown`. The font is the font of the `/DA`, else Helvetica
/// in WinAnsiEncoding, else the font of `fallback`. In a file that needs
/// embedded fonts, the font of `fallback` comes before a font whose glyphs
/// are not all in the file.
#[inline(never)]
fn style(
    overlay: &mut Overlay<'_, '_>,
    tree: &FieldTree,
    field: &TerminalField,
    shown: &Shown,
    fallback: &mut Fallback<'_>,
) -> Result<Style> {
    let da = tree.default_appearance(field);
    let items = skip_damage(content::parse(&da, overlay.limits()))?.unwrap_or_default();
    let mut name = Name::from("Helv");
    let mut size = 0.0;
    let mut color = Vec::new();
    for item in items {
        let Item::Op { operands, operator } = &item else {
            continue;
        };
        match operator.as_slice() {
            b"Tf" => {
                if let [Object::Name(font), value] = operands.as_slice() {
                    name = font.clone();
                    size = value
                        .as_number()
                        .filter(|size| size.is_finite() && *size >= 0.0)
                        .unwrap_or(0.0);
                }
            }
            b"g" | b"rg" | b"k" if operands.iter().all(|value| value.as_number().is_some()) => {
                color = one(item);
            }
            _ => {}
        }
    }
    let fonts = match overlay.dict(tree.form.get(b"DR"))? {
        Some(resources) => overlay.dict(resources.get(b"Font"))?.unwrap_or_default(),
        None => Default::default(),
    };
    let found = fonts.get(name.as_bytes()).cloned();
    let font_dict = overlay.dict(found.as_ref())?;
    let texts = shown.texts();
    let fits = |font: &Font| texts.iter().all(|text| font.encode(text).is_some());
    let mut named = None;
    let mut is_embedded = texts.iter().all(|text| text.is_empty());
    if let (Some(resource), Some(dict)) = (found, font_dict)
        && !dict.has_name(b"Subtype", b"Type0")
    {
        let font = Font::load(overlay, &dict)?;
        if fits(&font) {
            is_embedded |= has_whole_program(overlay, &dict)?;
            named = Some((resource, font));
        }
    }
    let named = named.or_else(|| {
        let font = Font::standard(StandardFont::Helvetica);
        fits(&font).then(|| (Object::Dict(StandardFont::Helvetica.dict()), font))
    });
    let given = fallback
        .font
        .map(|font| (font, font.metrics()))
        .filter(|(_, metrics)| fits(metrics));
    let (resource, font) = match (named, given) {
        (Some(named), None) => named,
        (Some(named), Some(_)) if is_embedded || !fallback.needs_embedded_fonts => named,
        (_, Some((given, metrics))) => (Object::Ref(fallback.embed(overlay, given)?), metrics),
        (None, None) => {
            return Err(Fault::invalid(cold!(
                "no font of the form has a glyph for each character of the value"
            )));
        }
    };
    Ok(Style {
        name,
        resource,
        font,
        size,
        color,
    })
}

/// Returns `true` when the file holds each glyph of the simple font `dict`.
/// The name of a subset starts with a tag of six capital letters and `+`
/// (ISO 32000-1, 9.6.4).
fn has_whole_program(overlay: &Overlay<'_, '_>, dict: &Dict) -> Result<bool> {
    let descriptor = overlay
        .dict(dict.get(b"FontDescriptor"))?
        .unwrap_or_default();
    let is_subset = dict.get_name(b"BaseFont").is_some_and(|name| {
        matches!(name.as_bytes().split_at_checked(6), Some((tag, [b'+', ..]))
            if tag.iter().all(u8::is_ascii_uppercase))
    });
    Ok(!is_subset
        && [&b"FontFile"[..], b"FontFile2", b"FontFile3"]
            .iter()
            .any(|key| descriptor.get(key).is_some()))
}

#[inline(never)]
pub(crate) fn text_appearance(
    overlay: &mut Overlay<'_, '_>,
    tree: &FieldTree,
    field: &TerminalField,
    widget: &Dict,
    shown: &Shown,
    fallback: &mut Fallback<'_>,
) -> Result<Stream> {
    let style = style(overlay, tree, field, shown, fallback)?;
    let rect = overlay
        .array(widget.get(b"Rect"))?
        .and_then(|rect| Bounds::from_objects(&rect))
        .unwrap_or(Bounds::new(0.0, 0.0, 0.0, 0.0));
    let characteristics = overlay.dict(widget.get(b"MK"))?.unwrap_or_default();
    let turn = characteristics
        .get_int(b"R")
        .map_or(0, |turn| turn.rem_euclid(360));
    let (width, height) = match turn {
        90 | 270 => (rect.height(), rect.width()),
        _ => (rect.width(), rect.height()),
    };
    let border = overlay
        .dict(widget.get(b"BS"))?
        .and_then(|style| style.get(b"W").and_then(Object::as_number))
        .filter(|width| width.is_finite() && *width >= 0.0)
        .unwrap_or(1.0);
    let quadding = field.inherited.get_int(b"Q").unwrap_or(0);
    let mut out = Vec::new();
    if let Some(fill) = color_op(&characteristics, b"BG", false) {
        out.extend_from_slice(&fill);
        out.extend_from_slice(&rect_op(Bounds::new(0.0, 0.0, width, height), b"f"));
    }
    let stroke = color_op(&characteristics, b"BC", true);
    if let Some(stroke) = &stroke {
        let half = border / 2.0;
        out.extend_from_slice(stroke);
        out.extend_from_slice(&content::op_bytes(b"w", &[number(border)]));
        out.extend_from_slice(&rect_op(
            Bounds::new(half, half, width - half, height - half),
            b"S",
        ));
    }
    let pad = if stroke.is_some() { border + 1.0 } else { 2.0 };
    let inner = Bounds::new(pad, pad, (width - pad).max(pad), (height - pad).max(pad));
    out.extend_from_slice(b"/Tx BMC\nq\n");
    out.extend_from_slice(&rect_op(inner, b"W"));
    out.extend_from_slice(b"n\n");
    let line_height = |size: f64| size * (style.font.ascent - style.font.descent) / 1000.0;
    let size = match shown {
        _ if style.size > 0.0 => style.size,
        Shown::Text {
            text,
            multiline: false,
        } => {
            let by_height = inner.height() / line_height(1.0);
            let text_width = style.font.text_width(&style.encode(text)) / 1000.0;
            let by_width = if text_width > 0.0 {
                inner.width() / text_width
            } else {
                f64::INFINITY
            };
            by_height.min(by_width).clamp(MIN_SIZE, DEFAULT_SIZE)
        }
        _ => DEFAULT_SIZE
            .min(inner.height() / line_height(1.0))
            .max(MIN_SIZE),
    };
    let baseline_from_top = size * style.font.ascent / 1000.0;
    let leading = size * LEADING;
    let mut lines: Vec<(f64, f64, Vec<u8>)> = Vec::new();
    let place = |text_width: f64| match quadding {
        1 => inner.x0 + (inner.width() - text_width) / 2.0,
        2 => inner.x1 - text_width,
        _ => inner.x0,
    };
    match shown {
        Shown::Text {
            text,
            multiline: false,
        } => {
            let bytes = style.encode(text);
            let text_width = style.font.text_width(&bytes) * size / 1000.0;
            let y = inner.y0 + (inner.height() - line_height(size)) / 2.0
                - size * style.font.descent / 1000.0;
            lines.push((place(text_width), y, bytes));
        }
        Shown::Text {
            text,
            multiline: true,
        } => {
            let mut y = inner.y1 - baseline_from_top;
            for line in wrap(&style, text, size, inner.width()) {
                let text_width = style.font.text_width(&line) * size / 1000.0;
                lines.push((place(text_width), y, line));
                y -= leading;
            }
        }
        Shown::Comb { text, cells } => {
            let cell = width / (*cells).max(1) as f64;
            let y = inner.y0 + (inner.height() - line_height(size)) / 2.0
                - size * style.font.descent / 1000.0;
            for (index, c) in text.chars().take(*cells).enumerate() {
                let bytes = style.encode(&c.to_string());
                let char_width = style.font.text_width(&bytes) * size / 1000.0;
                lines.push((index as f64 * cell + (cell - char_width) / 2.0, y, bytes));
            }
        }
        Shown::List {
            options,
            selected,
            top,
        } => {
            let mut y = inner.y1;
            for (index, option) in options.iter().enumerate().skip(*top) {
                if selected.contains(&index) {
                    out.extend_from_slice(HIGHLIGHT);
                    out.extend_from_slice(&rect_op(
                        Bounds::new(inner.x0, y - leading, inner.x1, y),
                        b"f",
                    ));
                }
                let baseline = y - (leading - line_height(size)) / 2.0 - baseline_from_top;
                lines.push((inner.x0, baseline, style.encode(option)));
                y -= leading;
            }
        }
    }
    lines.retain(|(_, _, bytes)| !bytes.is_empty());
    let mut resources = Dict::new();
    if !lines.is_empty() {
        out.extend_from_slice(b"BT\n");
        out.extend_from_slice(&content::op_bytes(
            b"Tf",
            &[Object::Name(style.name.clone()), number(size)],
        ));
        content::write(&style.color, &mut out);
        let mut at = (0.0, 0.0);
        for (x, y, bytes) in lines {
            out.extend_from_slice(&content::op_bytes(
                b"Td",
                &[number(x - at.0), number(y - at.1)],
            ));
            at = (x, y);
            write_object(&Object::String(PdfString::literal(bytes)), &mut out);
            out.extend_from_slice(b" Tj\n");
        }
        out.extend_from_slice(b"ET\n");
        let mut fonts = Dict::new();
        fonts.insert(style.name, style.resource);
        resources.set("Font", Object::Dict(fonts));
    }
    out.extend_from_slice(b"Q\nEMC\n");
    let matrix = match turn {
        90 => Some(Matrix::rotate(90.0)),
        180 => Some(Matrix::rotate(180.0)),
        270 => Some(Matrix::rotate(270.0)),
        _ => None,
    };
    Ok(Stream::owned(
        form_dict(Bounds::new(0.0, 0.0, width, height), matrix, resources),
        out,
    ))
}

pub(crate) fn form_dict(bbox: Bounds, matrix: Option<Matrix>, resources: Dict) -> Dict {
    let mut dict = Dict::new();
    dict.insert_name("Type", "XObject");
    dict.insert_name("Subtype", "Form");
    dict.set("BBox", Object::Array(bbox.to_objects()));
    if let Some(matrix) = matrix {
        dict.set("Matrix", Object::Array(matrix.to_objects()));
    }
    dict.set("Resources", Object::Dict(resources));
    dict
}

/// Returns the on appearance and the off appearance of a check box. The
/// check mark is a line, so it needs no font.
#[inline(never)]
pub(crate) fn check_appearances(rect: Bounds) -> (Stream, Stream) {
    let size = rect.height().min(rect.width()) * 0.6;
    let left = (rect.width() - size) / 2.0;
    let bottom = (rect.height() - size) / 2.0;
    let point = |x: f64, y: f64| [number(left + x * size), number(bottom + y * size)];
    let mut on = b"q\n0 G\n1 J\n1 j\n".to_vec();
    on.extend_from_slice(&content::op_bytes(b"w", &[number(size * 0.15)]));
    on.extend_from_slice(&content::op_bytes(b"m", &point(0.0, 0.5)));
    on.extend_from_slice(&content::op_bytes(b"l", &point(0.35, 0.1)));
    on.extend_from_slice(&content::op_bytes(b"l", &point(1.0, 0.95)));
    on.extend_from_slice(b"S\nQ\n");
    let form = || {
        form_dict(
            Bounds::new(0.0, 0.0, rect.width(), rect.height()),
            None,
            Dict::new(),
        )
    };
    (Stream::owned(form(), on), Stream::owned(form(), Vec::new()))
}

fn rect_op(bounds: Bounds, paint: &[u8]) -> Vec<u8> {
    let mut out = content::op_bytes(
        b"re",
        &[
            number(bounds.x0),
            number(bounds.y0),
            number(bounds.width()),
            number(bounds.height()),
        ],
    );
    out.extend_from_slice(paint);
    out.push(b'\n');
    out
}

/// Returns the color operator of an `/MK` color array of 1, 3 or 4
/// components (ISO 32000-1, Table 189).
fn color_op(characteristics: &Dict, key: &[u8], stroke: bool) -> Option<Vec<u8>> {
    let values = characteristics.get(key)?.as_array()?;
    let numbers: Vec<Object> = values
        .iter()
        .map(|value| {
            value
                .as_number()
                .filter(|value| value.is_finite())
                .map(number)
        })
        .gather_all()?;
    let operator: &[u8] = match (numbers.len(), stroke) {
        (1, false) => b"g",
        (1, true) => b"G",
        (3, false) => b"rg",
        (3, true) => b"RG",
        (4, false) => b"k",
        (4, true) => b"K",
        _ => return None,
    };
    Some(content::op_bytes(operator, &numbers))
}

#[inline(never)]
fn wrap(style: &Style, text: &str, size: f64, width: f64) -> Vec<Vec<u8>> {
    let fits = |bytes: &[u8]| style.font.text_width(bytes) * size / 1000.0 <= width;
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line: Vec<u8> = Vec::new();
        for word in paragraph.split(' ') {
            let word = style.encode(word);
            let mut candidate = line.clone();
            if !candidate.is_empty() {
                candidate.extend(style.encode(" "));
            }
            candidate.extend_from_slice(&word);
            if fits(&candidate) || line.is_empty() && fits(&word) {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            for glyph in style.font.glyphs(&word) {
                let code = &word[glyph.bytes];
                line.extend_from_slice(code);
                if !fits(&line) && line.len() > code.len() {
                    line.truncate(line.len() - code.len());
                    lines.push(std::mem::replace(&mut line, code.to_vec()));
                }
            }
        }
        lines.push(line);
    }
    lines
}
