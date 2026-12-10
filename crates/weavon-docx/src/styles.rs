//! OOXML `styles.xml` parsing and cycle-safe `basedOn` style inheritance.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use weavon_ast::{Alignment, Text};

use crate::ns::DocxNs;
use crate::xml::{CompactDoc, ElemRef, KnownTag};

const MAX_STYLE_CHAIN: usize = 64;
/// Default cumulative style-resolution step budget per stylesheet.
const DEFAULT_STYLE_STEP_BUDGET: usize = 65_536;
/// Default maximum number of cached resolved styles per stylesheet.
const DEFAULT_STYLE_ENTRY_BUDGET: usize = 16_384;

const SF_SOURCE_CODE: u16 = 1 << 0;
const SF_CAPTION: u16 = 1 << 1;
const SF_BLOCKQUOTE: u16 = 1 << 2;
const SF_CODE_CHAR: u16 = 1 << 3;
const SF_HYPERLINK: u16 = 1 << 4;
const SF_FIRST_COMPACT: u16 = 1 << 5;
const SF_FIRST_DEF_TERM: u16 = 1 << 6;
const SF_FIRST_DEF_BODY: u16 = 1 << 7;
const SF_INHERITED_MASK: u16 =
    SF_SOURCE_CODE | SF_CAPTION | SF_BLOCKQUOTE | SF_CODE_CHAR | SF_HYPERLINK;

const HEADING_ZERO: u8 = 7;
const HEADING_IGNORED: u8 = 8;

fn classify_heading(name: &str) -> u8 {
    let Some(rest) = strip_heading_prefix(name) else {
        return 0;
    };
    if rest.is_empty() {
        return 0;
    }
    let Ok(n) = rest.trim().parse::<i64>() else {
        return 0;
    };
    if n == 0 {
        HEADING_ZERO
    } else if (1..=6).contains(&n) {
        n as u8
    } else {
        HEADING_IGNORED
    }
}

fn classify_meta_key(name: &str) -> u8 {
    if name.eq_ignore_ascii_case("title") {
        1
    } else if name.eq_ignore_ascii_case("subtitle") {
        2
    } else if name.eq_ignore_ascii_case("author") {
        3
    } else if name.eq_ignore_ascii_case("date") {
        4
    } else if name.eq_ignore_ascii_case("abstract") {
        5
    } else {
        0
    }
}

#[derive(Debug, PartialEq, Eq)]
struct StyleNameNode {
    name: Arc<str>,
    parent: Option<Arc<StyleNameNode>>,
    flags: u16,
    own_heading: u8,
    heading: u8,
    meta_key: u8,
}

/// Shared, cheaply cloneable style-name ancestry list (most specific first).
///
/// An empty ancestry holds `None` so constructing or cloning it performs zero
/// heap allocations. Derived styles share their parent's `Arc` tail directly,
/// keeping per-style resolution O(1) in allocations even over deep base chains.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StyleNames(Option<Arc<StyleNameNode>>);

impl StyleNames {
    /// Creates an empty style-name ancestry without allocating.
    #[inline(always)]
    pub fn new() -> Self {
        Self(None)
    }

    /// Prepends `name` onto an existing shared parent ancestry in O(1).
    #[inline]
    pub fn cons(name: Arc<str>, parent: StyleNames) -> Self {
        let mut flags = parent
            .0
            .as_deref()
            .map_or(0, |p| p.flags & SF_INHERITED_MASK);
        let n = name.as_ref();
        if n.eq_ignore_ascii_case("Source Code")
            || n.eq_ignore_ascii_case("SourceCode")
            || n.eq_ignore_ascii_case("Block Quote Source Code")
            || n.eq_ignore_ascii_case("BlockQuoteSourceCode")
        {
            flags |= SF_SOURCE_CODE;
        }
        if n.eq_ignore_ascii_case("caption")
            || n.eq_ignore_ascii_case("table caption")
            || n.eq_ignore_ascii_case("image caption")
        {
            flags |= SF_CAPTION;
        }
        if n.eq_ignore_ascii_case("block text")
            || n.eq_ignore_ascii_case("quote")
            || n.eq_ignore_ascii_case("intense quote")
            || n.eq_ignore_ascii_case("quotation")
            || n.eq_ignore_ascii_case("blockquote")
            || n.eq_ignore_ascii_case("cita")
            || n.eq_ignore_ascii_case("block quote source code")
            || n.eq_ignore_ascii_case("blockquotesourcecode")
        {
            flags |= SF_BLOCKQUOTE;
        }
        if is_code_char_style(n) {
            flags |= SF_CODE_CHAR;
        }
        if is_hyperlink_style(n) {
            flags |= SF_HYPERLINK;
        }
        if n.eq_ignore_ascii_case("Compact") {
            flags |= SF_FIRST_COMPACT;
        }
        if n.eq_ignore_ascii_case("Definition Term") {
            flags |= SF_FIRST_DEF_TERM;
        }
        if n.eq_ignore_ascii_case("Definition") {
            flags |= SF_FIRST_DEF_BODY;
        }
        let own_heading = classify_heading(n);
        let heading = if own_heading != 0 {
            own_heading
        } else {
            parent.0.as_deref().map_or(0, |p| p.heading)
        };
        let own_meta = classify_meta_key(n);
        let meta_key = if own_meta != 0 {
            own_meta
        } else {
            parent.0.as_deref().map_or(0, |p| p.meta_key)
        };
        Self(Some(Arc::new(StyleNameNode {
            name,
            parent: parent.0,
            flags,
            own_heading,
            heading,
            meta_key,
        })))
    }

    /// Creates a shared ancestry from an owned vector of style names (most specific first).
    pub fn from_vec(names: Vec<Text>) -> Self {
        let mut out = Self::new();
        for name in names.into_iter().rev() {
            out = Self::cons(Arc::from(name), out);
        }
        out
    }

    /// Returns the most specific style name, if any.
    #[inline]
    pub fn first(&self) -> Option<&str> {
        self.0.as_deref().map(|node| node.name.as_ref())
    }

