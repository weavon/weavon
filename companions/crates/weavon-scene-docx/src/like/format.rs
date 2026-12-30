//! Reads property elements. This is the inverse of `xml_emit::format`.

use crate::model::{
    Align, Baseline, Border, CellProps, Highlight, Insets, LineSpacing, LineStyle, Outline,
    ParaBorders, ParaProps, RunProps, Space, Strike, TabKind, TabLeader, TabStop, TableBorders,
    TableProps, Underline, UnderlineKind, VerticalAlign,
};
use crate::units::{Color, EighthPoints, HalfPoints, HeadingLevel, Rgb, SignedTwips, Twips};
use crate::xml_read::{Element, Node, Ns};

/// The fonts of a theme, which a run names by their use.
#[derive(Debug, Default)]
pub(super) struct ThemeFonts {
    major: [Option<String>; 3],
    minor: [Option<String>; 3],
}

impl ThemeFonts {
    /// Reads the fonts of `theme`. `languages` is `w:themeFontLang` of the settings.
    /// It selects the fonts that most themes name for each script only.
    pub(super) fn read(theme: &Node<'_>, languages: Option<&Element<'_>>) -> Self {
        let script = |name| languages.and_then(|element| script_of(element.w(name)?));
        let slots = [
            ("latin", None),
            ("ea", script("eastAsia")),
            ("cs", script("bidi")),
        ];
        let fonts = |name| {
            let group = theme.find(Ns::Drawing, name);
            slots.map(|(slot, script)| {
                let group = group?;
                let face = |node: &Node<'_>| {
                    let name = node.element.get(Ns::None, "typeface")?.trim();
                    (!name.is_empty()).then(|| name.to_owned())
                };
                let by_script = || {
                    let mut fonts = group.children.iter();
                    let font = fonts.find(|node| {
                        node.element.is(Ns::Drawing, "font")
                            && node.element.get(Ns::None, "script") == script
                    });
                    face(font?)
                };
                let named = group.child_in(Ns::Drawing, slot).and_then(face);
                named.or_else(|| script.and_then(|_| by_script()))
            })
        };
        Self {
            major: fonts("majorFont"),
            minor: fonts("minorFont"),
        }
    }

    /// The font of a value such as `minorHAnsi`.
    fn get(&self, key: &str) -> Option<String> {
        let (fonts, script) = match key.strip_prefix("major") {
            Some(script) => (&self.major, script),
            None => (&self.minor, key.strip_prefix("minor")?),
        };
        let at = match script {
            "HAnsi" | "Ascii" => 0,
            "EastAsia" => 1,
            "Bidi" => 2,
            _ => return None,
        };
        fonts.get(at)?.clone()
    }
}

/// The script that a theme uses for a language such as `ja-JP`.
fn script_of(language: &str) -> Option<&'static str> {
    let language = language.trim().to_ascii_lowercase();
    let (main, rest) = language.split_once('-').unwrap_or((&language, ""));
    Some(match main {
        "ja" => "Jpan",
        "ko" => "Hang",
        "zh" if ["tw", "hk", "mo"].contains(&rest) || rest.starts_with("hant") => "Hant",
        "zh" => "Hans",
        "ar" | "fa" | "ur" => "Arab",
        "he" => "Hebr",
        "th" => "Thai",
        "hi" => "Deva",
        _ => return None,
    })
}

/// A length in twips. Strict files write some lengths with a unit.
pub(super) fn twips(value: &str) -> Option<i32> {
    let value = value.trim();
    let split = value
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(value.len());
    let (number, unit) = value.split_at_checked(split)?;
    let number: f64 = number.trim().parse().ok()?;
    let factor = match unit {
        "" => 1.0,
        "pt" => 20.0,
        "in" => 1440.0,
        "cm" => 1440.0 / 2.54,
        "mm" => 1440.0 / 25.4,
        "pc" | "pi" => 240.0,
        _ => return None,
    };
    let twips = (number * factor).round();
    twips.is_finite().then_some(twips as i32)
}

pub(super) fn length(value: Option<&str>) -> Option<Twips> {
    let twips = twips(value?)?;
    Some(Twips::new(u32::try_from(twips).unwrap_or(0)))
}

pub(super) fn signed(value: Option<&str>) -> Option<SignedTwips> {
    Some(SignedTwips::new(twips(value?)?))
}

pub(super) fn number<T: std::str::FromStr>(value: Option<&str>) -> Option<T> {
    value?.trim().parse().ok()
}

fn half_points(value: Option<&str>) -> Option<HalfPoints> {
    let value = value?;
    let count = match twips(value)? {
        // A length with a unit is in twips now, and a half point is 10 twips.
        length if value.ends_with(|c: char| c.is_ascii_alphabetic()) => length / 10,
        count => count,
    };
    Some(HalfPoints::new(u16::try_from(count).ok()?))
}

fn is_true(value: &str) -> bool {
    !matches!(value.trim(), "0" | "false" | "off")
}

/// The value of an on or off property.
pub(super) fn toggle(node: &Node<'_>, name: &str) -> Option<bool> {
    let property = node.child(name)?;
    Some(property.w("val").is_none_or(is_true))
}

