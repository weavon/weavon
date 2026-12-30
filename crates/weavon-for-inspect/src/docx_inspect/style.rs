//! Styles, theme fonts and the properties that they give to text.

use crate::InspectError;
use std::collections::BTreeMap;

use super::xml::{Child, Namespace, Node};
use crate::role::TextRole;

/// The type size of Word when no style sets one, in half-points.
const DEFAULT_HALF_POINTS: u32 = 20;
const DEFAULT_TYPEFACE: &str = "Times New Roman";
const MAX_BASE_STYLES: usize = 64;

/// The group of characters that a font setting governs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Script {
    Ascii,
    HighAnsi,
    EastAsia,
    Complex,
}

impl Script {
    const ALL: [Self; 4] = [Self::Ascii, Self::HighAnsi, Self::EastAsia, Self::Complex];

    const fn attributes(self) -> (&'static str, &'static str) {
        match self {
            Self::Ascii => ("ascii", "asciiTheme"),
            Self::HighAnsi => ("hAnsi", "hAnsiTheme"),
            Self::EastAsia => ("eastAsia", "eastAsiaTheme"),
            Self::Complex => ("cs", "cstheme"),
        }
    }

    pub(super) fn of(c: char) -> Self {
        match u32::from(c) {
            0..0x80 => Self::Ascii,
            0x590..0x900 | 0xfb1d..0xfe00 | 0xfe70..0xff00 => Self::Complex,
            0x1100..0x1200
            | 0x2e80..0xa4d0
            | 0xac00..0xd7b0
            | 0xf900..0xfb00
            | 0xfe30..0xfe50
            | 0xff00..0xfff0
            | 0x20000..0x40000 => Self::EastAsia,
            _ => Self::HighAnsi,
        }
    }
}

/// The latin, East Asian and complex-script typefaces of the theme.
#[derive(Debug, Default)]
pub(super) struct Theme {
    major: [Option<String>; 3],
    minor: [Option<String>; 3],
}

impl Theme {
    pub(super) fn read(root: &Node<'_>) -> Self {
        let mut theme = Self::default();
        root.walk(&mut |node| {
            let fonts = match (node.namespace, node.name) {
                (Namespace::Drawing, "majorFont") => &mut theme.major,
                (Namespace::Drawing, "minorFont") => &mut theme.minor,
                _ => return,
            };
            for font in node.nodes() {
                let [latin, east_asia, complex] = &mut *fonts;
                let slot = match font.name {
                    "latin" => latin,
                    "ea" => east_asia,
                    "cs" => complex,
                    _ => continue,
                };
                *slot = font
                    .attribute(Namespace::None, "typeface")
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned);
            }
        });
        theme
    }

    /// The typeface of a theme name such as `minorHAnsi`.
    fn typeface(&self, name: &str) -> Option<&str> {
        let (fonts, script) = match name.strip_prefix("major") {
            Some(script) => (&self.major, script),
            None => (&self.minor, name.strip_prefix("minor")?),
        };
        let [latin, east_asia, complex] = fonts;
        match script {
            "EastAsia" => east_asia,
            "Bidi" => complex,
            _ => latin,
        }
        .as_deref()
    }
}

/// Formatting that a style or a run can turn on or off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Toggles {
    bold: Option<bool>,
    italic: Option<bool>,
    small_caps: Option<bool>,
    all_caps: Option<bool>,
    hidden: Option<bool>,
}

impl Toggles {
    fn combine(self, other: Self, rule: fn(Option<bool>, Option<bool>) -> Option<bool>) -> Self {
        Self {
            bold: rule(self.bold, other.bold),
            italic: rule(self.italic, other.italic),
            small_caps: rule(self.small_caps, other.small_caps),
            all_caps: rule(self.all_caps, other.all_caps),
            hidden: rule(self.hidden, other.hidden),
        }
    }
}