    /// Iterates style names from most specific to least specific.
    #[cfg(test)]
    #[inline]
    pub fn iter(&self) -> StyleNamesIter<'_> {
        StyleNamesIter(self.0.as_deref())
    }

    #[inline]
    fn flags(&self) -> u16 {
        self.0.as_deref().map_or(0, |n| n.flags)
    }

    /// Returns `true` if any ancestor is a source-code paragraph style.
    #[inline]
    pub(crate) fn is_source_code(&self) -> bool {
        self.flags() & SF_SOURCE_CODE != 0
    }

    /// Returns `true` if any ancestor is a caption paragraph style.
    #[inline]
    pub(crate) fn is_caption(&self) -> bool {
        self.flags() & SF_CAPTION != 0
    }

    /// Returns `true` if any ancestor is a blockquote paragraph style.
    #[inline]
    pub(crate) fn is_blockquote(&self) -> bool {
        self.flags() & SF_BLOCKQUOTE != 0
    }

    /// Returns `true` if any ancestor is an inline-code character style.
    #[inline]
    pub(crate) fn is_code_char(&self) -> bool {
        self.flags() & SF_CODE_CHAR != 0
    }

    /// Returns `true` if any ancestor is a hyperlink character style.
    #[inline]
    pub(crate) fn is_hyperlink(&self) -> bool {
        self.flags() & SF_HYPERLINK != 0
    }

    /// Returns `true` if the primary style name is `Compact`.
    #[inline]
    pub(crate) fn is_compact(&self) -> bool {
        self.flags() & SF_FIRST_COMPACT != 0
    }

    /// Returns `true` if the primary style name is `Definition Term`.
    #[inline]
    pub(crate) fn is_def_term(&self) -> bool {
        self.flags() & SF_FIRST_DEF_TERM != 0
    }

    /// Returns `true` if the primary style name is `Definition`.
    #[inline]
    pub(crate) fn is_def_body(&self) -> bool {
        self.flags() & SF_FIRST_DEF_BODY != 0
    }

    /// Returns the metadata style key (`title`, `subtitle`, `author`, `date`, `abstract`), if any.
    #[inline]
    pub(crate) fn meta_key(&self) -> Option<&'static str> {
        match self.0.as_deref().map_or(0, |n| n.meta_key) {
            1 => Some("title"),
            2 => Some("subtitle"),
            3 => Some("author"),
            4 => Some("date"),
            5 => Some("abstract"),
            _ => None,
        }
    }

    /// Returns `true` when [`heading_info`] would return `Some`.
    #[inline]
    pub(crate) fn is_heading(&self) -> bool {
        matches!(self.0.as_deref().map_or(0, |n| n.heading), 1..=HEADING_ZERO)
    }
}

/// Iterator over a [`StyleNames`] ancestry chain (most specific first).
#[cfg(test)]
pub struct StyleNamesIter<'a>(Option<&'a StyleNameNode>);

#[cfg(test)]
impl<'a> Iterator for StyleNamesIter<'a> {
    type Item = &'a str;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let node = self.0?;
        self.0 = node.parent.as_deref();
        Some(node.name.as_ref())
    }
}

impl From<Vec<Text>> for StyleNames {
    fn from(names: Vec<Text>) -> Self {
        Self::from_vec(names)
    }
}

/// Vertical alignment of a run (`w:vertAlign`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertAlign {
    /// Normal baseline.
    Baseline,
    /// Superscript.
    Superscript,
    /// Subscript.
    Subscript,
}

/// Run-level formatting properties (`w:rPr`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunProps {
    flags: u32,
    style: Option<Arc<RunStyle>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RunStyle {
    font: Option<Arc<str>>,
    style_id: Option<Arc<str>>,
    style_name: Option<Arc<str>>,
    style_names: StyleNames,
}

#[derive(Clone, Copy)]
pub(super) enum RunFlag {
    Bold,
    Italic,
    Strike,
    DoubleStrike,
    Underline,
    SmallCaps,
    AllCaps,
    Highlight,
}

impl RunFlag {
    const fn mask(self) -> u32 {
        1 << self as u32
    }
}

impl RunProps {
    // Bits 0 to 7 store values. Bits 8 to 15 distinguish false from unset.
    const PRESENT_SHIFT: u32 = 8;
    const ALIGN_SHIFT: u32 = 16;
    const ALIGN_MASK: u32 = 0b11 << Self::ALIGN_SHIFT;
    const CODE_CHAR_BIT: u32 = 1 << 18;
    const HYPERLINK_BIT: u32 = 1 << 19;
    const WRAPPER_FLAGS: u32 = RunFlag::Bold.mask()
        | RunFlag::Italic.mask()
        | RunFlag::Strike.mask()
        | RunFlag::DoubleStrike.mask()
        | RunFlag::Underline.mask()
        | RunFlag::SmallCaps.mask()
        | RunFlag::Highlight.mask()
        | Self::ALIGN_MASK
        | Self::CODE_CHAR_BIT;

    #[inline]
    pub(super) fn is_on(&self, flag: RunFlag) -> bool {
        self.flags & flag.mask() != 0
    }

    #[inline]
    pub(super) fn is_code_char(&self) -> bool {
        self.flags & Self::CODE_CHAR_BIT != 0
    }

    #[inline]
    pub(super) fn is_hyperlink(&self) -> bool {
        self.flags & Self::HYPERLINK_BIT != 0
    }

    #[inline]
    pub(super) fn has_formatting(&self) -> bool {
        self.flags & Self::WRAPPER_FLAGS != 0 || self.style.is_some()
    }

    #[inline]
    pub(super) fn set(&mut self, flag: RunFlag, value: Option<bool>) {
        let bit = flag.mask();
        let present = bit << Self::PRESENT_SHIFT;
        self.flags &= !(bit | present);
        if let Some(on) = value {
            self.flags |= present | (u32::from(on) * bit);
        }
    }

    #[inline]
    pub(super) fn vert_align(&self) -> Option<VertAlign> {
        match (self.flags & Self::ALIGN_MASK) >> Self::ALIGN_SHIFT {
            1 => Some(VertAlign::Baseline),
            2 => Some(VertAlign::Superscript),
            3 => Some(VertAlign::Subscript),
            _ => None,
        }
    }

    fn set_align(&mut self, align: Option<VertAlign>) {
        let bits = match align {
            None => 0,
            Some(VertAlign::Baseline) => 1,
            Some(VertAlign::Superscript) => 2,
            Some(VertAlign::Subscript) => 3,
        };
        self.flags = (self.flags & !Self::ALIGN_MASK) | (bits << Self::ALIGN_SHIFT);
    }

    #[inline]
    pub(super) fn font(&self) -> Option<&str> {
        self.style.as_deref()?.font.as_deref()
    }

    #[inline]
    pub(super) fn style_name(&self) -> Option<&str> {
        self.style.as_deref()?.style_name.as_deref()
    }

    /// Parses a `w:rPr` element.
    pub fn parse(el: ElemRef<'_>, ns: &DocxNs) -> Self {
        let mut p = Self::default();
        let mut style_id_str: Option<&str> = None;
        Self::parse_into(el, ns, &mut p, &mut style_id_str);
        if let Some(v) = style_id_str {
            Arc::make_mut(p.style.get_or_insert_default()).style_id = Some(Arc::from(v));
        }
        p
    }