pub(super) fn flag(element: &Element<'_>, name: &str) -> Option<bool> {
    element.w(name).map(is_true)
}

fn fill(node: &Node<'_>) -> Option<Color> {
    let shading = node.child("shd")?;
    // The fill does not show under a solid pattern in the pattern colour.
    let name = if shading.w("val") == Some("solid") {
        "color"
    } else {
        "fill"
    };
    Color::parse(shading.w(name)?)
}

/// Reads `w:pPr`, without the style, the list and the section.
pub(super) fn paragraph(node: &Node<'_>) -> ParaProps {
    let mut props = ParaProps {
        keep_next: toggle(node, "keepNext"),
        keep_lines: toggle(node, "keepLines"),
        page_break_before: toggle(node, "pageBreakBefore"),
        widow_control: toggle(node, "widowControl"),
        borders: node.child("pBdr").map(para_borders),
        shading: fill(node),
        tabs: node.child("tabs").map(tabs),
        right_to_left: toggle(node, "bidi"),
        contextual_spacing: toggle(node, "contextualSpacing"),
        align: node.value("jc").and_then(align),
        outline: number::<u8>(node.value("outlineLvl")).map(|level| match level {
            0..=8 => Outline::Heading(HeadingLevel::new(level + 1)),
            _ => Outline::BodyText,
        }),
        ..ParaProps::default()
    };
    if let Some(spacing) = node.child("spacing") {
        let spacing = &spacing.element;
        let space = |[twips, lines, auto]: [&str; 3]| {
            if flag(spacing, auto) == Some(true) {
                return Some(Space::Auto);
            }
            match length(spacing.w(lines)) {
                Some(count) if count > Twips::MIN => Some(Space::Lines(count)),
                _ => length(spacing.w(twips)).map(Space::Twips),
            }
        };
        props.space_before = space(["before", "beforeLines", "beforeAutospacing"]);
        props.space_after = space(["after", "afterLines", "afterAutospacing"]);
        props.line = length(spacing.w("line")).map(|line| match spacing.w("lineRule") {
            Some("exact") => LineSpacing::Exact(line),
            Some("atLeast") => LineSpacing::AtLeast(line),
            _ => LineSpacing::Multiple(line),
        });
    }
    if let Some(indent) = node.child("ind") {
        let indent = &indent.element;
        props.indent_start = signed(indent.w("start").or(indent.w("left")));
        props.indent_end = signed(indent.w("end").or(indent.w("right")));
        let hanging = signed(indent.w("hanging")).filter(|hanging| hanging.get() != 0);
        props.indent_first = match hanging {
            Some(hanging) => Some(SignedTwips::new(-hanging.get())),
            None => signed(indent.w("firstLine").or(indent.w("hanging"))),
        };
    }
    props
}

pub(super) fn align(name: &str) -> Option<Align> {
    Some(match name {
        "left" | "start" => Align::Start,
        "center" => Align::Center,
        "right" | "end" => Align::End,
        "both" => Align::Justify,
        "distribute" => Align::Distribute,
        _ => return None,
    })
}

fn tabs(node: &Node<'_>) -> Vec<TabStop> {
    let stops = node.children.iter().filter_map(|stop| {
        let kind = match stop.w("val")? {
            "center" => TabKind::Center,
            "right" | "end" => TabKind::End,
            "decimal" => TabKind::Decimal,
            "bar" => TabKind::Bar,
            "clear" => TabKind::Clear,
            _ => TabKind::Start,
        };
        let leader = match stop.w("leader") {
            Some("dot") => TabLeader::Dot,
            Some("hyphen") => TabLeader::Hyphen,
            Some("underscore" | "heavy") => TabLeader::Underscore,
            Some("middleDot") => TabLeader::MiddleDot,
            _ => TabLeader::None,
        };
        Some(TabStop {
            position: signed(stop.w("pos"))?,
            kind,
            leader,
        })
    });
    stops.collect()
}

fn border(node: &Node<'_>, names: &[&str]) -> Option<Border> {
    let side = names.iter().find_map(|name| node.child(name))?;
    let style = match side.w("val")? {
        "nil" | "none" => return Some(Border::None),
        "thick" => LineStyle::Thick,
        "double" => LineStyle::Double,
        "triple" => LineStyle::Triple,
        "dotted" => LineStyle::Dotted,
        "dashed" | "dashSmallGap" => LineStyle::Dashed,
        "dotDash" => LineStyle::DotDash,
        "dotDotDash" => LineStyle::DotDotDash,
        "wave" | "doubleWave" => LineStyle::Wave,
        "inset" => LineStyle::Inset,
        "outset" => LineStyle::Outset,
        _ => LineStyle::Single,
    };
    Some(Border::Line {
        style,
        width: EighthPoints::new(number(side.w("sz")).unwrap_or(4)),
        space: number(side.w("space")).unwrap_or(0).min(31),
        color: side.w("color").and_then(Color::parse).unwrap_or_default(),
    })
}

