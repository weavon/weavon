use super::*;

/// Reads a length or a relative size: `12pt`, `1.5em`, `120%`.
pub(super) fn size(value: &str) -> Option<Size> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(number) = value
        .strip_suffix("rem")
        .or_else(|| value.strip_suffix("em"))
        .or_else(|| value.strip_suffix("ic"))
    {
        return number
            .trim()
            .parse()
            .ok()
            .filter(|f: &f64| f.is_finite() && *f >= 0.0)
            .map(Size::Relative);
    }
    if let Some(number) = value.strip_suffix('%') {
        return number
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite() && *f >= 0.0)
            .map(|f| Size::Relative(f / 100.0));
    }
    parse_points(&value)
        .filter(|points| *points >= 0.0)
        .map(Size::Points)
}

pub(super) fn line_height(value: &str) -> Option<f64> {
    match size(value) {
        Some(Size::Relative(factor)) => Some(factor),
        Some(Size::Points(_)) if value.trim().chars().all(|c| c.is_ascii_digit() || c == '.') => {
            value.trim().parse().ok()
        }
        _ => None,
    }
}

pub(super) fn is_mono(family: &str) -> bool {
    let family = family.to_ascii_lowercase();
    crate::cold_tables::text(crate::cold_tables::CSS_MONO_WORDS)
        .split(' ')
        .any(|word| family.contains(word))
}

/// A CSS generic family or a CSS-wide keyword in a `font-family` list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum GenericFamily {
    Serif,
    SansSerif,
    Monospace,
    Emoji,
    Math,
    /// A generic family that selects no face of the engine, or a CSS-wide
    /// keyword such as `inherit`.
    Other,
}

impl GenericFamily {
    /// Reads an unquoted name. Returns `None` for a family name.
    fn parse(name: &str) -> Option<Self> {
        Some(
            match crate::cold_tables::trimmed_word_index(
                crate::cold_tables::CSS_GENERIC_FAMILY,
                name,
            )? {
                0 | 1 => Self::Serif,
                2..=6 => Self::SansSerif,
                7..=9 => Self::Monospace,
                10 => Self::Emoji,
                11 => Self::Math,
                _ => Self::Other,
            },
        )
    }
}

/// One name of a `font-family` list. A quoted name is always a family name,
/// so `"serif"` names a family and `serif` the generic family.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum FamilyName {
    Literal(String),
    Generic(GenericFamily),
}

/// The longest `font-family` list the parser keeps, in names.
pub(super) const MAX_FONT_FAMILIES: usize = 16;

/// The longest `font-family` list the parser keeps, in bytes.
pub(super) const MAX_FONT_FAMILY_BYTES: usize = 512;

/// A parsed CSS `font-family` list.
///
/// The list keeps the names in CSS order, and a mono flag that selects the
/// bundled monospaced face. A value with no name is not a declaration.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct FontFamily {
    /// The names, in CSS order, without quotes or surrounding spaces.
    pub(crate) names: Vec<FamilyName>,
    /// `true` when the list asks for a monospaced face.
    pub(crate) mono: bool,
}

impl FontFamily {
    pub(crate) fn named(name: &str) -> Self {
        Self {
            names: vec![FamilyName::Literal(name.to_owned())],
            mono: false,
        }
    }

    /// Parses a `font-family` value. Returns `None` when the value holds no
    /// family name.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let mut names = Vec::new();
        let mut total = 0usize;
        let bytes = value.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() && names.len() < MAX_FONT_FAMILIES {
            while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let quoted = bytes[i] == b'"' || bytes[i] == b'\'';
            let name = if quoted {
                let (text, next) = parse_css_string(value, i)?;
                i = next;
                text
            } else {
                let start = i;
                while i < bytes.len() && bytes[i] != b',' {
                    i += 1;
                }
                str_range(value, start, i).trim().to_owned()
            };
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            total += name.len();
            if total > MAX_FONT_FAMILY_BYTES {
                break;
            }
            names.push(match GenericFamily::parse(name).filter(|_| !quoted) {
                Some(generic) => FamilyName::Generic(generic),
                None => FamilyName::Literal(name.to_owned()),
            });
        }
        if names.is_empty() {
            return None;
        }
        let mono = names.iter().any(|name| match name {
            FamilyName::Literal(name) => is_mono(name),
            FamilyName::Generic(generic) => *generic == GenericFamily::Monospace,
        });
        Some(FontFamily { names, mono })
    }

    /// The family names of the list, without the generic families.
    pub(crate) fn literals(&self) -> impl Iterator<Item = &str> {
        self.names.iter().filter_map(|name| match name {
            FamilyName::Literal(name) => Some(name.as_str()),
            FamilyName::Generic(_) => None,
        })
    }
}