/// The properties of a run. An empty field takes the value of the level below.
#[derive(Debug, Clone, Default)]
pub(super) struct RunProperties {
    fonts: [Option<String>; 4],
    half_points: Option<u32>,
    toggles: Toggles,
    underline: Option<bool>,
    color: Option<String>,
    language: Option<String>,
}

impl RunProperties {
    pub(super) fn read(node: Option<&Node<'_>>, theme: &Theme) -> Self {
        let mut run = Self::default();
        for property in node.into_iter().flat_map(Node::nodes) {
            let value = property.get("val");
            match property.word() {
                "rFonts" => {
                    for (slot, script) in run.fonts.iter_mut().zip(Script::ALL) {
                        *slot = typeface(property, script, theme).map(str::to_owned);
                    }
                }
                "sz" => run.half_points = value.and_then(half_points),
                "b" => run.toggles.bold = Some(is_on(property)),
                "i" => run.toggles.italic = Some(is_on(property)),
                "smallCaps" => run.toggles.small_caps = Some(is_on(property)),
                "caps" => run.toggles.all_caps = Some(is_on(property)),
                "vanish" => run.toggles.hidden = Some(is_on(property)),
                "u" => run.underline = Some(value != Some("none")),
                "color" => run.color = value.map(str::to_ascii_lowercase),
                "lang" => run.language = value.map(str::to_owned),
                _ => {}
            }
        }
        run
    }

    /// These properties on top of `base`.
    fn over(self, base: &Self) -> Self {
        let mut fonts = self.fonts;
        for (font, below) in fonts.iter_mut().zip(&base.fonts) {
            if font.is_none() {
                font.clone_from(below);
            }
        }
        Self {
            fonts,
            half_points: self.half_points.or(base.half_points),
            toggles: self.toggles.combine(base.toggles, Option::or),
            underline: self.underline.or(base.underline),
            color: self.color.or_else(|| base.color.clone()),
            language: self.language.or_else(|| base.language.clone()),
        }
    }

    pub(super) fn typeface(&self, script: Script) -> &str {
        self.fonts
            .iter()
            .zip(Script::ALL)
            .find(|(_, found)| *found == script)
            .and_then(|(font, _)| font.as_deref())
            .unwrap_or(DEFAULT_TYPEFACE)
    }

    pub(super) fn half_points(&self) -> u32 {
        self.half_points.unwrap_or(DEFAULT_HALF_POINTS)
    }

    pub(super) fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }

    pub(super) fn is_hidden(&self) -> bool {
        self.toggles.hidden == Some(true)
    }

    pub(super) fn look(&self) -> TextLook {
        TextLook {
            is_bold: self.toggles.bold == Some(true),
            is_italic: self.toggles.italic == Some(true),
            is_underlined: self.underline == Some(true),
            is_small_caps: self.toggles.small_caps == Some(true),
            is_all_caps: self.toggles.all_caps == Some(true),
        }
    }

    /// `black`, `white` or six hexadecimal digits.
    pub(super) fn color(&self) -> String {
        match self.color.as_deref() {
            None | Some("auto" | "000000") => "black".to_owned(),
            Some("ffffff") => "white".to_owned(),
            Some(other) => other.to_owned(),
        }
    }
}

/// The look of text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TextLook {
    /// Bold.
    pub is_bold: bool,
    /// Italic.
    pub is_italic: bool,
    /// Underlined.
    pub is_underlined: bool,
    /// Small capitals.
    pub is_small_caps: bool,
    /// All capitals by formatting. Text that has capital letters does not count.
    pub is_all_caps: bool,
}

impl TextLook {
    /// The names of the styles in the facts. Plain roman text has none.
    pub(crate) fn names(self) -> Vec<&'static str> {
        [
            (self.is_bold, "bold"),
            (self.is_italic, "italic"),
            (self.is_underlined, "underline"),
            (self.is_small_caps, "small_caps"),
            (self.is_all_caps, "all_caps"),
        ]
        .into_iter()
        .filter_map(|(is_on, name)| is_on.then_some(name))
        .collect()
    }
}

