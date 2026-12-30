//! ODF style table: paragraph styles, text styles, and list styles.

use std::collections::HashMap;
use weavon_archive::gather::Put as _;

use weavon_archive::xml::XmlElement;
use weavon_ast::{ListNumberDelim, ListNumberStyle, SortCold as _};
use weavon_core::Context;

use crate::CrateResult as Result;
use crate::ns::{FO, OFFICE, PRESENTATION, STYLE, TEXT, is_el};

/// Vertical script position from `style:text-position`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VerticalPos {
    /// Normal baseline.
    Normal,
    /// Superscript.
    Super,
    /// Subscript.
    Sub,
}

/// Text formatting properties parsed from `<style:text-properties>`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TextProps {
    /// Bold (`fo:font-weight="bold"` or numeric >= 600).
    pub bold: bool,
    /// Italic (`fo:font-style="italic"` or `"oblique"`).
    pub italic: bool,
    /// Underline (`style:text-underline-style != "none"`).
    pub underline: bool,
    /// Strikeout (`style:text-line-through-style != "none"`).
    pub strikeout: bool,
    /// Superscript or subscript (`style:text-position`).
    pub vertical: Option<VerticalPos>,
}

/// One `<style:style>` definition.
#[derive(Debug, Clone, Default)]
struct StyleDef {
    /// Parent style name (`style:parent-style-name`).
    parent: Option<String>,
    custom_name: Option<String>,
    /// Direct text properties declared on this style.
    text: TextProps,
    latin_language: Option<String>,
    is_hidden_page: bool,
    inherited: Inherited,
}

#[derive(Debug, Clone, Copy, Default)]
struct Inherited {
    preformatted: bool,
    blockquote: Option<bool>,
    writing_mode: Option<WritingMode>,
    language_style: Option<usize>,
    named_style: Option<usize>,
}