fn para_borders(node: &Node<'_>) -> ParaBorders {
    let side = |names: &[&str]| border(node, names).filter(|side| *side != Border::None);
    ParaBorders {
        top: side(&["top"]),
        left: side(&["left", "start"]),
        bottom: side(&["bottom"]),
        right: side(&["right", "end"]),
        between: side(&["between"]),
    }
}

/// Reads `w:rPr`, without the style. The second value is `false` when a font of
/// the theme has no name.
pub(super) fn run(node: &Node<'_>, theme: &ThemeFonts) -> (RunProps, bool) {
    let fonts = node.child("rFonts");
    let mut is_complete = true;
    let mut font = |theme_name: &str, name: &str| {
        let fonts = &fonts?.element;
        if let Some(key) = fonts.w(theme_name) {
            let found = theme.get(key);
            // Most themes name no East Asian and no complex font.
            is_complete &= found.is_some() || !key.ends_with("HAnsi");
            if found.is_some() {
                return found;
            }
        }
        fonts
            .w(name)
            .filter(|name| !name.trim().is_empty())
            .map(str::to_owned)
    };
    let mut props = RunProps {
        font: font("asciiTheme", "ascii"),
        font_high_ansi: font("hAnsiTheme", "hAnsi"),
        font_east_asia: font("eastAsiaTheme", "eastAsia"),
        font_complex: font("cstheme", "cs"),
        bold: toggle(node, "b"),
        italic: toggle(node, "i"),
        caps: toggle(node, "caps"),
        small_caps: toggle(node, "smallCaps"),
        hidden: toggle(node, "vanish"),
        color: node.value("color").and_then(Color::parse),
        letter_spacing: signed(node.value("spacing")),
        kerning: half_points(node.value("kern")).filter(|size| *size > HalfPoints::MIN),
        size: half_points(node.value("sz")),
        size_complex: half_points(node.value("szCs")),
        highlight: node.value("highlight").and_then(Highlight::from_name),
        shading: fill(node),
        right_to_left: toggle(node, "rtl"),
        ..RunProps::default()
    };
    props.strike = match (toggle(node, "strike"), toggle(node, "dstrike")) {
        (_, Some(true)) => Some(Strike::Double),
        (Some(true), _) => Some(Strike::Single),
        (None, None) => None,
        _ => Some(Strike::None),
    };
    props.underline = node.child("u").map(|line| Underline {
        kind: line
            .w("val")
            .and_then(UnderlineKind::from_name)
            .unwrap_or(UnderlineKind::Single),
        color: line.w("color").and_then(Color::parse).unwrap_or_default(),
    });
    props.baseline = node.value("vertAlign").map(|name| match name {
        "superscript" => Baseline::Superscript,
        "subscript" => Baseline::Subscript,
        _ => Baseline::Normal,
    });
    if let Some(language) = node.child("lang") {
        let get = |name| language.w(name).map(str::to_owned);
        props.language = get("val");
        props.language_east_asia = get("eastAsia");
        props.language_complex = get("bidi");
    }
    (props, is_complete)
}

/// Reads `w:tblPr`, without the style.
pub(super) fn table(node: &Node<'_>) -> TableProps {
    TableProps {
        align: node.value("jc").and_then(align),
        indent: node
            .child("tblInd")
            .filter(|indent| indent.w("type").is_none_or(|kind| kind == "dxa"))
            .and_then(|indent| signed(indent.w("w"))),
        borders: node
            .child("tblBorders")
            .map(table_borders)
            .unwrap_or_default(),
        cell_margins: node.child("tblCellMar").map(insets),
    }
}

fn table_borders(node: &Node<'_>) -> TableBorders {
    TableBorders {
        top: border(node, &["top"]),
        left: border(node, &["left", "start"]),
        bottom: border(node, &["bottom"]),
        right: border(node, &["right", "end"]),
        inside_h: border(node, &["insideH"]),
        inside_v: border(node, &["insideV"]),
    }
}

fn insets(node: &Node<'_>) -> Insets {
    let side = |names: &[&str]| {
        let side = names.iter().find_map(|name| node.child(name));
        side.and_then(|side| length(side.w("w")))
            .unwrap_or_default()
    };
    Insets {
        top: side(&["top"]),
        left: side(&["left", "start"]),
        bottom: side(&["bottom"]),
        right: side(&["right", "end"]),
    }
}

/// Reads `w:tcPr`, without the width and the spans.
pub(super) fn cell(node: &Node<'_>) -> CellProps {
    CellProps {
        borders: node
            .child("tcBorders")
            .map(table_borders)
            .unwrap_or_default(),
        shading: fill(node),
        margins: node.child("tcMar").map(insets),
        vertical_align: node.value("vAlign").and_then(vertical),
    }
}

pub(super) fn vertical(name: &str) -> Option<VerticalAlign> {
    match name {
        "top" => Some(VerticalAlign::Top),
        "center" => Some(VerticalAlign::Center),
        "bottom" => Some(VerticalAlign::Bottom),
        _ => None,
    }
}

/// Black and the automatic colour look the same in text.
pub(super) fn is_plain(color: Option<Color>) -> bool {
    matches!(color, None | Some(Color::Auto | Color::Rgb(Rgb(0, 0, 0))))
}