/// The distance between the lines of a paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LineSpacing {
    /// A multiple of the line height of the font, in 240ths. Single spacing is 240.
    Multiple(u32),
    /// Exactly this distance, in twentieths of a point.
    Exact(u32),
    /// This distance or more, in twentieths of a point.
    AtLeast(u32),
}

/// The properties of a paragraph.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ParagraphProperties {
    line: Option<LineSpacing>,
    /// The outline level, from 0. Body text has 9.
    outline: Option<u8>,
}

impl ParagraphProperties {
    pub(super) fn read(node: Option<&Node<'_>>) -> Self {
        let mut paragraph = Self::default();
        for property in node.into_iter().flat_map(Node::nodes) {
            match property.word() {
                "spacing" => {
                    let line = property.get("line").and_then(twips);
                    let line = line.map(|line| line.abs().round() as u32);
                    paragraph.line = line.map(|line| match property.get("lineRule") {
                        Some("exact") => LineSpacing::Exact(line),
                        Some("atLeast") => LineSpacing::AtLeast(line),
                        _ => LineSpacing::Multiple(line),
                    });
                }
                "outlineLvl" => {
                    paragraph.outline = property.get("val").and_then(|level| level.parse().ok());
                }
                _ => {}
            }
        }
        paragraph
    }

    fn over(self, base: Self) -> Self {
        Self {
            line: self.line.or(base.line),
            outline: self.outline.or(base.outline),
        }
    }

    pub(super) fn line(&self) -> LineSpacing {
        self.line.unwrap_or(LineSpacing::Multiple(240))
    }

    /// The heading level from 1, or `None` for body text.
    pub(super) fn heading_level(&self) -> Option<u8> {
        self.outline
            .filter(|level| *level < 9)
            .map(|level| level + 1)
    }
}

#[derive(Debug, Default)]
pub(super) struct Style {
    name: String,
    base: Option<String>,
    run: RunProperties,
    paragraph: ParagraphProperties,
}

/// A style with the properties of the styles below it.
#[derive(Debug, Clone, Default)]
pub(super) struct Resolved {
    pub(super) role: Option<TextRole>,
    run: RunProperties,
    pub(super) paragraph: ParagraphProperties,
}

/// A typeface that a style names for Latin text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleTypeface {
    /// The identifier of the style.
    pub style: String,
    /// The role of the text that takes the style.
    pub role: TextRole,
    /// The typeface.
    pub typeface: String,
}

#[derive(Debug, Default)]
pub(super) struct Styles {
    styles: Vec<(String, Style)>,
    default_run: RunProperties,
    default_paragraph: ParagraphProperties,
    default_style: Option<String>,
    pub(super) typefaces: Vec<StyleTypeface>,
}

impl Styles {
    fn get_style(&self, id: &str) -> Option<&Style> {
        self.styles
            .iter()
            .rev()
            .find(|(k, _)| k == id)
            .map(|(_, s)| s)
    }