/// The styles of a `style` attribute.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct InlineStyle {
    pub(crate) color: Option<Rgb>,
    pub(crate) background: Option<Rgb>,
    pub(crate) bold: Option<bool>,
    pub(crate) italic: Option<bool>,
    pub(crate) family: Option<FontFamily>,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    pub(crate) emphasis: Option<Option<EmphasisStyle>>,
    pub(crate) text_align: Option<Align>,
}

/// Parses a `style` attribute.
#[inline(never)]
pub(crate) fn inline_style(style: &str) -> InlineStyle {
    let mut out = InlineStyle::default();
    let mut pending_em_color: Option<Rgb> = None;
    let mut pending_em_pos: Option<EmphasisPosition> = None;
    for (name, value) in declarations(style) {
        let lower = value.to_ascii_lowercase();
        match CssProp::parse(&name) {
            Some(CssProp::TextAlign) => {
                if let Some(a) = Align::parse(&value) {
                    out.text_align = Some(a);
                }
            }
            Some(CssProp::Color) => {
                if let Some(color) = parse_color(&value) {
                    out.color = Some(color);
                }
            }
            Some(CssProp::Background) => {
                if let Some(color) = parse_background_shorthand(&value) {
                    out.background = color;
                }
            }
            Some(CssProp::BackgroundColor) => {
                if let Some(color) = parse_background_color(&value) {
                    out.background = color;
                }
            }
            Some(CssProp::FontWeight) => {
                out.bold = Some(
                    matches!(lower.as_str(), "bold" | "bolder")
                        || lower.parse::<u32>().is_ok_and(|weight| weight >= 600),
                );
            }
            Some(CssProp::FontStyle) => out.italic = Some(lower == "italic" || lower == "oblique"),
            Some(CssProp::FontFamily) => {
                out.family = FontFamily::parse(&value).or(out.family.take())
            }
            Some(CssProp::TextDecoration) => {
                out.underline |= lower.contains("underline");
                out.strike |= lower.contains("line-through");
            }
            Some(CssProp::TextEmphasis) => {
                apply_emphasis_shorthand(&mut out.emphasis, &value);
            }
            Some(CssProp::TextEmphasisStyle) => {
                apply_emphasis_style(&mut out.emphasis, &value);
            }
            Some(CssProp::TextEmphasisColor) => {
                if let Some(col) = parse_color(&value) {
                    pending_em_color = Some(col);
                    if let Some(Some(em)) = out.emphasis.as_mut() {
                        em.color = Some(col);
                    }
                }
            }
            Some(CssProp::TextEmphasisPosition) => {
                if let Some(pos) = parse_emphasis_position(&value) {
                    pending_em_pos = Some(pos);
                    if let Some(Some(em)) = out.emphasis.as_mut() {
                        em.position = pos;
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(Some(em)) = out.emphasis.as_mut() {
        if em.color.is_none() {
            em.color = pending_em_color;
        }
        if let Some(pos) = pending_em_pos {
            em.position = pos;
        }
    }
    out
}

#[inline(never)]
pub(super) fn apply_emphasis_style(slot: &mut Option<Option<EmphasisStyle>>, value: &str) {
    if let Some(parsed) = parse_emphasis_style(value) {
        match parsed {
            None => *slot = Some(None),
            Some((shape, fill)) => {
                let prev = slot.flatten();
                *slot = Some(Some(EmphasisStyle {
                    shape,
                    fill,
                    position: prev.map_or(EmphasisPosition::Over, |e| e.position),
                    color: prev.and_then(|e| e.color),
                }));
            }
        }
    }
}

#[inline(never)]
pub(super) fn apply_emphasis_shorthand(slot: &mut Option<Option<EmphasisStyle>>, value: &str) {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        *slot = Some(None);
        return;
    }
    if let Some(parsed) = parse_emphasis_style(trimmed) {
        match parsed {
            None => *slot = Some(None),
            Some((shape, fill)) => {
                let prev = slot.flatten();
                *slot = Some(Some(EmphasisStyle {
                    shape,
                    fill,
                    position: prev.map_or(EmphasisPosition::Over, |e| e.position),
                    color: prev.and_then(|e| e.color),
                }));
            }
        }
        return;
    }
    // Shorthand mixing style tokens and an optional color token (e.g. `filled dot #c00`).
    let mut style_tokens = Vec::new();
    let mut color = None;
    for tok in trimmed.split_whitespace() {
        if color.is_none()
            && parse_emphasis_style(tok).is_none()
            && let Some(col) = parse_color(tok)
        {
            color = Some(col);
            continue;
        }
        style_tokens.push(tok);
    }
    let joined = style_tokens.join(" ");
    if let Some(Some((shape, fill))) = parse_emphasis_style(&joined) {
        let prev = slot.flatten();
        *slot = Some(Some(EmphasisStyle {
            shape,
            fill,
            position: prev.map_or(EmphasisPosition::Over, |e| e.position),
            color: color.or_else(|| prev.and_then(|e| e.color)),
        }));
    } else if let Some(col) = color
        && let Some(Some(em)) = slot.as_mut()
    {
        em.color = Some(col);
    }
}