impl Inherited {
    fn or(self, parent: Self) -> Self {
        Self {
            preformatted: self.preformatted || parent.preformatted,
            blockquote: self.blockquote.or(parent.blockquote),
            writing_mode: self.writing_mode.or(parent.writing_mode),
            language_style: self.language_style.or(parent.language_style),
            named_style: self.named_style.or(parent.named_style),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum WritingMode {
    Ltr,
    Rtl,
    Other,
}

/// One level of a `<text:list-style>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ListLevelKind {
    /// Bullet list (`<text:list-level-style-bullet>` or image).
    Bullet,
    /// Numbered list (`<text:list-level-style-number>`).
    Number {
        /// Starting value (`text:start-value`, default 1).
        start: i64,
        /// Numbering style (`style:num-format`).
        style: ListNumberStyle,
        /// Delimiter derived from `style:num-prefix` and `style:num-suffix`.
        delim: ListNumberDelim,
    },
}

/// The levels of a `<text:list-style>`, in the order of their 1-based
/// `text:level`.
type ListStyle = Vec<(usize, ListLevelKind)>;

/// Collected named and automatic styles for an ODF document.
#[derive(Debug, Clone, Default)]
pub(super) struct StyleTable {
    styles: Vec<StyleDef>,
    positions: HashMap<String, usize>,
    /// List styles keyed by `style:name`.
    list_styles: HashMap<String, ListStyle>,
}

/// Left margin threshold in millimeters for BlockQuote detection (oracle-verified: 5.5 mm).
const BLOCKQUOTE_MARGIN_MM: f64 = 5.5;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ParagraphFlags {
    pub preformatted: bool,
    pub blockquote: bool,
    pub direction: Option<&'static str>,
}

impl StyleTable {
    #[inline(never)]
    pub(super) fn from_roots<'a>(
        roots: impl IntoIterator<Item = &'a XmlElement>,
        context: &Context,
    ) -> Result<Self> {
        let mut table = Self::default();
        for root in roots {
            for child in root.elements() {
                if is_el(child, OFFICE, "styles") {
                    table.load_style_container(child, false);
                } else if is_el(child, OFFICE, "automatic-styles") {
                    table.load_style_container(child, true);
                }
            }
        }
        table.resolve_parents(context)?;
        Ok(table)
    }

    fn style_def(&self, name: &str) -> Option<&StyleDef> {
        self.styles.get(*self.positions.get(name)?)
    }

    fn load_style_container(&mut self, container: &XmlElement, is_automatic: bool) {
        for child in container.elements() {
            let Some(name) = child.attr(STYLE, "name") else {
                continue;
            };
            if is_el(child, STYLE, "style") {
                let position = *self
                    .positions
                    .entry(name.to_owned())
                    .or_insert(self.styles.len());
                let mut def = parse_style_def(child);
                def.inherited.preformatted = is_preformatted(name);
                def.inherited.language_style = def.latin_language.is_some().then_some(position);
                if !is_automatic {
                    def.inherited.named_style = Some(position);
                    let display_name = child.attr(STYLE, "display-name");
                    def.custom_name = (name != "Standard" && display_name != Some("Standard"))
                        .then(|| {
                            display_name.map_or_else(|| name.replace("_20_", " "), str::to_owned)
                        });
                }
                match self.styles.get_mut(position) {
                    Some(slot) => *slot = def,
                    None => self.styles.put(def),
                }
            } else if is_el(child, TEXT, "list-style") {
                self.list_styles
                    .insert(name.to_owned(), parse_list_style(child));
            }
        }
    }

    fn resolve_parents(&mut self, context: &Context) -> Result<()> {
        let mut is_known = vec![false; self.styles.len()];
        let mut path = Vec::new();
        for start in 0..self.styles.len() {
            let mut inherited = Inherited::default();
            let mut next = Some(start);
            path.clear();
            while let Some(position) = next
                && let Some(style) = self.styles.get(position)
            {
                context.check_deadline()?;
                if std::mem::replace(&mut is_known[position], true) {
                    inherited = style.inherited;
                    break;
                }
                path.put(position);
                let parent = style.parent.as_deref();
                next = parent.and_then(|name| self.positions.get(name).copied());
                inherited.preformatted = next.is_none() && parent.is_some_and(is_preformatted);
            }
            let cycle_start = path.iter().position(|&position| Some(position) == next);
            if let Some(cycle) = cycle_start.and_then(|start| path.get(start..)) {
                inherited = self.inherit(cycle, inherited);
            }
            self.inherit(&path, inherited);
        }
        Ok(())
    }

    fn inherit(&mut self, path: &[usize], from_parent: Inherited) -> Inherited {
        path.iter().rev().fold(from_parent, |inherited, &position| {
            let Some(style) = self.styles.get_mut(position) else {
                return inherited;
            };
            style.inherited = style.inherited.or(inherited);
            style.inherited
        })
    }

    /// Returns the direct text formatting properties of `name` (Pandoc's ODT
    /// reader does not inherit `style:text-properties` across parent styles,
    /// except when checking paragraph/span direct properties).
    pub(super) fn direct_text_props(&self, name: &str) -> TextProps {
        self.style_def(name).map(|s| s.text).unwrap_or_default()
    }

    pub(super) fn is_hidden_page(&self, name: &str) -> bool {
        self.style_def(name)
            .is_some_and(|style| style.is_hidden_page)
    }

    pub(super) fn latin_language(&self, name: &str) -> Option<&str> {
        let position = self.style_def(name)?.inherited.language_style?;
        let tag = self.styles.get(position)?.latin_language.as_deref()?;
        (!tag.is_empty()).then_some(tag)
    }

    /// Returns `true` if `name` is an inline code style (`Source_20_Text` or `Source_Text`).
    pub(super) fn is_inline_code(&self, name: &str) -> bool {
        matches!(name, "Source_20_Text" | "Source_Text")
    }

    /// Returns the named style for `custom-style` under `+styles`, resolving
    /// through automatic styles to the first named style (skipping `Standard`).
    pub(super) fn custom_style_name(&self, name: &str) -> Option<&str> {
        let position = self.style_def(name)?.inherited.named_style?;
        self.styles.get(position)?.custom_name.as_deref()
    }

    pub(super) fn paragraph_flags(&self, name: &str) -> ParagraphFlags {
        let Some(style) = self.style_def(name) else {
            return ParagraphFlags {
                preformatted: is_preformatted(name),
                ..ParagraphFlags::default()
            };
        };
        ParagraphFlags {
            preformatted: style.inherited.preformatted,
            blockquote: style.inherited.blockquote.unwrap_or(false),
            direction: match style.inherited.writing_mode {
                Some(WritingMode::Ltr) => Some("ltr"),
                Some(WritingMode::Rtl) => Some("rtl"),
                Some(WritingMode::Other) | None => None,
            },
        }
    }

    pub(super) fn nearest_list_level(
        &self,
        list_style_name: &str,
        level: usize,
    ) -> Option<ListLevelKind> {
        let levels = self.list_styles.get(list_style_name)?;
        let above = levels.partition_point(|(known, _)| *known <= level);
        levels.get(above.saturating_sub(1)).map(|(_, kind)| *kind)
    }
}

fn is_preformatted(name: &str) -> bool {
    matches!(name, "Preformatted_20_Text" | "Preformatted_Text")
}

#[inline(never)]
fn parse_style_def(el: &XmlElement) -> StyleDef {
    let mut def = StyleDef {
        parent: el.attr(STYLE, "parent-style-name").map(str::to_owned),
        ..StyleDef::default()
    };
    let mut margin_mm = None;
    let mut margin_percent = None;

    for child in el.elements() {
        if is_el(child, STYLE, "text-properties") {
            parse_text_props(child, &mut def.text);
            def.latin_language = parse_latin_language(child);
        } else if is_el(child, STYLE, "drawing-page-properties") {
            def.is_hidden_page = child.attr(PRESENTATION, "visibility") == Some("hidden");
        } else if is_el(child, STYLE, "paragraph-properties") {
            if let Some(margin) = child.attr(FO, "margin-left") {
                if let Some(percent) = margin.trim().strip_suffix('%') {
                    let percent = weavon_data::parse_f64(percent.trim());
                    margin_percent = percent.filter(|p| p.is_finite()).or(margin_percent);
                } else {
                    margin_mm = parse_length_mm(margin).or(margin_mm);
                }
            }
            def.inherited.writing_mode = child.attr(STYLE, "writing-mode").map(|mode| match mode {
                "lr-tb" | "lr" => WritingMode::Ltr,
                "rl-tb" | "rl" => WritingMode::Rtl,
                _ => WritingMode::Other,
            });
        }
    }
    // The margin of a style with a list style gives the list indentation.
    let has_list = el
        .attr(STYLE, "list-style-name")
        .is_some_and(|name| !name.is_empty());
    def.inherited.blockquote = if has_list {
        Some(false)
    } else {
        margin_mm
            .map(|mm| mm >= BLOCKQUOTE_MARGIN_MM)
            .or(margin_percent.map(|percent| percent > 0.0))
    };
    def
}

#[inline(never)]
fn parse_latin_language(el: &XmlElement) -> Option<String> {
    if matches!(el.attr(STYLE, "script-type"), Some("asian" | "complex")) {
        return Some(String::new());
    }
    if let Some(tag) = el.attr(STYLE, "rfc-language-tag") {
        return Some(tag.to_owned());
    }
    let script = el.attr(FO, "script");
    let country = el.attr(FO, "country");
    let Some(language) = el.attr(FO, "language") else {
        return (script.is_some() || country.is_some()).then(String::new);
    };
    if language.is_empty() || language == "none" {
        return Some(String::new());
    }
    let mut tag = language.to_ascii_lowercase();
    for part in [script, country].into_iter().flatten() {
        if !part.is_empty() && part != "none" {
            tag.push('-');
            tag.push_str(part);
        }
    }
    Some(tag)
}

#[inline(never)]
fn parse_text_props(el: &XmlElement, props: &mut TextProps) {
    if let Some(weight) = el.attr(FO, "font-weight") {
        let w = weight.trim();
        if w.eq_ignore_ascii_case("bold") {
            props.bold = true;
        } else if let Some(num) = weavon_data::parse_u32(w)
            && num >= 600
        {
            props.bold = true;
        }
    }
    if let Some(style) = el.attr(FO, "font-style") {
        let s = style.trim();
        if s.eq_ignore_ascii_case("italic") || s.eq_ignore_ascii_case("oblique") {
            props.italic = true;
        }
    }
    if let Some(ul) = el.attr(STYLE, "text-underline-style")
        && !ul.trim().eq_ignore_ascii_case("none")
        && !ul.trim().is_empty()
    {
        props.underline = true;
    }
    if let Some(lt) = el.attr(STYLE, "text-line-through-style")
        && !lt.trim().eq_ignore_ascii_case("none")
        && !lt.trim().is_empty()
    {
        props.strikeout = true;
    }
    if let Some(pos) = el.attr(STYLE, "text-position") {
        let first = pos.split_whitespace().next().unwrap_or("");
        if first.eq_ignore_ascii_case("super") {
            props.vertical = Some(VerticalPos::Super);
        } else if first.eq_ignore_ascii_case("sub") {
            props.vertical = Some(VerticalPos::Sub);
        } else if let Some(num_str) = first.strip_suffix('%')
            && let Some(v) = weavon_data::parse_f64(num_str)
            && v.is_finite()
        {
            if v > 0.0 {
                props.vertical = Some(VerticalPos::Super);
            } else if v < 0.0 {
                props.vertical = Some(VerticalPos::Sub);
            } else {
                props.vertical = Some(VerticalPos::Normal);
            }
        }
    }
}

#[inline(never)]
fn parse_list_style(el: &XmlElement) -> ListStyle {
    let mut levels = ListStyle::new();
    for child in el.elements() {
        let Some(level) = child
            .attr(TEXT, "level")
            .and_then(|s| weavon_data::parse_usize(s.trim()))
        else {
            continue;
        };
        let kind = if is_el(child, TEXT, "list-level-style-bullet")
            || is_el(child, TEXT, "list-level-style-image")
        {
            ListLevelKind::Bullet
        } else if is_el(child, TEXT, "list-level-style-number") {
            let start = child
                .attr(TEXT, "start-value")
                .and_then(|s| weavon_data::parse_i64(s.trim()))
                .unwrap_or(1);
            let style = match child.attr(STYLE, "num-format").map(str::trim) {
                Some("1") => ListNumberStyle::Decimal,
                Some("a") => ListNumberStyle::LowerAlpha,
                Some("A") => ListNumberStyle::UpperAlpha,
                Some("i") => ListNumberStyle::LowerRoman,
                Some("I") => ListNumberStyle::UpperRoman,
                _ => ListNumberStyle::DefaultStyle,
            };
            let prefix = child.attr(STYLE, "num-prefix").unwrap_or("");
            let suffix = child.attr(STYLE, "num-suffix").unwrap_or("");
            let delim = match (prefix, suffix) {
                ("", ".") => ListNumberDelim::Period,
                ("", ")") => ListNumberDelim::OneParen,
                ("(", ")") => ListNumberDelim::TwoParens,
                _ => ListNumberDelim::DefaultDelim,
            };
            ListLevelKind::Number {
                start,
                style,
                delim,
            }
        } else {
            continue;
        };
        levels.put((level, kind));
    }
    levels.sort_cold_by_key(|(level, _)| *level);
    levels.dedup_by(|later, earlier| {
        let same = later.0 == earlier.0;
        if same {
            *earlier = *later;
        }
        same
    });
    levels
}

/// Parses an ODF/CSS length string (e.g. `"1cm"`, `"0.5in"`, `"15.9pt"`, `"5.5mm"`)
/// into millimeters.
pub(super) fn parse_length_mm(raw: &str) -> Option<f64> {
    let s = raw.trim();
    let (num_str, factor) = if let Some(n) = s.strip_suffix("mm") {
        (n, 1.0)
    } else if let Some(n) = s.strip_suffix("cm") {
        (n, 10.0)
    } else if let Some(n) = s.strip_suffix("in") {
        (n, 25.4)
    } else if let Some(n) = s.strip_suffix("pt") {
        (n, 25.4 / 72.0)
    } else if let Some(n) = s.strip_suffix("pc") {
        (n, 25.4 / 6.0)
    } else {
        (s.strip_suffix("px")?, 25.4 / 96.0)
    };
    let val = weavon_data::parse_f64(num_str.trim())?;
    if val.is_finite() {
        Some(val * factor)
    } else {
        None
    }
}