    pub(super) fn read(root: &Node<'_>, theme: &Theme, depth: usize) -> Result<Self, InspectError> {
        let mut styles = Self::default();
        if let Some(defaults) = root.child("docDefaults") {
            let inner = |outer: &str, inner: &str| defaults.child(outer)?.child(inner);
            let run = inner("rPrDefault", "rPr");
            styles.default_run = RunProperties::read(run, theme);
            styles.default_paragraph = ParagraphProperties::read(inner("pPrDefault", "pPr"));
        }
        let mut typefaces = Vec::new();
        for node in root.nodes().filter(|node| node.word() == "style") {
            let id = node.get("styleId").unwrap_or_default();
            let text = |name: &str| node.child(name).and_then(|child| child.get("val"));
            let is_default = node.get("default").is_some_and(|value| !is_off(value));
            if is_default && node.get("type") == Some("paragraph") {
                styles.default_style = Some(id.to_owned());
            }
            let style = Style {
                name: text("name").unwrap_or(id).to_ascii_lowercase(),
                base: text("basedOn").map(str::to_owned),
                run: RunProperties::read(node.child("rPr"), theme),
                paragraph: ParagraphProperties::read(node.child("pPr")),
            };
            let is_table = node.get("type") == Some("table");
            if let Some(fonts) = node.child("rPr").and_then(|run| run.child("rFonts")) {
                let ascii = typeface(fonts, Script::Ascii, theme);
                let high = typeface(fonts, Script::HighAnsi, theme);
                if let Some(name) = ascii {
                    typefaces.push((id, is_table, name.to_owned()));
                }
                if let Some(name) = high
                    && Some(name) != ascii
                {
                    typefaces.push((id, is_table, name.to_owned()));
                }
            }
            if let Some((_, slot)) = styles.styles.iter_mut().find(|(k, _)| k == id) {
                *slot = style;
            } else {
                styles.styles.push((id.to_owned(), style));
            }
        }
        for (id, _) in &styles.styles {
            let mut seen: Vec<&str> = Vec::new();
            let mut next = Some(id.as_str());
            while let Some(cur) = next {
                let Some(style) = styles.get_style(cur) else {
                    break;
                };
                if seen.contains(&cur) {
                    return Err(InspectError::Damaged("a style refers to itself"));
                }
                seen.push(cur);
                if seen.len() > depth.min(MAX_BASE_STYLES) {
                    return Err(InspectError::OverLimit("the depth of the style hierarchy"));
                }
                next = style.base.as_deref();
            }
        }
        styles.typefaces = typefaces
            .into_iter()
            .map(|(id, is_table, typeface)| StyleTypeface {
                style: id.to_owned(),
                role: match styles.resolve(Some(id)).role {
                    None if is_table => TextRole::Table,
                    role => role.unwrap_or(TextRole::Body),
                },
                typeface,
            })
            .collect();
        Ok(styles)
    }

    /// The paragraph style `id`, or the default paragraph style.
    pub(super) fn paragraph(&self, id: Option<&str>) -> Resolved {
        self.resolve(id.or(self.default_style.as_deref()))
    }

    pub(super) fn resolve(&self, id: Option<&str>) -> Resolved {
        let mut resolved = Resolved::default();
        let mut next = id;
        while let Some(style) = next.and_then(|id| self.get_style(id)) {
            resolved.run = resolved.run.over(&style.run);
            resolved.paragraph = resolved.paragraph.over(style.paragraph);
            resolved.role = resolved.role.or_else(|| role(&style.name));
            next = style.base.as_deref();
        }
        resolved
    }

    /// The properties of a run, from its table style, its paragraph style, its character style
    /// and its own properties.
    pub(super) fn run(
        &self,
        table: Option<&Resolved>,
        paragraph: &Resolved,
        character: Option<&str>,
        own: RunProperties,
    ) -> RunProperties {
        let none = Resolved::default();
        let table = table.unwrap_or(&none);
        let character = self.resolve(character);
        // Two styles that both turn on bold give plain text, by the rule for toggles of the
        // Office format.
        let either = |a: Option<bool>, b: Option<bool>| match (a, b) {
            (Some(a), Some(b)) => Some(a != b),
            (a, b) => a.or(b),
        };
        let toggles = table
            .run
            .toggles
            .combine(paragraph.run.toggles, either)
            .combine(character.run.toggles, either);
        let mut styled = character
            .run
            .over(&paragraph.run)
            .over(&table.run)
            .over(&self.default_run);
        styled.toggles = toggles.combine(self.default_run.toggles, Option::or);
        own.over(&styled)
    }

    pub(super) fn paragraph_properties(
        &self,
        table: Option<&Resolved>,
        style: &Resolved,
        own: ParagraphProperties,
    ) -> ParagraphProperties {
        let table = table.map(|table| table.paragraph).unwrap_or_default();
        own.over(style.paragraph)
            .over(table)
            .over(self.default_paragraph)
    }
}