    fn parse_into<'a>(
        el: ElemRef<'a>,
        ns: &DocxNs,
        p: &mut Self,
        style_id_out: &mut Option<&'a str>,
    ) {
        let mut direct_fonts: Option<ElemRef<'a>> = None;
        let mut nested_before_fonts = false;
        for child in el.elements() {
            if !ns.in_w(child) {
                if direct_fonts.is_none() && child.has_element_children() {
                    nested_before_fonts = true;
                }
                continue;
            }
            match child.known_tag() {
                KnownTag::B => p.set(RunFlag::Bold, Some(ns.toggle_val(child))),
                KnownTag::I => p.set(RunFlag::Italic, Some(ns.toggle_val(child))),
                KnownTag::Strike => p.set(RunFlag::Strike, Some(ns.toggle_val(child))),
                KnownTag::DStrike => p.set(RunFlag::DoubleStrike, Some(ns.toggle_val(child))),
                KnownTag::U => {
                    let on = match ns.w_attr(child, "val") {
                        None => true,
                        Some(v) => {
                            !(v == "0"
                                || v.eq_ignore_ascii_case("none")
                                || v.eq_ignore_ascii_case("false")
                                || v.eq_ignore_ascii_case("off"))
                        }
                    };
                    p.set(RunFlag::Underline, Some(on));
                }
                KnownTag::SmallCaps => p.set(RunFlag::SmallCaps, Some(ns.toggle_val(child))),
                KnownTag::Caps => p.set(RunFlag::AllCaps, Some(ns.toggle_val(child))),
                KnownTag::VertAlign => {
                    if let Some(v) = ns.w_attr(child, "val") {
                        p.set_align(match v {
                            "superscript" => Some(VertAlign::Superscript),
                            "subscript" => Some(VertAlign::Subscript),
                            "baseline" => Some(VertAlign::Baseline),
                            _ => None,
                        });
                    }
                }
                KnownTag::Highlight => {
                    if let Some(v) = ns.w_attr(child, "val") {
                        p.set(RunFlag::Highlight, Some(!v.eq_ignore_ascii_case("none")));
                    }
                }
                KnownTag::RStyle => {
                    if let Some(v) = ns.w_attr_val(child) {
                        *style_id_out = Some(v);
                    }
                }
                KnownTag::RFonts => {
                    if direct_fonts.is_none() {
                        direct_fonts = Some(child);
                    }
                }
                _ => {
                    if direct_fonts.is_none() && child.has_element_children() {
                        nested_before_fonts = true;
                    }
                }
            }
        }
        let fonts_el = if nested_before_fonts {
            first_fonts(el, ns)
        } else {
            direct_fonts
        };
        if let Some(font) = fonts_el.and_then(|fonts| {
            ns.w_attr(fonts, "ascii")
                .or_else(|| ns.w_attr(fonts, "hAnsi"))
                .or_else(|| ns.w_attr(fonts, "cs"))
        }) {
            Arc::make_mut(p.style.get_or_insert_default()).font = Some(Arc::from(font));
        }
    }

    /// Returns `true` if either `strike` or `dstrike` is active.
    #[inline(always)]
    pub fn is_strikeout(&self) -> bool {
        self.is_on(RunFlag::Strike) || self.is_on(RunFlag::DoubleStrike)
    }

    /// Overlays `other` (more specific) onto `self` (base).
    #[inline]
    pub fn overlay(&mut self, other: &RunProps) {
        let present = other.flags & (0xff << Self::PRESENT_SHIFT);
        let mut mask = present | (present >> Self::PRESENT_SHIFT);
        if other.flags & Self::ALIGN_MASK != 0 {
            mask |= Self::ALIGN_MASK;
        }
        self.flags = (self.flags & !mask) | other.flags;
        if let Some(other_style) = other.style.as_ref()
            && let Some(font) = other_style.font.as_ref()
        {
            if self.style.is_none()
                && other_style.style_id.is_none()
                && other_style.style_name.is_none()
            {
                self.style = Some(Arc::clone(other_style));
            } else {
                Arc::make_mut(self.style.get_or_insert_default()).font = Some(Arc::clone(font));
            }
        }
    }
}

/// Returns the first `w:rFonts` element at any depth under `el`, in document
/// order. Pandoc also finds the fonts inside `mc:AlternateContent` this way.
fn first_fonts<'a>(el: ElemRef<'a>, ns: &DocxNs) -> Option<ElemRef<'a>> {
    let mut stack: Vec<ElemRef<'a>> = el.elements().collect();
    stack.reverse();
    while let Some(next) = stack.pop() {
        if ns.is_w(next, "rFonts") {
            return Some(next);
        }
        let start = stack.len();
        stack.extend(next.elements());
        stack[start..].reverse();
    }
    None
}

/// Numbering reference (`w:numPr`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumPr {
    /// `w:numId/@w:val`.
    pub num_id: Text,
    /// `w:ilvl/@w:val` (defaults to `0`).
    pub ilvl: i64,
}

/// Paragraph-level properties (`w:pPr`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParaProps {
    /// Paragraph style ID (`w:pStyle/@w:val`).
    pub style_id: Option<Arc<str>>,
    /// Numbering properties (`w:numPr`).
    pub num_pr: Option<NumPr>,
    /// Left / start indentation in twips (`w:ind/@w:left` or `@w:start`).
    pub indent_left: Option<i64>,
    /// Hanging indentation in twips (`w:ind/@w:hanging`).
    pub indent_hanging: Option<i64>,
    /// Direct left indent set on the paragraph itself (not inherited from style).
    pub direct_indent_left: Option<i64>,
    /// Direct hanging indent set on the paragraph itself.
    pub direct_indent_hanging: Option<i64>,
    /// Effective left indent of the paragraph's resolved style (before direct `w:ind`).
    pub style_indent_left: i64,
    /// Direct horizontal justification set on the paragraph itself (not inherited from style).
    pub direct_jc: Option<Alignment>,
    /// Whether `w:pStyle` was explicitly specified on the paragraph itself.
    pub has_explicit_style: bool,
    /// Whether the paragraph has a drop-cap frame (`w:framePr/@w:dropCap`).
    pub drop_cap: bool,
}

fn parse_jc_alignment(jc: &str) -> Alignment {
    match jc {
        "left" | "both" => Alignment::AlignLeft,
        "center" => Alignment::AlignCenter,
        "right" => Alignment::AlignRight,
        _ => Alignment::AlignDefault,
    }
}

/// Extra metadata collected in the same single pass over `<w:pPr>`.
#[derive(Clone, Copy, Default)]
pub struct ParaPrExtras<'a> {
    /// Direct `<w:pStyle w:val="..."/>` style ID (borrowed, zero `Arc` clone).
    pub style_id: Option<&'a str>,
    /// Direct `<w:rPr>` child of `<w:pPr>` (for tracked paragraph mark changes).
    pub r_pr: Option<ElemRef<'a>>,
    /// Whether `<w:pPr>/<w:pBdr>/<w:bottom>` is present.
    pub bottom_border: bool,
}

impl ParaProps {
    /// Parses a `w:pPr` element.
    pub fn parse(el: ElemRef<'_>, ns: &DocxNs) -> Self {
        let mut p = Self::default();
        let mut style_id_str: Option<&str> = None;
        let mut extras = ParaPrExtras::default();
        Self::parse_direct(el, ns, &mut p, &mut style_id_str, &mut extras);
        if let Some(v) = style_id_str {
            p.style_id = Some(Arc::from(v));
        }
        p
    }

    fn parse_direct<'a>(
        el: ElemRef<'a>,
        ns: &DocxNs,
        p: &mut Self,
        style_id_out: &mut Option<&'a str>,
        extras: &mut ParaPrExtras<'a>,
    ) {
        for child in el.elements() {
            if !ns.in_w(child) {
                continue;
            }
            match child.known_tag() {
                KnownTag::PStyle => {
                    if let Some(v) = ns.w_attr_val(child) {
                        *style_id_out = Some(v);
                        p.has_explicit_style = true;
                    }
                }
                KnownTag::NumPr => {
                    let mut num_id = None;
                    let mut ilvl = 0i64;
                    for nc in child.elements() {
                        if !ns.in_w(nc) {
                            continue;
                        }
                        match nc.known_tag() {
                            KnownTag::NumId if num_id.is_none() => {
                                num_id = ns.w_attr_val(nc).map(Text::from);
                            }
                            KnownTag::Ilvl => {
                                if let Some(v) =
                                    ns.w_attr_val(nc).and_then(|v| v.parse::<i64>().ok())
                                {
                                    ilvl = v;
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(num_id) = num_id {
                        p.num_pr = Some(NumPr { num_id, ilvl });
                    }
                }
                KnownTag::Ind => {
                    if let Some(v) = ns
                        .w_attr(child, "left")
                        .or_else(|| ns.w_attr(child, "start"))
                        .and_then(|s| s.parse::<i64>().ok())
                    {
                        p.indent_left = Some(v);
                        p.direct_indent_left = Some(v);
                    }
                    if let Some(v) = ns
                        .w_attr(child, "hanging")
                        .and_then(|s| s.parse::<i64>().ok())
                    {
                        p.indent_hanging = Some(v);
                        p.direct_indent_hanging = Some(v);
                    }
                }
                KnownTag::Jc => {
                    if let Some(v) = ns.w_attr_val(child) {
                        p.direct_jc = Some(parse_jc_alignment(v));
                    }
                }
                KnownTag::FramePr => {
                    if let Some(dc) = ns.w_attr(child, "dropCap")
                        && (dc.eq_ignore_ascii_case("drop") || dc.eq_ignore_ascii_case("margin"))
                    {
                        p.drop_cap = true;
                    }
                }
                KnownTag::RPr if extras.r_pr.is_none() => {
                    extras.r_pr = Some(child);
                }
                KnownTag::PBdr if !extras.bottom_border => {
                    let mut sides = child.elements();
                    extras.bottom_border = sides.next().is_some_and(|side| ns.is_w(side, "bottom"))
                        && sides.next().is_none();
                }
                _ => {}
            }
        }
    }

    /// Overlays `other` (more specific) onto `self` (base).
    pub fn overlay(&mut self, other: &ParaProps) {
        if other.style_id.is_some() {
            self.style_id = other.style_id.clone();
        }
        if other.num_pr.is_some() {
            self.num_pr = other.num_pr.clone();
        }
        if other.indent_left.is_some() {
            self.indent_left = other.indent_left;
        }
        if other.indent_hanging.is_some() {
            self.indent_hanging = other.indent_hanging;
        }
        if other.drop_cap {
            self.drop_cap = true;
        }
    }
}

/// Raw style entry from `styles.xml`.
#[derive(Debug, Clone)]
pub struct StyleDef {
    /// Human-readable style name (`w:name/@w:val`), falling back to `styleId`.
    pub name: Arc<str>,
    /// Parent style ID (`w:basedOn/@w:val`).
    pub based_on: Option<Text>,
    /// Paragraph properties defined directly on this style.
    pub p_pr: ParaProps,
    /// Run properties defined directly on this style.
    pub r_pr: RunProps,
}

/// Lazily resolved inheritance data for one style ID.
#[derive(Debug, Clone)]
struct ResolvedStyle {
    id_arc: Arc<str>,
    names: StyleNames,
    para_props: ParaProps,
    style_indent_left: i64,
    run_props: RunProps,
    /// Pre-built `RunStyle` (without font) shared via `Arc::clone` when `keep_styles` is active.
    run_style: Arc<RunStyle>,
    is_verbatim: bool,
    is_hyperlink: bool,
    /// Number of styles in the resolved inheritance chain (`1..=MAX_STYLE_CHAIN`).
    depth: usize,
    /// `true` when the chain is acyclic and all descendants are cached as reusable.
    reusable: bool,
}

const HOT_STYLE_SLOTS: usize = 16;

#[inline]
fn hot_style_slot(id: &str) -> usize {
    let b = id.as_bytes();
    let first = b.first().copied().unwrap_or(0) as usize;
    let last = b.last().copied().unwrap_or(0) as usize;
    (b.len().wrapping_mul(5) ^ first ^ (last << 2)) & (HOT_STYLE_SLOTS - 1)
}

#[derive(Debug, Clone, Default)]
struct StyleCache {
    entries: Vec<ResolvedStyle>,
    index: HashMap<Text, usize>,
    /// 16-slot direct-mapped front cache (`entry_idx + 1`, `0` = empty) to bypass
    /// SipHash on repeated lookups of hot paragraph/run styles with zero HashDoS risk.
    hot: [Cell<u32>; HOT_STYLE_SLOTS],
    steps_used: usize,
}

impl StyleCache {
    #[inline]
    fn get_cached(&self, id: &str) -> Option<&ResolvedStyle> {
        let slot = hot_style_slot(id);
        let packed = self.hot[slot].get() as usize;
        if packed != 0
            && let Some(entry) = self.entries.get(packed - 1)
            && entry.id_arc.as_ref() == id
        {
            return Some(entry);
        }
        let &idx = self.index.get(id)?;
        if let Ok(packed_u32) = u32::try_from(idx + 1) {
            self.hot[slot].set(packed_u32);
        }
        self.entries.get(idx)
    }

    fn insert_cached(&mut self, id: Text, resolved: ResolvedStyle) {
        let slot = hot_style_slot(id.as_str());
        let idx = self.entries.len();
        self.entries.push(resolved);
        self.index.insert(id, idx);
        if let Ok(packed_u32) = u32::try_from(idx + 1) {
            self.hot[slot].set(packed_u32);
        }
    }
}

/// Parsed style sheet from `word/styles.xml` with lazy, memoized, budgeted resolution.
#[derive(Debug, Clone)]
pub struct StyleSheet {
    styles: HashMap<Text, StyleDef>,
    cache: RefCell<StyleCache>,
    default_para_style: Option<Text>,
    step_budget: usize,
    entry_budget: usize,
}

impl Default for StyleSheet {
    fn default() -> Self {
        Self {
            styles: HashMap::new(),
            cache: RefCell::new(StyleCache::default()),
            default_para_style: None,
            step_budget: DEFAULT_STYLE_STEP_BUDGET,
            entry_budget: DEFAULT_STYLE_ENTRY_BUDGET,
        }
    }
}

#[inline]
fn is_hyperlink_style(name: &str) -> bool {
    name.eq_ignore_ascii_case("Hyperlink") || name.eq_ignore_ascii_case("FollowedHyperlink")
}

fn extend_resolved(id: &str, def: &StyleDef, parent: Option<&ResolvedStyle>) -> ResolvedStyle {
    let mut para_props = parent.map(|p| p.para_props.clone()).unwrap_or_default();
    para_props.overlay(&def.p_pr);
    let mut run_props = parent.map(|p| p.run_props.clone()).unwrap_or_default();
    run_props.overlay(&def.r_pr);
    let style_indent_left = para_props
        .indent_left
        .unwrap_or(0)
        .saturating_sub(para_props.indent_hanging.unwrap_or(0));
    let names = StyleNames::cons(
        Arc::clone(&def.name),
        parent.map_or_else(StyleNames::new, |p| p.names.clone()),
    );
    let is_verbatim = names.is_code_char();
    let is_hyperlink = names.is_hyperlink();
    let depth = parent.map_or(0, |p| p.depth) + 1;
    let id_arc: Arc<str> = Arc::from(id);
    let run_style = Arc::new(RunStyle {
        font: None,
        style_id: Some(Arc::clone(&id_arc)),
        style_name: Some(Arc::clone(&def.name)),
        style_names: names.clone(),
    });
    ResolvedStyle {
        id_arc,
        names,
        para_props,
        style_indent_left,
        run_props,
        run_style,
        is_verbatim,
        is_hyperlink,
        depth,
        reusable: true,
    }
}

fn build_resolved_from_chain(id: &str, chain: &[&StyleDef]) -> ResolvedStyle {
    let mut para_props = ParaProps::default();
    let mut run_props = RunProps::default();
    let mut names = StyleNames::new();
    for def in chain.iter().rev() {
        para_props.overlay(&def.p_pr);
        run_props.overlay(&def.r_pr);
        names = StyleNames::cons(Arc::clone(&def.name), names);
    }
    let is_verbatim = names.is_code_char();
    let is_hyperlink = names.is_hyperlink();
    let style_indent_left = para_props
        .indent_left
        .unwrap_or(0)
        .saturating_sub(para_props.indent_hanging.unwrap_or(0));
    let id_arc: Arc<str> = Arc::from(id);
    let run_style = Arc::new(RunStyle {
        font: None,
        style_id: Some(Arc::clone(&id_arc)),
        style_name: chain.first().map(|d| Arc::clone(&d.name)),
        style_names: names.clone(),
    });
    ResolvedStyle {
        id_arc,
        names,
        para_props,
        style_indent_left,
        run_props,
        run_style,
        is_verbatim,
        is_hyperlink,
        depth: chain.len(),
        reusable: false,
    }
}

impl StyleSheet {
    /// Parses `styles.xml` with default lazy-resolution budgets.
    pub fn parse(doc: &CompactDoc) -> Self {
        Self::parse_with_budget(doc, DEFAULT_STYLE_STEP_BUDGET, DEFAULT_STYLE_ENTRY_BUDGET)
    }

    /// Parses `styles.xml` without eagerly resolving style chains; each style is
    /// resolved lazily on first lookup within `step_budget` and `entry_budget`.
    pub fn parse_with_budget(doc: &CompactDoc, step_budget: usize, entry_budget: usize) -> Self {
        let ns = DocxNs::from_doc(doc);
        let root = doc.root();
        let mut sheet = Self {
            step_budget,
            entry_budget,
            ..Self::default()
        };
        for el in ns.w_children(root, "style") {
            let Some(id) = ns.w_attr(el, "styleId") else {
                continue;
            };
            let kind = ns.w_attr(el, "type").unwrap_or("paragraph");
            let name = ns
                .w_child(el, "name")
                .and_then(|c| ns.w_attr(c, "val"))
                .unwrap_or(id);
            let based_on = ns
                .w_child(el, "basedOn")
                .and_then(|c| ns.w_attr(c, "val"))
                .map(Text::from);
            let p_pr = ns
                .w_child(el, "pPr")
                .map(|c| ParaProps::parse(c, &ns))
                .unwrap_or_default();
            let r_pr = ns
                .w_child(el, "rPr")
                .map(|c| RunProps::parse(c, &ns))
                .unwrap_or_default();
            let is_default = ns.w_attr(el, "default").is_some_and(|v| {
                v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on")
            });
            if is_default && kind == "paragraph" && sheet.default_para_style.is_none() {
                sheet.default_para_style = Some(Text::from(id));
            }
            sheet.styles.insert(
                Text::from(id),
                StyleDef {
                    name: Arc::from(name),
                    based_on,
                    p_pr,
                    r_pr,
                },
            );
        }
        sheet
    }

    /// Resolves `id` on demand, reusing cached reusable parents and enforcing
    /// cumulative step and entry budgets, and invokes `f` with the result.
    fn with_resolved<R>(&self, id: &str, f: impl FnOnce(Option<&ResolvedStyle>) -> R) -> R {
        if let Some(entry) = self.cache.borrow().get_cached(id) {
            return f(Some(entry));
        }
        if !self.styles.contains_key(id) {
            return f(None);
        }
        let uncached = self.resolve_uncached(id);
        if let Some(entry) = self.cache.borrow().get_cached(id) {
            return f(Some(entry));
        }
        f(uncached.as_ref())
    }

    fn resolve_uncached(&self, id: &str) -> Option<ResolvedStyle> {
        let mut cache = self.cache.borrow_mut();
        if cache.index.contains_key(id) {
            return None;
        }
        if cache.steps_used >= self.step_budget || cache.index.len() >= self.entry_budget {
            let def = self.styles.get(id)?;
            return Some(build_resolved_from_chain(id, &[def]));
        }

        let mut walked: Vec<(&str, &StyleDef)> = Vec::new();
        let mut cur = Some(id);
        let mut base_parent: Option<ResolvedStyle> = None;
        let mut fallback_direct = false;

        while let Some(cur_id) = cur {
            if let Some(&idx) = cache.index.get(cur_id) {
                let cached = &cache.entries[idx];
                if cached.reusable && walked.len() + cached.depth <= MAX_STYLE_CHAIN {
                    base_parent = Some(cached.clone());
                } else {
                    fallback_direct = true;
                }
                break;
            }
            if walked.len() >= MAX_STYLE_CHAIN || cache.steps_used >= self.step_budget {
                fallback_direct = true;
                break;
            }
            let Some((stored_key, def)) = self.styles.get_key_value(cur_id) else {
                break;
            };
            if walked.iter().any(|(_, seen)| std::ptr::eq(*seen, def)) {
                fallback_direct = true;
                break;
            }
            cache.steps_used += 1;
            walked.push((stored_key.as_str(), def));
            cur = def.based_on.as_deref();
        }

        if !fallback_direct {
            let mut parent = base_parent;
            // Reserve cache slots from the requested leaf upward so `id` itself
            // is always cached whenever at least one slot is free. That keeps
            // repeated lookups of the same style deterministic under tight
            // entry budgets instead of filling the last slot with an ancestor
            // and falling back to direct-only properties on the second lookup.
            let remaining_slots = self.entry_budget.saturating_sub(cache.index.len());
            let skip_caching = walked.len().saturating_sub(remaining_slots);
            let mut last_built: Option<ResolvedStyle> = None;
            for (idx, (style_id, def)) in walked.into_iter().rev().enumerate() {
                let resolved = extend_resolved(style_id, def, parent.as_ref());
                if idx >= skip_caching && cache.index.len() < self.entry_budget {
                    cache.insert_cached(Text::from(style_id), resolved.clone());
                    parent = Some(resolved);
                } else {
                    last_built = Some(resolved);
                    parent = last_built.clone();
                }
            }
            return if cache.index.contains_key(id) {
                None
            } else {
                last_built
            };
        }

        // Fallback for cycles, chains deeper than MAX_STYLE_CHAIN, non-reusable
        // cached ancestors, or step budget exhaustion: continue from `walked`.
        let mut chain: Vec<&StyleDef> = walked.into_iter().map(|(_, d)| d).collect();
        while let Some(cur_id) = cur {
            if chain.len() >= MAX_STYLE_CHAIN || cache.steps_used >= self.step_budget {
                break;
            }
            let Some(def) = self.styles.get(cur_id) else {
                break;
            };
            if chain.iter().any(|seen| std::ptr::eq(*seen, def)) {
                break;
            }
            cache.steps_used += 1;
            chain.push(def);
            cur = def.based_on.as_deref();
        }
        if chain.is_empty() {
            let def = self.styles.get(id)?;
            return Some(build_resolved_from_chain(id, &[def]));
        }
        let resolved = build_resolved_from_chain(id, &chain);
        if cache.index.len() < self.entry_budget {
            cache.insert_cached(Text::from(id), resolved);
            None
        } else {
            Some(resolved)
        }
    }

    #[cfg(test)]
    pub(crate) fn resolved_count(&self) -> usize {
        self.cache.borrow().index.len()
    }

    #[cfg(test)]
    pub(crate) fn resolution_steps(&self) -> usize {
        self.cache.borrow().steps_used
    }

    /// Inspects the cached paragraph style for `style_id` (falling back to the
    /// document default paragraph style when `None`) without cloning `ParaProps`
    /// or `StyleNames`.
    pub(crate) fn with_para_style<R>(
        &self,
        style_id: Option<&str>,
        f: impl FnOnce(Option<(&ParaProps, &StyleNames, i64)>) -> R,
    ) -> R {
        let Some(id) = style_id.or(self.default_para_style.as_deref()) else {
            return f(None);
        };
        self.with_resolved(id, |cached| {
            f(cached.map(|c| (&c.para_props, &c.names, c.style_indent_left)))
        })
    }

    /// Resolves paragraph properties and style-name ancestry directly from an
    /// optional style ID without needing an `<w:pPr>` XML element.
    pub(crate) fn resolve_para_by_id(&self, style_id: Option<&str>) -> (ParaProps, StyleNames) {
        let resolved_id = style_id.or(self.default_para_style.as_deref());
        let (mut resolved_p, names, style_left) = if let Some(id) = resolved_id {
            self.with_resolved(id, |cached| {
                if let Some(cached) = cached {
                    (
                        cached.para_props.clone(),
                        cached.names.clone(),
                        cached.style_indent_left,
                    )
                } else {
                    let names = if style_id.is_some() {
                        StyleNames::from_vec(vec![Text::from(id)])
                    } else {
                        StyleNames::new()
                    };
                    (ParaProps::default(), names, 0)
                }
            })
        } else {
            (ParaProps::default(), StyleNames::new(), 0)
        };
        resolved_p.has_explicit_style = style_id.is_some();
        resolved_p.style_indent_left = style_left;
        (resolved_p, names)
    }

    /// Parses an optional `<w:pPr>` element and resolves paragraph properties,
    /// style-name ancestry, and direct `<w:rPr>`/`<w:pBdr>` info in one pass.
    pub fn resolve_para_el<'a>(
        &self,
        p_pr_el: Option<ElemRef<'a>>,
        ns: &DocxNs,
    ) -> (ParaProps, StyleNames, ParaPrExtras<'a>) {
        let mut direct = ParaProps::default();
        let mut direct_style_id: Option<&str> = None;
        let mut extras = ParaPrExtras::default();
        if let Some(el) = p_pr_el {
            ParaProps::parse_direct(el, ns, &mut direct, &mut direct_style_id, &mut extras);
        }
        extras.style_id = direct_style_id;
        let style_id = direct_style_id.or(self.default_para_style.as_deref());

        let (mut resolved_p, names, style_left) = if let Some(id) = style_id {
            self.with_resolved(id, |cached| {
                if let Some(cached) = cached {
                    (
                        cached.para_props.clone(),
                        cached.names.clone(),
                        cached.style_indent_left,
                    )
                } else {
                    let names = if direct_style_id.is_some() {
                        StyleNames::from_vec(vec![Text::from(id)])
                    } else {
                        StyleNames::new()
                    };
                    (ParaProps::default(), names, 0)
                }
            })
        } else {
            (ParaProps::default(), StyleNames::new(), 0)
        };

        if direct.num_pr.is_some() {
            resolved_p.num_pr = direct.num_pr;
        }
        if direct.indent_left.is_some() {
            resolved_p.indent_left = direct.indent_left;
        }
        if direct.indent_hanging.is_some() {
            resolved_p.indent_hanging = direct.indent_hanging;
        }
        if direct.drop_cap {
            resolved_p.drop_cap = true;
        }
        resolved_p.has_explicit_style = direct.has_explicit_style;
        resolved_p.direct_indent_left = direct.direct_indent_left;
        resolved_p.direct_indent_hanging = direct.direct_indent_hanging;
        resolved_p.direct_jc = direct.direct_jc;
        resolved_p.style_indent_left = style_left;
        (resolved_p, names, extras)
    }

    /// Parses an optional `<w:rPr>` element and resolves run properties from
    /// character style (`w:rStyle`) and direct `<w:rPr>` in one step without
    /// allocating a throwaway `style_id` string.
    pub fn resolve_run_el(
        &self,
        r_pr_el: Option<ElemRef<'_>>,
        ns: &DocxNs,
        keep_styles: bool,
        in_link: bool,
    ) -> RunProps {
        let Some(el) = r_pr_el else {
            return RunProps::default();
        };
        let mut direct = RunProps::default();
        let mut direct_style_id: Option<&str> = None;
        RunProps::parse_into(el, ns, &mut direct, &mut direct_style_id);
        let Some(style_id) = direct_style_id else {
            return direct;
        };

        let mut out = self.resolve_run_style_only(style_id, keep_styles, in_link);
        out.overlay(&direct);
        out
    }

    /// Resolves run properties for a character style ID (`w:rStyle`) alone.
    pub(crate) fn resolve_run_style_only(
        &self,
        style_id: &str,
        keep_styles: bool,
        in_link: bool,
    ) -> RunProps {
        let mut out = RunProps::default();
        self.with_resolved(style_id, |cached| {
            if let Some(cached) = cached {
                if (!keep_styles || cached.is_verbatim) && !(in_link && cached.is_hyperlink) {
                    out.overlay(&cached.run_props);
                }
                if cached.is_verbatim {
                    out.flags |= RunProps::CODE_CHAR_BIT;
                }
                if cached.is_hyperlink {
                    out.flags |= RunProps::HYPERLINK_BIT;
                }
                if keep_styles {
                    out.style = Some(Arc::clone(&cached.run_style));
                }
            } else {
                if is_code_char_style(style_id) {
                    out.flags |= RunProps::CODE_CHAR_BIT;
                }
                if is_hyperlink_style(style_id) {
                    out.flags |= RunProps::HYPERLINK_BIT;
                }
                if keep_styles {
                    let sid: Arc<str> = Arc::from(style_id);
                    out.style = Some(Arc::new(RunStyle {
                        style_id: Some(Arc::clone(&sid)),
                        style_name: Some(sid),
                        style_names: StyleNames::from_vec(vec![Text::from(style_id)]),
                        ..RunStyle::default()
                    }));
                }
            }
        });
        out
    }

    /// Lightweight character-style classification for zero-arena fast runs
    /// (avoids constructing and dropping `RunProps`).
    pub(crate) fn classify_run_style_fast(
        &self,
        style_id: &str,
        keep_styles: bool,
        in_link: bool,
    ) -> FastRunStyle {
        if keep_styles {
            return FastRunStyle::Other;
        }
        self.with_resolved(style_id, |cached| {
            if let Some(cached) = cached {
                if in_link && cached.is_hyperlink {
                    return if cached.is_verbatim {
                        FastRunStyle::PlainCode
                    } else {
                        FastRunStyle::Plain
                    };
                }
                if cached.is_verbatim
                    && cached.run_props.vert_align().is_none()
                    && !cached.run_props.is_on(RunFlag::Highlight)
                {
                    FastRunStyle::PlainCode
                } else if !cached.is_verbatim && !cached.run_props.has_formatting() {
                    FastRunStyle::Plain
                } else {
                    FastRunStyle::Other
                }
            } else if is_code_char_style(style_id) {
                FastRunStyle::PlainCode
            } else {
                FastRunStyle::Plain
            }
        })
    }
}

/// Fast-path classification of a character style (`w:rStyle`) when `!keep_styles`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FastRunStyle {
    Plain,
    PlainCode,
    Other,
}

/// Returns `true` if a character style name denotes inline code (`Verbatim Char`).
#[inline]
pub fn is_code_char_style(name: &str) -> bool {
    name.eq_ignore_ascii_case("Verbatim Char") || name.eq_ignore_ascii_case("VerbatimChar")
}

/// Strips a case-insensitive heading prefix (`heading `, `heading`, `título `,
/// `überschrift `, `titre `) without allocating a lowercased string.
fn strip_heading_prefix(name: &str) -> Option<&str> {
    if name.len() >= 7 && name.is_char_boundary(7) && name[..7].eq_ignore_ascii_case("heading") {
        let rest = &name[7..];
        return Some(rest.strip_prefix(' ').unwrap_or(rest));
    }
    if name.len() >= 6 && name.is_char_boundary(6) && name[..6].eq_ignore_ascii_case("titre ") {
        return Some(&name[6..]);
    }
    if !name.is_ascii() {
        let lower = name.to_ascii_lowercase();
        if let Some(rest) = lower
            .strip_prefix("título ")
            .or_else(|| lower.strip_prefix("überschrift "))
        {
            return Some(&name[name.len() - rest.len()..]);
        }
    }
    None
}

/// Extracts heading level `1..=6` and optional custom class name from a
/// paragraph's style ancestry.
///
/// Pandoc treats `heading 1`..`heading 6` (and styles derived from them) as
/// `Header 1..=6`. `heading 0` clamps to level 1 with class `Heading-0`.
/// Levels 7+ remain normal paragraphs.
#[inline]
pub fn heading_info(names: &StyleNames) -> Option<(i64, Option<Text>)> {
    let node = names.0.as_deref()?;
    let (level, was_zero) = match node.heading {
        1..=6 => (i64::from(node.heading), false),
        HEADING_ZERO => (1, true),
        _ => return None,
    };

    // If the primary style is a custom style (not standard `heading 1..6`), attach
    // its normalized class name to the Header.
    let is_standard = !was_zero && (1..=6).contains(&node.own_heading);
    let primary = node.name.as_ref();
    let class = if is_standard || primary.is_empty() {
        None
    } else {
        let mut cls = Text::default();
        for ch in primary.chars() {
            cls.push(if ch == ' ' { '-' } else { ch });
        }
        Some(cls)
    };

    Some((level, class))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use weavon_archive::xml::XmlLimits;

    #[test]
    fn lazy_style_resolution_skips_unused_styles_and_shares_deep_base_chains() {
        const CHAIN_DEPTH: usize = 50;
        const UNUSED_STYLES: usize = 4_000;

        let mut xml = String::from(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        );
        // Root heading style plus a 50-deep shared base chain.
        xml.push_str(
            r#"<w:style w:type="paragraph" w:styleId="Base0"><w:name w:val="heading 2"/><w:pPr><w:ind w:left="720"/></w:pPr></w:style>"#,
        );
        for i in 1..CHAIN_DEPTH {
            xml.push_str(&format!(
                r#"<w:style w:type="paragraph" w:styleId="Base{i}"><w:name w:val="Chain {i}"/><w:basedOn w:val="Base{}"/></w:style>"#,
                i - 1
            ));
        }
        // Thousands of unused styles all hanging off the deep base chain.
        for i in 0..UNUSED_STYLES {
            xml.push_str(&format!(
                r#"<w:style w:type="paragraph" w:styleId="Unused{i}"><w:name w:val="Unused {i}"/><w:basedOn w:val="Base{}"/></w:style>"#,
                CHAIN_DEPTH - 1
            ));
        }
        // Two actually referenced styles hanging off the same deep base chain.
        xml.push_str(&format!(
            r#"<w:style w:type="paragraph" w:styleId="UsedA"><w:name w:val="Custom A"/><w:basedOn w:val="Base{}"/></w:style>"#,
            CHAIN_DEPTH - 1
        ));
        xml.push_str(&format!(
            r#"<w:style w:type="paragraph" w:styleId="UsedB"><w:name w:val="Custom B"/><w:basedOn w:val="Base{}"/></w:style>"#,
            CHAIN_DEPTH - 1
        ));
        xml.push_str("</w:styles>");

        let styles_doc =
            CompactDoc::parse_bytes(xml.into_bytes(), &XmlLimits::default()).expect("parse styles");
        let sheet = StyleSheet::parse(&styles_doc);

        // Lazy parse must not eagerly resolve any style.
        assert_eq!(sheet.resolved_count(), 0);
        assert_eq!(sheet.resolution_steps(), 0);

        let p_doc = CompactDoc::parse_bytes(
            br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="UsedA"/></w:pPr></w:p><w:p><w:pPr><w:pStyle w:val="UsedB"/></w:pPr></w:p></w:body></w:document>"#.to_vec(),
            &XmlLimits::default(),
        )
        .expect("parse doc");
        let ns = DocxNs::from_doc(&p_doc);
        let body = ns.w_child(p_doc.root(), "body").expect("body");
        let paras: Vec<_> = ns.w_children(body, "p").collect();

        let (props_a, names_a, _) = sheet.resolve_para_el(ns.w_child(paras[0], "pPr"), &ns);
        assert_eq!(props_a.style_indent_left, 720);
        assert_eq!(heading_info(&names_a), Some((2, Some("Custom-A".into()))));
        assert_eq!(sheet.resolved_count(), CHAIN_DEPTH + 1);
        assert_eq!(sheet.resolution_steps(), CHAIN_DEPTH + 1);

        // Resolving UsedB reuses the cached Base49 chain in a single step!
        let (props_b, names_b, _) = sheet.resolve_para_el(ns.w_child(paras[1], "pPr"), &ns);
        assert_eq!(props_b.style_indent_left, 720);
        assert_eq!(heading_info(&names_b), Some((2, Some("Custom-B".into()))));
        assert_eq!(sheet.resolved_count(), CHAIN_DEPTH + 2);
        assert_eq!(sheet.resolution_steps(), CHAIN_DEPTH + 2);

        // Verify the parent tail Arc is physically shared between UsedA and UsedB.
        let tail_a = names_a
            .0
            .as_ref()
            .and_then(|n| n.parent.as_ref())
            .expect("UsedA parent");
        let tail_b = names_b
            .0
            .as_ref()
            .and_then(|n| n.parent.as_ref())
            .expect("UsedB parent");
        assert!(Arc::ptr_eq(tail_a, tail_b));
    }

    #[test]
    fn cyclic_and_budget_capped_styles_remain_safe_and_accurate() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="paragraph" w:styleId="A"><w:name w:val="Style A"/><w:basedOn w:val="B"/><w:pPr><w:ind w:left="100"/></w:pPr></w:style>
            <w:style w:type="paragraph" w:styleId="B"><w:name w:val="Style B"/><w:basedOn w:val="A"/><w:pPr><w:ind w:left="200"/></w:pPr></w:style>
        </w:styles>"#;
        let styles_doc = CompactDoc::parse_bytes(xml.as_bytes().to_vec(), &XmlLimits::default())
            .expect("parse cyclic styles");
        let sheet = StyleSheet::parse_with_budget(&styles_doc, 10, 10);

        let doc = CompactDoc::parse_bytes(
            br#"<w:doc xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:pPr><w:pStyle w:val="A"/></w:pPr><w:pPr><w:pStyle w:val="B"/></w:pPr></w:doc>"#.to_vec(),
            &XmlLimits::default(),
        )
        .expect("parse doc");
        let ns = DocxNs::from_doc(&doc);
        let pprs: Vec<_> = ns.w_children(doc.root(), "pPr").collect();

        let (pa, na, _) = sheet.resolve_para_el(Some(pprs[0]), &ns);
        let (pb, nb, _) = sheet.resolve_para_el(Some(pprs[1]), &ns);
        assert_eq!(pa.style_indent_left, 100);
        assert_eq!(na.iter().collect::<Vec<_>>(), vec!["Style A", "Style B"]);
        assert_eq!(pb.style_indent_left, 200);
        assert_eq!(nb.iter().collect::<Vec<_>>(), vec!["Style B", "Style A"]);
        assert!(sheet.resolution_steps() <= 10);
    }

    #[test]
    fn single_slot_cache_budget_resolves_child_style_deterministically() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="paragraph" w:styleId="Parent">
                <w:name w:val="Parent"/>
                <w:pPr><w:ind w:left="720"/></w:pPr>
            </w:style>
            <w:style w:type="paragraph" w:styleId="Child">
                <w:name w:val="Child"/>
                <w:basedOn w:val="Parent"/>
            </w:style>
            <w:style w:type="paragraph" w:styleId="Other">
                <w:name w:val="Other"/>
                <w:basedOn w:val="Parent"/>
                <w:pPr><w:ind w:left="360"/></w:pPr>
            </w:style>
        </w:styles>"#;
        let styles_doc = CompactDoc::parse_bytes(xml.as_bytes().to_vec(), &XmlLimits::default())
            .expect("parse styles");
        let sheet = StyleSheet::parse_with_budget(&styles_doc, 100, 1);

        let doc = CompactDoc::parse_bytes(
            br#"<w:doc xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:pPr><w:pStyle w:val="Child"/></w:pPr>
                <w:pPr><w:pStyle w:val="Child"/></w:pPr>
                <w:pPr><w:pStyle w:val="Other"/></w:pPr>
                <w:pPr><w:pStyle w:val="Other"/></w:pPr>
            </w:doc>"#
                .to_vec(),
            &XmlLimits::default(),
        )
        .expect("parse doc");
        let ns = DocxNs::from_doc(&doc);
        let pprs: Vec<_> = ns.w_children(doc.root(), "pPr").collect();

        let (p1, n1, _) = sheet.resolve_para_el(Some(pprs[0]), &ns);
        let (p2, n2, _) = sheet.resolve_para_el(Some(pprs[1]), &ns);
        assert_eq!(p1.style_indent_left, 720);
        assert_eq!(p1, p2);
        assert_eq!(n1.iter().collect::<Vec<_>>(), vec!["Child", "Parent"]);
        assert_eq!(n2.iter().collect::<Vec<_>>(), vec!["Child", "Parent"]);
        assert_eq!(sheet.resolved_count(), 1);

        // Once the 1-slot cache is full, subsequent uncached styles also resolve
        // deterministically across repeated lookups.
        let (o1, on1, _) = sheet.resolve_para_el(Some(pprs[2]), &ns);
        let (o2, on2, _) = sheet.resolve_para_el(Some(pprs[3]), &ns);
        assert_eq!(o1, o2);
        assert_eq!(o1.style_indent_left, 360);
        assert_eq!(
            on1.iter().collect::<Vec<_>>(),
            on2.iter().collect::<Vec<_>>()
        );
    }
}

#[cfg(test)]
impl RunProps {
    pub(super) fn with_flag(mut self, flag: RunFlag, value: Option<bool>) -> Self {
        self.set(flag, value);
        self
    }

    pub(super) fn with_style(mut self, name: Option<&str>, names: StyleNames) -> Self {
        if names.is_code_char() {
            self.flags |= Self::CODE_CHAR_BIT;
        }
        if names.is_hyperlink() {
            self.flags |= Self::HYPERLINK_BIT;
        }
        if name.is_some() || names.first().is_some() {
            let style = Arc::make_mut(self.style.get_or_insert_default());
            style.style_name = name.map(Arc::from);
            style.style_names = names;
        }
        self
    }

    pub(super) fn with_align(mut self, align: Option<VertAlign>) -> Self {
        self.set_align(align);
        self
    }
}

#[cfg(test)]
#[test]
fn run_properties_fit_in_a_small_record() {
    assert!(std::mem::size_of::<RunProps>() <= 24);
    #[cfg(target_pointer_width = "64")]
    assert_eq!(std::mem::size_of::<RunProps>(), 16);
}