fn typeface<'n>(fonts: &'n Node<'_>, script: Script, theme: &'n Theme) -> Option<&'n str> {
    let (plain, themed) = script.attributes();
    fonts
        .get(themed)
        .and_then(|name| theme.typeface(name))
        .or_else(|| fonts.get(plain))
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// The role of a built-in Word style. Word keeps the English name in each language.
fn role(name: &str) -> Option<TextRole> {
    Some(match name {
        "title" => TextRole::Title,
        "abstract" => TextRole::Abstract,
        "caption" | "table caption" | "image caption" => TextRole::Caption,
        "quote" | "intense quote" | "block text" | "block quote" => TextRole::BlockQuote,
        "footnote text" => TextRole::Footnote,
        "endnote text" => TextRole::Endnote,
        "bibliography" => TextRole::Reference,
        _ if name
            .strip_prefix("heading")
            .is_some_and(|level| matches!(level.trim().parse::<u8>(), Ok(1..=9))) =>
        {
            TextRole::Heading
        }
        _ => return None,
    })
}

pub(super) fn is_on(property: &Node<'_>) -> bool {
    !property.get("val").is_some_and(is_off)
}

fn is_off(value: &str) -> bool {
    matches!(value, "0" | "false" | "off")
}

/// A length in twentieths of a point. The strict edition can write a unit, for example `1in`.
pub(super) fn twips(text: &str) -> Option<f64> {
    measure(text, 1.0)
}

fn half_points(text: &str) -> Option<u32> {
    let value = measure(text, 10.0)? / 10.0;
    (1.0..=f64::from(u32::MAX))
        .contains(&value.round())
        .then_some(value.round() as u32)
}

/// Twips, where a number with no unit has `plain` twips.
fn measure(text: &str, plain: f64) -> Option<f64> {
    let text = text.trim();
    let split = text
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let scale = match unit {
        "" => plain,
        "pt" => 20.0,
        "in" => 1440.0,
        "cm" => 1440.0 / 2.54,
        "mm" => 144.0 / 2.54,
        "pc" | "pi" => 240.0,
        _ => return None,
    };
    let number: f64 = number.parse().ok()?;
    let scaled = number * scale;
    scaled.is_finite().then_some(scaled)
}

/// Whether a typeface of the font table has one width, serifs and an embedded file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TypefaceClass {
    /// Whether each character has the same width.
    pub is_monospaced: Option<bool>,
    /// Whether the letters have serifs.
    pub is_serif: Option<bool>,
    /// Whether the DOCX file has the font.
    pub is_embedded: bool,
}

pub(super) fn font_table(root: &Node<'_>) -> BTreeMap<String, TypefaceClass> {
    let fonts = root.nodes().filter(|node| node.word() == "font");
    let mut out = BTreeMap::new();
    for font in fonts {
        let Some(name) = font.get("name").map(str::trim).filter(|n| !n.is_empty()) else {
            continue;
        };
        let value = |key: &str| font.child(key).and_then(|child| child.get("val"));
        let class = TypefaceClass {
            is_monospaced: match value("pitch") {
                Some("fixed") => Some(true),
                Some("variable") => Some(false),
                _ => None,
            },
            is_serif: match value("family") {
                Some("roman") => Some(true),
                Some("swiss") => Some(false),
                _ => None,
            },
            is_embedded: font.children.iter().any(
                |child| matches!(child, Child::Node(node) if node.word().starts_with("embed")),
            ),
        };
        out.insert(name.to_owned(), class);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_can_have_a_unit() {
        assert_eq!(twips("1440"), Some(1440.0));
        assert_eq!(twips("-720"), Some(-720.0));
        assert_eq!(twips("8.5in"), Some(12240.0));
        assert_eq!(twips("wide"), None);
        assert_eq!(half_points("23"), Some(23));
        assert_eq!(half_points("11.5pt"), Some(23));
    }

    #[test]
    fn a_character_has_a_script() {
        let scripts: Vec<_> = "aé中ש".chars().map(Script::of).collect();
        let expected = [
            Script::Ascii,
            Script::HighAnsi,
            Script::EastAsia,
            Script::Complex,
        ];
        assert_eq!(scripts, expected);
    }
}
