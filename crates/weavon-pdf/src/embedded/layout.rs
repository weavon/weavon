//! The page layout of the embedded engine.
//!
//! The layout walks the AST one time. It wraps text at the line break
//! opportunities of UAX #14 with the shaped widths of the embedded fonts,
//! orders each line with the bidirectional algorithm, and writes PDF
//! drawing operators for each page. Each run style is interned once in a
//! style table, and the text pieces hold a compact [`StyleId`]. Each
//! page has a background layer and a foreground layer: fills such as code
//! boxes and callouts go to the background, and text goes to the
//! foreground, so text is always on top.
//!
//! Each piece of foreground content goes into a marked-content sequence of
//! a structure element (see the `tags` module). The background layer is
//! artifact content.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::slice;
use weavon_ast::SortCold as _;

use weavon_ast::callout::{Callout, CalloutKind};
use weavon_ast::diff::{DELETION_CLASS, INSERTION_CLASS};
use weavon_ast::{
    Alignment, Attr, Block, ColWidth, Inline, ListAttributes, ListNumberDelim, ListNumberStyle,
    MathType, MetaValue, QuoteType, Row, Table, Target,
};
use weavon_core::shared::{
    sha256_hex, str_from, str_range, str_to, stringify, stringify_blocks, stringify_meta,
    text_owned,
};
use weavon_core::{CaptionPosition, Context, Diagnostic};

use crate::{PdfResult as Result, pdf_err};
use weavon_font::{
    Direction, LineBreakStrictness, WordBreak, line_break_opportunities_with, normalize_nfc,
    paragraph_direction, reorder_bidi,
};
use weavon_highlight::{
    Color as HlColor, HighlightError, Registry as HighlightRegistry, SourceLine,
    Style as HighlightStyle, TokenType,
};
use weavon_math::layout::DisplayList;
use weavon_vector::{
    Fill as VecFill, MAX_PDF_OPS_BYTES, Paint, PdfTextEmitter, Stroke as VecStroke, TextAnchor,
    TextChunk, TextItem, emit_pdf_with_gstates_bounded, sample_gradient_stops,
};

use super::cjk::{self, EmphasisPosition, EmphasisStyle, TextAutospace, TextSpacingTrim};
use super::css::{
    self, AlignItems, BoxRule, BreakAfter, BreakBefore, BreakInside, ContentItem, CounterStyle,
    Display, FlexBasis, FlexDirection, FlexWrap, FontFamily, JustifyContent, LeaderKind,
    LinkPseudoPos, MarginBoxPos, MarginBoxRule, PageGroup, PageRules, Sheet, StringPolicy,
    VerticalAlign,
};
use super::font::{Font, Fonts, Rgb};
use super::hyphen::{self, HyphenLang, Hyphens};
use super::image::{Form, Image, ImageStore, fit, requested_size};
use super::inline_html::{self, Event, Tag};
use super::knuth_plass::{self, BreakConfig};
use super::latex_boundary::{self, Macros, Tex};
use super::math::{self, tex_to_text};
use super::page_import;
use super::parse_points;
use super::pdf::{
    cat_u, cat_u2, cat_us, cat2, cat3, concat_parts, push_i64, push_num, push_parts, push_pdf_op,
    push_rect, push_u64, text_string,
};
use super::presets::PdfFallbackMode;
use super::tags::{Mark, StructTree, Tagger};
use super::{DocInfo, MAX_EMBEDDED_MAX_PAGES};

pub(super) const TEXT: Rgb = [0.1, 0.1, 0.12];
pub(super) const HEADING: Rgb = [0.06, 0.08, 0.12];
const MUTED: Rgb = [0.42, 0.45, 0.5];
const LINK: Rgb = [0.08, 0.34, 0.68];
const INSERTED: Rgb = [0.0, 0.47, 0.2];
const DELETED: Rgb = [0.74, 0.07, 0.2];
const QUOTE_BAR: Rgb = [0.75, 0.78, 0.82];
const CODE_FILL: Rgb = [0.95, 0.96, 0.97];
const CODE_BORDER: Rgb = [0.84, 0.86, 0.89];
const CODE_TEXT: Rgb = [0.14, 0.16, 0.2];
const PILL: Rgb = [0.92, 0.93, 0.95];
const MARK: Rgb = [1.0, 0.95, 0.55];
const TABLE_HEAD: Rgb = [0.92, 0.94, 0.97];
const GRID: Rgb = [0.8, 0.82, 0.85];
const RULE: Rgb = [0.78, 0.8, 0.83];

/// Heading sizes for an 11 pt body. Other body sizes scale them.
pub(super) const HEADING_SIZES: [f64; 6] = [22.0, 17.0, 14.0, 12.5, 11.5, 11.0];

/// The most raw HTML tag names in the warning.
const MAX_SHOWN_TAGS: usize = 8;

/// The narrowest content width that an indent leaves.
const MIN_WIDTH: f64 = 72.0;

/// The default horizontal gap between side-by-side fenced-div columns, in points.
const DEFAULT_COLUMN_GAP: f64 = 14.0;

/// The narrowest width of one side-by-side fenced-div column, in points.
const MIN_COLUMN_WIDTH: f64 = 36.0;

/// The narrowest item body width beside a list marker before stacking the
/// marker above its body.
const MIN_LIST_BODY_WIDTH: f64 = 36.0;

/// The page geometry and the text settings of one layout.
pub(super) struct Settings {
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) margin: f64,
    pub(super) font_size: f64,
    pub(super) line_height: f64,
    pub(super) page_numbers: bool,
    pub(super) max_pages: usize,
    /// The body columns: 1 or 2.
    pub(super) columns: usize,
    /// The left and right header texts.
    pub(super) header: [Option<String>; 2],
    /// The left and right footer texts.
    pub(super) footer: [Option<String>; 2],
    pub(super) headings: [HeadingStyle; 6],
    /// The body text color.
    pub(super) color: Rgb,
    /// The deepest heading level that starts a new page, or 0.
    pub(super) heading_break: usize,
    pub(super) fallback: PdfFallbackMode,
    /// The `\newcommand` macros for math.
    pub(super) macros: Macros,
    /// The LaTeX header includes, for fragments.
    pub(super) preamble: String,
    /// PDF/A is active, so the images must fit the sRGB output intent.
    pub(super) pdfa: bool,
    /// Horizontal alignment of body paragraphs.
    pub(super) text_align: Align,
    /// Explicit document base direction (`dir: rtl` / `dir: ltr` or CSS `direction`).
    pub(super) dir: Option<Direction>,
    /// Hyphenation policy (`none`, `manual`, `auto`).
    pub(super) hyphens: Hyphens,
    /// Document hyphenation language resolved from BCP-47 `lang`.
    pub(super) lang: Option<HyphenLang>,
    /// Localized heading for the endnotes section (`None` defaults to `"Notes"`).
    pub(super) notes_title: Option<String>,
    /// Optical margin alignment (hanging punctuation).
    pub(super) protrusion: bool,
    /// Bounded subtle horizontal glyph expansion (`Tz` in 98..=102).
    pub(super) expansion: bool,
    /// Automatic CJK–Latin and CJK–digit spacing policy (`text-autospace`).
    pub(super) text_autospace: TextAutospace,
    /// Fullwidth CJK punctuation compression and line-edge trimming (`text-spacing-trim`).
    pub(super) text_spacing_trim: TextSpacingTrim,
    /// CJK kinsoku strictness (`line-break`).
    pub(super) line_break: LineBreakStrictness,
    /// CJK / Hangul word-breaking mode (`word-break`).
    pub(super) word_break: WordBreak,
    /// First-line paragraph indentation in points (`text-indent`).
    pub(super) text_indent: f64,
    /// Optional document/paragraph default CJK emphasis marks (`text-emphasis`).
    pub(super) text_emphasis: Option<EmphasisStyle>,
    /// Parsed CSS style sheet (including `@page`, margin boxes, breaks, flexbox).
    pub(super) sheet: Sheet,
    /// Render a Table of Contents block.
    pub(super) table_of_contents: bool,
    /// Maximum heading level included in the Table of Contents (1..=6).
    pub(super) toc_depth: usize,
    /// Prefix headings with section numbers.
    pub(super) number_sections: bool,
    /// Section numbering offsets per heading level.
    pub(super) number_offset: Vec<i64>,
    /// Position of table captions (`CaptionAbove` or `CaptionBelow`).
    pub(super) table_caption_position: CaptionPosition,
    /// Position of figure captions (`CaptionAbove` or `CaptionBelow`).
    pub(super) figure_caption_position: CaptionPosition,
    /// Render a List of Figures when figures exist.
    pub(super) list_of_figures: bool,
    /// Render a List of Tables when captioned tables exist.
    pub(super) list_of_tables: bool,
    /// Number of external pages prepended before the generated body pages.
    pub(super) prepend_pages: usize,
    /// Number of external pages appended after the generated body pages.
    pub(super) append_pages: usize,
    /// `true` when Bates numbering stamps are overlaid on every page.
    pub(super) has_bates: bool,
    /// Resolved syntax highlighting theme (`None` disables syntax highlighting).
    pub(super) highlight_style: Option<HighlightStyle>,
    /// Custom syntax registry when `--syntax-definition` files are provided;
    /// `None` uses [`HighlightRegistry::embedded`] lazily.
    pub(super) highlight_registry: Option<HighlightRegistry>,
}

/// Resolved dimensions and four-sided margins of one page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PageGeom {
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) top: f64,
    pub(super) right: f64,
    pub(super) bottom: f64,
    pub(super) left: f64,
}

/// The page names of each page of a document, sorted by page index.
///
/// A page takes the name of the first `page` property that starts inside it.
/// A page without an entry keeps the name of the page before it, so the name
/// carries on until another `page` property starts a new group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PageNames(Vec<(usize, String)>);

impl PageNames {
    /// The page name of 0-based `page_index`.
    pub(super) fn name(&self, page_index: usize) -> Option<&str> {
        match self.0.binary_search_by_key(&page_index, |(p, _)| *p) {
            Ok(i) => self.0.get(i).map(|(_, n)| n.as_str()),
            Err(0) => None,
            Err(i) => self.0.get(i - 1).map(|(_, n)| n.as_str()),
        }
    }

    /// The first name set on a page wins. A name that the page already
    /// carries on from the page before it is not recorded again.
    fn start(&mut self, page_index: usize, name: &str) {
        let before = self.0.partition_point(|(p, _)| *p <= page_index);
        let previous = before.checked_sub(1).and_then(|i| self.0.get(i));
        if previous.is_some_and(|(p, n)| *p == page_index || n == name) {
            return;
        }
        self.0.insert(before, (page_index, name.to_owned()));
    }

    /// The page of the earliest entry in the run of entries that share the
    /// name of `page_index`.
    fn group_start(&self, page_index: usize) -> usize {
        let mut at = self.0.partition_point(|(p, _)| *p <= page_index);
        let Some(last) = at.checked_sub(1) else {
            return page_index;
        };
        at = last;
        while let Some(previous) = at.checked_sub(1) {
            if self.0.get(previous).map(|(_, n)| n) != self.0.get(at).map(|(_, n)| n) {
                break;
            }
            at = previous;
        }
        self.0.get(at).map_or(page_index, |(p, _)| *p)
    }

    /// The 1-based position of `page_index` inside its named group.
    ///
    /// A page without a name is its own group, so every unnamed page counts
    /// from one.
    pub(super) fn group_position(&self, page_index: usize) -> usize {
        match self.name(page_index) {
            Some(_) => page_index - self.group_start(page_index) + 1,
            None => 1,
        }
    }

    /// The pages of the named group of `page_index`, up to the next name or
    /// the last page.
    pub(super) fn group_len(&self, page_index: usize, count: usize) -> Option<usize> {
        let name = self.name(page_index)?;
        let after = self.0.partition_point(|(p, _)| *p <= page_index);
        let end = self
            .0
            .get(after..)
            .and_then(|rest| rest.iter().find(|(_, n)| n != name))
            .map_or(count, |(p, _)| (*p).min(count));
        Some(end.saturating_sub(self.group_start(page_index)))
    }

    fn group(&self, page_index: usize) -> PageGroup<'_> {
        PageGroup {
            name: self.name(page_index),
            position: self.group_position(page_index),
        }
    }
}

/// The printed number of each page, from `counter-reset: page` rules.
///
/// The page counter counts up from 1. The first page of a named group takes
/// the `counter-reset: page N` value of its `@page` rules, and the pages
/// after it count on from there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct PageCounter(Vec<u64>);

impl PageCounter {
    fn compute(rules: &PageRules, names: &PageNames, count: usize) -> Self {
        let mut values = Vec::with_capacity(count);
        for page_index in 0..count {
            let group = names.group(page_index);
            // The reset of a named group applies to its first page only.
            let named_start = group.name.filter(|_| group.position == 1).and_then(|name| {
                rules
                    .named_rule(name)
                    .and_then(|rule| rule.first.page_counter_start)
                    .map(|start| (Some(name), start))
            });
            let first_page_start = (page_index == 0)
                .then_some(rules.first.page_counter_start)
                .flatten()
                .map(|start| (None, start));
            let value = match named_start.or(first_page_start) {
                Some((_, start)) => start,
                None => values
                    .last()
                    .map_or(1, |previous: &u64| previous.saturating_add(1)),
            };
            values.push(value);
        }
        PageCounter(values)
    }

    fn get(&self, page_index: usize) -> u64 {
        self.0.get(page_index).copied().unwrap_or(1)
    }
}

impl Settings {
    /// Resolves the geometry for 0-based `page_index`, applying `@page`,
    /// `@page :left` / `@page :right`, `@page :first`, and named page rules
    /// while preserving at least a 72 pt content box.
    pub(super) fn page_geom(&self, page_index: usize, names: &PageNames) -> PageGeom {
        let mut width = self.width;
        let mut height = self.height;
        let dims = self
            .sheet
            .page
            .page_dims(page_index, names.group(page_index));
        if let Some(size) = dims.size {
            let (rw, rh) = size.dimensions();
            if rw.is_finite()
                && (72.0..=14_400.0).contains(&rw)
                && rh.is_finite()
                && (72.0..=14_400.0).contains(&rh)
            {
                width = rw;
                height = rh;
            }
        }
        let mut top = dims.margin_top.unwrap_or(self.margin);
        let mut right = dims.margin_right.unwrap_or(self.margin);
        let mut bottom = dims.margin_bottom.unwrap_or(self.margin);
        let mut left = dims.margin_left.unwrap_or(self.margin);
        if !left.is_finite()
            || !right.is_finite()
            || left < 0.0
            || right < 0.0
            || width - left - right < 72.0
        {
            let fallback = self.margin.min(((width - 72.0) * 0.5).max(0.0));
            left = fallback;
            right = fallback;
        }
        if !top.is_finite()
            || !bottom.is_finite()
            || top < 0.0
            || bottom < 0.0
            || height - top - bottom < 72.0
        {
            let fallback = self.margin.min(((height - 72.0) * 0.5).max(0.0));
            top = fallback;
            bottom = fallback;
        }
        PageGeom {
            width,
            height,
            top,
            right,
            bottom,
            left,
        }
    }
}

/// The style of one heading level.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct HeadingStyle {
    pub(super) size: f64,
    /// The line height as a multiple of the size.
    pub(super) line_height: f64,
    /// The space before and after, in points.
    pub(super) before: f64,
    pub(super) after: f64,
    pub(super) color: Rgb,
    pub(super) family: Option<FontFamily>,
    pub(super) align: Align,
    pub(super) break_before: Option<BreakBefore>,
    pub(super) break_after: Option<BreakAfter>,
    pub(super) string_set: Option<String>,
}

/// The pages and the navigation data of a finished layout.
pub(super) struct Rendered {
    pub(super) width: f64,
    pub(super) height: f64,
    /// Dimensions `(width, height)` for each page in points.
    pub(super) page_sizes: Vec<(f64, f64)>,
    /// One content stream for each page.
    pub(super) pages: Vec<String>,
    pub(super) annots: Vec<Annot>,
    pub(super) outlines: Vec<Outline>,
    /// Named destinations `(name, page_index, x, y)` sorted by name for `/Names /Dests`.
    pub(super) named_dests: Vec<(String, usize, f64, f64)>,
    /// The images, in the order of their XObject names `/Im1`, `/Im2`, ...
    pub(super) images: Vec<Image>,
    pub(super) tree: StructTree,
    /// The fonts with their used glyphs.
    pub(super) fonts: Fonts,
}

/// A link area on a page.
pub(super) struct Annot {
    pub(super) page: usize,
    pub(super) rect: [f64; 4],
    pub(super) action: Action,
    /// The text of the link, for the `/Contents` entry.
    pub(super) contents: String,
    /// The `/Link` structure element of the annotation.
    pub(super) elem: Option<usize>,
}

/// The target of a link area.
pub(super) enum Action {
    Uri(String),
    Dest { page: usize, x: f64, y: f64 },
}

/// One heading in the outline.
pub(super) struct Outline {
    pub(super) level: usize,
    pub(super) title: String,
    pub(super) page: usize,
    pub(super) x: f64,
    pub(super) y: f64,
}

/// The style of a run of text. The layout interns each style once.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RunStyle {
    pub(super) size: f64,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) mono: bool,
    /// The face that a CSS `font-family` name selected, or `None` for the
    /// bundled faces. See [`Fonts::resolve_family`].
    pub(super) family: Option<usize>,
    pub(super) caps: bool,
    pub(super) color: Rgb,
    pub(super) underline: bool,
    pub(super) strike: bool,
    /// A fill behind the text, for code and marked text.
    pub(super) bg: Option<Rgb>,
    /// The size factor of superscript and subscript text.
    pub(super) scale: f64,
    /// The baseline shift, as a fraction of `size`.
    pub(super) rise: f64,
    pub(super) link: Option<usize>,
    /// Optional CJK emphasis mark style (`text-emphasis`).
    pub(super) emphasis: Option<EmphasisStyle>,
    /// The CJK chain that the run of CJK text of this style selected. See
    /// [`Fonts::cjk_run_font`].
    pub(super) cjk: u16,
}

impl RunStyle {
    /// The bundled font of this style. A style with a `font-family` face
    /// keeps its bundled font for the fallback and for the CJK chains; see
    /// [`Fonts::family_face`] for the face itself.
    pub(super) fn font(&self) -> Font {
        Font::pick(self.bold, self.italic, self.mono).with_cjk(self.cjk)
    }

    pub(super) fn font_size(&self) -> f64 {
        self.size * self.scale * if self.caps { 0.85 } else { 1.0 }
    }

    /// The bits of each field, for the intern table.
    fn key(&self) -> [u64; 15] {
        let flags = u64::from(self.bold)
            | u64::from(self.italic) << 1
            | u64::from(self.mono) << 2
            | u64::from(self.caps) << 3
            | u64::from(self.underline) << 4
            | u64::from(self.strike) << 5
            | u64::from(self.cjk) << 6
            | u64::from(self.family.unwrap_or(u16::MAX as usize) as u16) << 22;
        let bg = self.bg.map_or([u64::MAX; 3], |c| c.map(f64::to_bits));
        let em = EmphasisStyle::key_words(self.emphasis);
        [
            self.size.to_bits(),
            flags,
            self.color[0].to_bits(),
            self.color[1].to_bits(),
            self.color[2].to_bits(),
            bg[0],
            bg[1],
            bg[2],
            self.scale.to_bits(),
            self.rise.to_bits(),
            self.link.map_or(u64::MAX, |link| link as u64),
            em[0],
            em[1],
            em[2],
            em[3],
        ]
    }
}

/// The index of an interned [`RunStyle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct StyleId(u16);

/// The fonts and the interned run styles of one layout.
pub(super) struct Typeset {
    fonts: Fonts,
    styles: Vec<RunStyle>,
    index: Vec<([u64; 15], StyleId)>,
}

impl Typeset {
    #[cfg(test)]
    pub(super) fn new(fonts: Fonts) -> Self {
        Self {
            fonts,
            styles: Vec::new(),
            index: Vec::new(),
        }
    }

    pub(super) fn intern(&mut self, style: &RunStyle) -> Result<StyleId> {
        let key = style.key();
        match self.index.binary_search_by_key(&key, |&(k, _)| k) {
            Ok(i) => Ok(self.index[i].1),
            Err(i) => {
                let id = u16::try_from(self.styles.len())
                    .map(StyleId)
                    .map_err(|_| pdf_err("The document has too many different text styles."))?;
                self.styles.push(style.clone());
                self.index.insert(i, (key, id));
                Ok(id)
            }
        }
    }

    #[inline(never)]
    pub(super) fn style(&self, id: StyleId) -> &RunStyle {
        &self.styles[usize::from(id.0)]
    }

    #[inline(never)]
    pub(super) fn measure(&mut self, text: &str, id: StyleId) -> f64 {
        let Some(style) = self.styles.get(usize::from(id.0)) else {
            return 0.0;
        };
        let (font, size, family) = (style.font(), style.font_size(), style.family);
        self.fonts.measure_face(text, family, font) * size
    }

    #[inline(never)]
    pub(super) fn measure_prefer_cjk(&mut self, text: &str, id: StyleId) -> f64 {
        let Some(style) = self.styles.get(usize::from(id.0)) else {
            return 0.0;
        };
        let (font, size, family) = (style.font(), style.font_size(), style.family);
        self.fonts.measure_face_prefer_cjk(text, family, font) * size
    }

    #[inline(never)]
    pub(super) fn measure_uncached(&self, text: &str, id: StyleId) -> f64 {
        let Some(style) = self.styles.get(usize::from(id.0)) else {
            return 0.0;
        };
        let (font, size) = (style.font(), style.font_size());
        self.fonts.extent(text, font).width * size
    }

    pub(super) fn fonts_mut(&mut self) -> &mut Fonts {
        &mut self.fonts
    }
}

/// One Unicode ballot box drawn natively as PDF vector graphics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Checkbox {
    /// U+2610 BALLOT BOX `☐`.
    Unchecked,
    /// U+2611 BALLOT BOX WITH CHECK `☑`.
    Checked,
    /// U+2612 BALLOT BOX WITH X `☒`.
    Crossed,
}

impl Checkbox {
    fn from_char(c: char) -> Option<Self> {
        match c {
            '\u{2610}' => Some(Checkbox::Unchecked),
            '\u{2611}' => Some(Checkbox::Checked),
            '\u{2612}' => Some(Checkbox::Crossed),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Checkbox::Unchecked => "\u{2610}",
            Checkbox::Checked => "\u{2611}",
            Checkbox::Crossed => "\u{2612}",
        }
    }

    /// The side length of the stroked square box for font size `size`.
    fn box_size(size: f64) -> f64 {
        size * 0.72
    }

    /// The horizontal advance width of an inline checkbox for font size `size`.
    pub(super) fn advance(size: f64) -> f64 {
        size * 0.86
    }
}

/// An East Asian ruby annotation (`<ruby>base<rt>annotation</rt></ruby>`).
#[derive(Clone, Debug)]
pub(super) struct RubyPiece {
    pub(super) base: String,
    pub(super) annotation: String,
    pub(super) style: StyleId,
    pub(super) base_width: f64,
    pub(super) ruby_width: f64,
    pub(super) width: f64,
    pub(super) ruby_size: f64,
    /// JLReq §3.3.3 overhang into preceding kana/punctuation (points, `<= 0.5 * ruby_size`).
    pub(super) left_overhang: f64,
    /// JLReq §3.3.3 overhang into following kana/punctuation (points, `<= 0.5 * ruby_size`).
    pub(super) right_overhang: f64,
}

pub(super) enum Piece {
    Text(String, StyleId),
    Space(StyleId),
    /// A line break opportunity without a space.
    Soft,
    Break,
    Anchor(String),
    Image(ImagePiece),
    Math(MathPiece),
    Checkbox(Checkbox, StyleId),
    Ruby(RubyPiece),
    /// The page number at the end of a table of contents entry. A `leader()`
    /// fills the gap from the label to this piece, and the piece sits at the
    /// right edge of its line.
    TocPage(String, StyleId, LeaderKind),
}

/// An image in a text flow, at the size that its attributes ask for.
pub(super) struct ImagePiece {
    pub(super) index: usize,
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) alt: String,
    pub(super) style: StyleId,
    /// The font size of the text around the image.
    pub(super) size: f64,
    pub(super) align: Option<VerticalAlign>,
    /// The baseline that the image states for itself, in points above its
    /// bottom edge at the natural size. An SVG image carries one when its
    /// root element sets `vertical-align`.
    pub(super) baseline: Option<f64>,
}

impl ImagePiece {
    /// The baseline that the image states for itself when it is drawn
    /// `height` tall.
    pub(super) fn baseline_at(&self, height: f64) -> Option<f64> {
        self.baseline
            .map(|baseline| baseline * height / self.height.max(0.01))
    }

    pub(super) fn inline_cap(&self) -> f64 {
        if self.align.is_some() || self.baseline.is_some() {
            f64::INFINITY
        } else {
            self.size * INLINE_IMAGE_CAP
        }
    }
}

const INLINE_IMAGE_CAP: f64 = 1.15;
const FONT_ASCENT: f64 = 0.78;
const FONT_DESCENT: f64 = 0.22;
const IMAGE_BASELINE_DROP: f64 = 0.2;
const HALF_X_HEIGHT: f64 = 0.25;

impl SegImage {
    fn edges(&self, base: f64, line_height: f64) -> (f64, f64) {
        let half_leading = (line_height - base) / 2.0;
        let height = self.height;
        let align = self.align.unwrap_or(VerticalAlign::Baseline);
        let bottom = match align {
            VerticalAlign::Baseline => match self.baseline {
                Some(baseline) => -baseline,
                None => -IMAGE_BASELINE_DROP * base,
            },
            VerticalAlign::Middle => HALF_X_HEIGHT * base - height / 2.0,
            VerticalAlign::Top => half_leading + FONT_ASCENT * base - height,
            VerticalAlign::TextTop => FONT_ASCENT * base - height,
            VerticalAlign::Bottom => -half_leading - FONT_DESCENT * base,
            VerticalAlign::TextBottom => -FONT_DESCENT * base,
            VerticalAlign::Length(_) | VerticalAlign::Em(_) | VerticalAlign::LineHeight(_) => {
                -IMAGE_BASELINE_DROP * base + align.shift(base, line_height)
            }
        };
        (bottom, bottom + height)
    }
}

/// A laid-out formula in a text flow, in points.
#[derive(Clone, Copy)]
pub(super) struct MathPiece {
    pub(super) index: usize,
    pub(super) width: f64,
    pub(super) ascent: f64,
    pub(super) descent: f64,
    pub(super) display: bool,
    pub(super) style: StyleId,
}

/// A formula of the document.
struct Formula {
    list: DisplayList,
    tex: String,
    display: bool,
}

/// An image in a line: its index, its height and its alt text.
#[derive(Clone)]
pub(super) struct SegImage {
    pub(super) index: usize,
    pub(super) height: f64,
    pub(super) alt: String,
    pub(super) align: Option<VerticalAlign>,
    /// The baseline that the image states for itself, in points above its
    /// bottom edge.
    pub(super) baseline: Option<f64>,
}

/// A box in a line instead of text.
#[derive(Clone)]
pub(super) enum SegBox {
    Image(SegImage),
    Math(MathPiece),
    Checkbox(Checkbox),
    Ruby(RubyPiece),
}

#[derive(Clone)]
pub(super) struct Seg {
    pub(super) text: String,
    pub(super) style: StyleId,
    pub(super) width: f64,
    /// Natural font advance width in points (equals `width` unless leading or
    /// trailing blank side-bearing of a fullwidth CJK punctuation glyph was trimmed).
    pub(super) raw_width: f64,
    /// Visual x-origin offset in points (negative when leading punctuation
    /// side-bearing is trimmed).
    pub(super) lead_shift: f64,
    /// Extra horizontal advance added after this segment (e.g. justified glue).
    pub(super) extra_advance: f64,
    /// Whether bounded horizontal glyph scaling (`Tz`) applies to this segment.
    pub(super) expandable: bool,
    pub(super) boxed: Option<SegBox>,
    /// `true` when this segment is a discretionary line-break hyphen that draws
    /// `-` visually while mapping to `U+00AD` via `/ActualText` (ISO 32000-1
    /// §14.8.2.2.3).
    pub(super) discretionary_hyphen: bool,
    /// `true` for CJK atoms in a CJK paragraph so shared marks (`——`, `……`,
    /// `“”`, `‘’`, `·`) resolve from the CJK fallback face before Latin faces.
    pub(super) prefer_cjk_font: bool,
}

impl Seg {
    pub(super) fn text(text: String, style: StyleId, ts: &mut Typeset) -> Self {
        let expandable = !ts.style(style).mono;
        let width = ts.measure(&text, style);
        Seg {
            width,
            raw_width: width,
            lead_shift: 0.0,
            text,
            style,
            extra_advance: 0.0,
            expandable,
            boxed: None,
            discretionary_hyphen: false,
            prefer_cjk_font: false,
        }
    }

    pub(super) fn discretionary_hyphen(style: StyleId, ts: &mut Typeset) -> Self {
        let expandable = !ts.style(style).mono;
        let width = ts.measure("-", style);
        Seg {
            width,
            raw_width: width,
            lead_shift: 0.0,
            text: "-".to_owned(),
            style,
            extra_advance: 0.0,
            expandable,
            boxed: None,
            discretionary_hyphen: true,
            prefer_cjk_font: false,
        }
    }

    /// Builds the fill of a table of contents leader. Dots repeat while their
    /// natural width stays within `target`.
    fn leader(kind: LeaderKind, style: StyleId, target: f64, ts: &mut Typeset) -> Self {
        let text = match kind {
            LeaderKind::Dots => {
                let dot = ts.measure(".", style);
                let count = if dot > 0.0 {
                    ((target / dot).floor() as usize).max(1)
                } else {
                    1
                };
                ".".repeat(count)
            }
            LeaderKind::Space => " ".to_owned(),
        };
        let mut seg = Seg::text(text, style, ts);
        seg.expandable = false;
        seg
    }

    pub(super) fn checkbox(kind: Checkbox, style: StyleId, ts: &Typeset) -> Self {
        let size = ts.style(style).font_size();
        Self::checkbox_with_width(kind, style, Checkbox::advance(size))
    }

    pub(super) fn checkbox_with_width(kind: Checkbox, style: StyleId, width: f64) -> Self {
        Seg {
            text: String::new(),
            style,
            width,
            raw_width: width,
            lead_shift: 0.0,
            extra_advance: 0.0,
            expandable: false,
            boxed: Some(SegBox::Checkbox(kind)),
            discretionary_hyphen: false,
            prefer_cjk_font: false,
        }
    }
}

#[derive(Clone)]
pub(super) struct Line {
    pub(super) segs: Vec<Seg>,
    pub(super) width: f64,
    pub(super) anchors: Vec<String>,
    /// Left optical margin protrusion shift (in points, >= 0).
    pub(super) left_protrusion: f64,
    /// First-line indentation in points (`text-indent`, >= 0).
    pub(super) indent: f64,
    /// PDF horizontal text scaling percentage (`Tz`), 100.0 when unscaled.
    pub(super) tz: f64,
    /// `true` when spaces or CJK glues were justified across the full line width.
    pub(super) justified: bool,
    /// `true` when CJK autospace, punctuation trimming, or CJK justification
    /// adjustments are present on this line.
    pub(super) has_cjk_spacing: bool,
    /// `true` when this line ended at an explicit `Piece::Break`.
    pub(super) hard_break_after: bool,
    /// `true` when this line wrapped at a non-space break (discretionary hyphen,
    /// explicit hyphen, soft break, or character break).
    pub(super) join_without_space: bool,
    /// Paragraph-level base direction (UAX #9 P2/P3 or explicit `dir`).
    pub(super) base_dir: Direction,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            segs: Vec::new(),
            width: 0.0,
            anchors: Vec::new(),
            left_protrusion: 0.0,
            indent: 0.0,
            tz: 100.0,
            justified: false,
            has_cjk_spacing: false,
            hard_break_after: false,
            join_without_space: false,
            base_dir: Direction::Ltr,
        }
    }
}

impl Line {
    pub(super) fn push(&mut self, seg: Seg) {
        self.width += seg.width + seg.extra_advance;
        if let Some(last) = self.segs.last_mut()
            && last.style == seg.style
            && last.boxed.is_none()
            && seg.boxed.is_none()
            && !last.discretionary_hyphen
            && !seg.discretionary_hyphen
            && last.extra_advance == 0.0
            && seg.extra_advance == 0.0
            && last.lead_shift == 0.0
            && seg.lead_shift == 0.0
            && (last.raw_width - last.width).abs() < 1e-6
            && (seg.raw_width - seg.width).abs() < 1e-6
            && last.expandable == seg.expandable
            && last.prefer_cjk_font == seg.prefer_cjk_font
        {
            last.text.push_str(&seg.text);
            last.width += seg.width;
            last.raw_width += seg.raw_width;
            return;
        }
        self.segs.push(seg);
    }

    /// Returns the display formula of a line that holds only one.
    fn display(&self) -> bool {
        matches!(&self.segs[..], [Seg { boxed: Some(SegBox::Math(piece)), .. }] if piece.display)
    }

    /// Returns the extra vertical height above and below the normal line box
    /// needed for inline/display math, ruby annotations, and emphasis marks.
    ///
    /// Per JLReq §3.3.1 & §3.3.9, ruby and emphasis marks occupy the existing
    /// inter-line gap without altering baseline-to-baseline line pitch whenever
    /// `lh` leaves enough clearance; extra room is added only when `lh` is too
    /// tight to hold the annotation without touching an adjacent line.
    fn line_vertical_extra(&self, base: f64, lh: f64, ts: &Typeset) -> (f64, f64) {
        let mut extra = self.inline_box_extra(base, lh);
        let interline_gap = (lh - base * 0.98).max(0.0);
        for seg in &self.segs {
            if let Some(SegBox::Ruby(ruby)) = &seg.boxed {
                let need = ruby.ruby_size * 0.85;
                extra.0 = extra.0.max((need - interline_gap).max(0.0));
            }
            if let Some(em) = ts.style(seg.style).emphasis {
                let sz = ts.style(seg.style).font_size();
                match em.position {
                    EmphasisPosition::Over => {
                        extra.0 = extra.0.max((sz * 0.28 - interline_gap).max(0.0));
                    }
                    EmphasisPosition::Under => {
                        extra.1 = extra.1.max((sz * 0.34 - interline_gap).max(0.0));
                    }
                }
            }
        }
        extra
    }

    fn inline_box_extra(&self, base: f64, line_height: f64) -> (f64, f64) {
        let mut extra = (0.0f64, 0.0f64);
        let mut is_display = false;
        for seg in &self.segs {
            match &seg.boxed {
                Some(SegBox::Math(piece)) => {
                    extra.0 = extra.0.max(piece.ascent - 0.9 * base);
                    extra.1 = extra.1.max(piece.descent - 0.3 * base);
                    if piece.display {
                        is_display = true;
                    }
                }
                Some(SegBox::Image(piece)) => {
                    let half_leading = (line_height - base) / 2.0;
                    let (bottom, top) = piece.edges(base, line_height);
                    extra.0 = extra.0.max(top - half_leading - FONT_ASCENT * base);
                    extra.1 = extra.1.max(-bottom - half_leading - FONT_DESCENT * base);
                }
                _ => {}
            }
        }
        if is_display {
            extra.0 = extra.0.max(0.0) + 0.45 * base;
            extra.1 = extra.1.max(0.0) + 0.65 * base;
        }
        extra
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Align {
    Start,
    End,
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    pub(super) fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "start" => Some(Align::Start),
            "end" => Some(Align::End),
            "left" => Some(Align::Left),
            "center" | "centre" => Some(Align::Center),
            "right" => Some(Align::Right),
            "justify" | "justified" => Some(Align::Justify),
            _ => None,
        }
    }

    pub(super) fn resolve(self, dir: Direction) -> Self {
        match (self, dir) {
            (Align::Start, Direction::Ltr) | (Align::End, Direction::Rtl) => Align::Left,
            (Align::Start, Direction::Rtl) | (Align::End, Direction::Ltr) => Align::Right,
            (other, _) => other,
        }
    }

    fn from_alignment(alignment: &Alignment) -> Self {
        match alignment {
            Alignment::AlignRight => Align::Right,
            Alignment::AlignCenter => Align::Center,
            Alignment::AlignLeft => Align::Left,
            Alignment::AlignDefault => Align::Start,
        }
    }
}

enum LinkTarget {
    Uri(String),
    Anchor(String),
    Note(usize),
}

#[derive(Clone, Default)]
struct DivTextStyle {
    color: Option<Rgb>,
    bold: Option<bool>,
    italic: Option<bool>,
    family: Option<FontFamily>,
    underline: bool,
    strike: bool,
}

impl DivTextStyle {
    fn has_any(&self) -> bool {
        self.color.is_some()
            || self.bold.is_some()
            || self.italic.is_some()
            || self.family.is_some()
            || self.underline
            || self.strike
    }
}

#[derive(Clone, Default)]
struct DivStyle {
    fill: Option<Rgb>,
    border: Option<(Rgb, f64)>,
    border_radius: f64,
    pad_y: Option<f64>,
    pad_x: Option<f64>,
    margin_top: Option<f64>,
    margin_bottom: Option<f64>,
    text: DivTextStyle,
    display: Option<Display>,
    flex_direction: FlexDirection,
    flex_wrap: FlexWrap,
    column_gap: Option<f64>,
    row_gap: Option<f64>,
    justify_content: JustifyContent,
    align_items: AlignItems,
    flex_grow: f64,
    flex_shrink: f64,
    flex_basis: Option<FlexBasis>,
    width: Option<FlexBasis>,
    min_width: Option<f64>,
    string_set: Option<String>,
    direction: Option<Direction>,
    page: Option<Option<String>>,
}

impl DivStyle {
    fn resolved_padding(&self) -> (f64, f64) {
        let default = if self.fill.is_some() || self.border.is_some() {
            6.0
        } else {
            0.0
        };
        (
            self.pad_y.unwrap_or(default).clamp(0.0, 36.0),
            self.pad_x.unwrap_or(default).clamp(0.0, 36.0),
        )
    }

    fn has_box(&self) -> bool {
        let (py, px) = self.resolved_padding();
        self.fill.is_some() || self.border.is_some() || py > 0.0 || px > 0.0
    }
}

#[derive(Clone)]
enum Mod {
    Inserted,
    Deleted,
    Caption,
    Style(DivTextStyle),
}

#[derive(Clone, Copy)]
enum FrameKind {
    Quote,
    Callout {
        accent: Rgb,
        fill: Rgb,
    },
    Code {
        fill: Rgb,
        border: Rgb,
    },
    Box {
        fill: Option<Rgb>,
        border: Option<(Rgb, f64)>,
        pad_y: f64,
        radius: f64,
    },
}

impl FrameKind {
    fn padding(self) -> f64 {
        match self {
            FrameKind::Quote => 2.0,
            FrameKind::Callout { .. } => 8.0,
            FrameKind::Code { .. } => 6.0,
            FrameKind::Box { pad_y, .. } => pad_y,
        }
    }
}

#[derive(Clone, Copy)]
struct Frame {
    kind: FrameKind,
    x: f64,
    w: f64,
    top: f64,
    z: usize,
}

#[derive(Clone)]
enum MarkerKind {
    Text(String),
    Checkbox(Checkbox),
}

enum ListBody<'d> {
    Blocks(&'d [Block]),
    Task {
        rest_str: &'d str,
        rest_inlines: &'d [Inline],
        is_plain: bool,
        tail: &'d [Block],
    },
}

#[derive(Clone, Copy)]
enum MarkerPos {
    /// Right-aligned to `right`, clamped so the marker never draws left of `min_x`.
    RightAligned { right: f64, min_x: f64 },
    /// Left-aligned starting at `x` on its own line, clamped to `max_w`.
    LeftAligned { x: f64, max_w: f64 },
}

struct Marker {
    kind: MarkerKind,
    style: StyleId,
    pos: MarkerPos,
    /// The `/Lbl` structure element of the marker.
    elem: usize,
    dir: Direction,
}

/// A saved position in the page and column flow, for synchronizing sibling
/// columns inside a `.columns` div.
#[derive(Clone, Copy)]
struct FlowPos {
    page: usize,
    col: usize,
    col_dx: f64,
    col_top: f64,
    page_top: f64,
    y: f64,
}

impl FlowPos {
    fn is_after(self, other: Self) -> bool {
        (self.page, self.col) > (other.page, other.col)
            || ((self.page, self.col) == (other.page, other.col) && self.y < other.y)
    }
}

#[derive(Default)]
struct PageBuf {
    /// Background drawing, with a layer number and the column offset.
    /// Deeper frames draw later.
    bg: Vec<(usize, f64, String)>,
    /// The bytes of each background entry before the last one.
    bg_done: usize,
    fg: String,
}

impl PageBuf {
    fn len(&self) -> usize {
        self.fg.len() + self.bg_done + self.bg.last().map_or(0, |(_, _, ops)| ops.len())
    }
}

/// A table cell before wrapping: column, column span, row span, alignment and text.
struct CellFlow {
    col: usize,
    col_span: usize,
    row_span: usize,
    align: Align,
    pieces: Vec<Piece>,
}

/// A column range occupied by a `rowspan` cell continuing from an earlier row.
#[derive(Clone, Copy)]
struct SpannedGap {
    col: usize,
    col_span: usize,
    /// `true` on the final spanned row so the bottom border is drawn.
    is_bottom: bool,
}

/// A table cell with its wrapped lines.
struct CellLayout {
    col: usize,
    span: usize,
    row_span: usize,
    align: Align,
    lines: Vec<Line>,
    /// The `/TH` or `/TD` structure element of the cell.
    elem: usize,
}

struct RowLayout {
    header: bool,
    cells: Vec<CellLayout>,
    /// Column ranges spanned from earlier rows (need side borders and bottom border on last row).
    spanned_gaps: Vec<SpannedGap>,
}

/// A link: its target and its text.
struct LinkInfo {
    target: LinkTarget,
    text: String,
}

/// Maximum layout passes when resolving `target-counter(attr(href), page)`.
const MAX_TARGET_COUNTER_PASSES: usize = 4;
/// Maximum UTF-8 byte length for evaluated generated text (margin boxes,
/// `string-set`, and link `::before`/`::after` content).
const MAX_GENERATED_TEXT_BYTES: usize = 512;
/// Maximum number of distinct `string-set` names tracked per document.
const MAX_PAGE_STRING_NAMES: usize = 64;
/// Maximum allowed magnitude for `flex-grow` and `flex-shrink`.
const MAX_FLEX_FACTOR: f64 = 1.0e6;

/// Lays out a document and returns its pages.
pub(super) fn render(
    doc: &weavon_ast::Pandoc,
    info: &DocInfo,
    settings: &Settings,
    mut fonts: Fonts,
    context: &mut Context,
) -> Result<Rendered> {
    let max_depth = context.limits.max_nesting_depth.clamp(8, 96);
    let output_limit = usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
    let mut images = ImageStore::new(settings.pdfa);

    let needs_multi_pass = settings.sheet.has_target_counters()
        || settings.table_of_contents
        || settings.list_of_figures
        || settings.list_of_tables;
    if !needs_multi_pass {
        let mut layout = Layout::new(
            settings,
            context,
            fonts,
            images,
            max_depth,
            output_limit,
            HashMap::new(),
            0,
            PageNames::default(),
            false,
        );
        layout.run_document(doc, info)?;
        layout.report();
        return layout.finish();
    }

    let mut anchor_pages: HashMap<String, usize> = HashMap::new();
    let mut known_pages: usize = 0;
    let mut known_page_names = PageNames::default();
    let mut pass = 0usize;

    loop {
        let is_final_allowed = pass + 1 >= MAX_TARGET_COUNTER_PASSES;
        let dry_run = pass == 0;
        let mut layout = Layout::new(
            settings,
            context,
            fonts,
            images,
            max_depth,
            output_limit,
            anchor_pages.clone(),
            known_pages,
            known_page_names.clone(),
            dry_run,
        );
        layout.run_document(doc, info)?;

        let new_pages = layout.pages.len();
        let new_anchor_pages: HashMap<String, usize> = layout
            .anchors
            .iter()
            .map(|(id, (page, _, _))| (id.clone(), *page))
            .collect();
        let new_page_names = layout.page_names.clone();
        let converged = !dry_run
            && new_pages == known_pages
            && new_page_names == known_page_names
            && layout
                .used_target_anchors
                .iter()
                .all(|id| anchor_pages.get(id) == new_anchor_pages.get(id));
        if converged || is_final_allowed {
            if !converged {
                layout.pending_diagnostics.push(Diagnostic::warning(
                    "W_PDF_TARGET_COUNTER_UNCONVERGED",
                    cat_u(
                        "CSS target-counter page numbers did not stabilize after ",
                        MAX_TARGET_COUNTER_PASSES as u64,
                        " layout passes; some page references may be approximate.",
                    ),
                ));
            }
            layout.report();
            return layout.finish();
        }
        pass += 1;
        anchor_pages = new_anchor_pages;
        known_pages = new_pages;
        known_page_names = new_page_names;
        fonts = layout.ts.fonts;
        images = layout.images;
    }
}

struct Layout<'d, 'c> {
    s: &'c Settings,
    ctx: &'c mut Context,
    pages: Vec<PageBuf>,
    /// The index of the active page in `pages`.
    page: usize,
    y: f64,
    pending_gap: f64,
    frames: Vec<Frame>,
    /// The number of enclosing frames detached by an active `.columns` or flex row.
    frame_z: usize,
    /// The top padding of detached enclosing frames on newly opened pages.
    outer_frame_pad: f64,
    mods: Vec<Mod>,
    marker: Option<Marker>,
    list_depth: usize,
    anchors: Vec<(String, (usize, f64, f64))>,
    note_anchors: Vec<Option<(usize, f64, f64)>>,
    outlines: Vec<Outline>,
    links: Vec<LinkInfo>,
    /// Each link area: page, rectangle, link and structure element.
    link_areas: Vec<(usize, [f64; 4], usize, Option<usize>)>,
    /// The `/Link` structure element of each link, by link index.
    link_elems: Vec<Option<usize>>,
    notes: Vec<&'d [Block]>,
    max_depth: usize,
    /// The combined byte length of every page other than `self.page`.
    content_bytes: usize,
    output_limit: usize,
    /// The first line position of the current page, inside the open frames.
    page_top: f64,
    images: ImageStore,
    tags: Tagger,
    ts: Typeset,
    formulas: Vec<Formula>,
    math_alphabet_fallback: Option<(char, char)>,
    /// The current column and its horizontal offset.
    col: usize,
    col_dx: f64,
    /// The top of the columns on the current page.
    col_top: f64,
    columns_on: bool,
    /// The raw HTML tags that the PDF does not show.
    html_ignored: Vec<String>,
    /// Reference left margin of the page where the current top-level block started.
    x_ref_left: f64,
    /// Reference content-box width of the page where the current top-level block started.
    w_ref: f64,
    /// Active ancestor Div classes and ids for CSS selector matching.
    ancestor_classes: Vec<String>,
    ancestor_ids: Vec<String>,
    /// Named running strings captured by CSS `string-set`, per string name.
    page_strings: Vec<(String, Vec<(usize, String)>)>,
    /// Resolved 0-based page indices for anchors from an earlier pass (`target-counter`).
    anchor_pages: HashMap<String, usize>,
    /// Resolved total page count from an earlier pass (`counter(pages)` in inline content).
    known_page_count: usize,
    /// Anchor IDs queried by `target-counter(attr(href), page)` during this pass.
    used_target_anchors: HashSet<String>,
    /// True on the initial discovery pass of multi-pass `target-counter` layout.
    dry_run: bool,
    /// Non-fatal diagnostics collected during this pass; flushed only on the winning pass.
    pending_diagnostics: Vec<Diagnostic>,
    /// Running section number counters for `--number-sections`.
    section_numbers: Vec<i64>,
    /// Minimum heading level seen in the document (for Pandoc-compatible section numbering).
    min_heading_level: i64,
    /// The address of each heading block to its index in document order. A
    /// heading without an id takes its table of contents anchor from this
    /// index, so the contents and the page agree.
    heading_index: HashMap<usize, usize>,
    /// Sequential counter for figures (used to synthesize LOF anchors when `attr.id` is empty).
    figure_counter: usize,
    /// Sequential counter for tables (used to synthesize LOT anchors when `attr.id` is empty).
    table_counter: usize,
    /// True when `title_block` rendered visible content on page 1.
    has_title_on_page_1: bool,
    /// Stack of explicit directions from document metadata, CSS, or enclosing `Div`s.
    dir_stack: Vec<Direction>,
    /// The CSS `page` names that started on each page.
    page_names: PageNames,
    /// The page names from the layout pass before this one, used for the
    /// geometry of pages that this pass has not reached yet.
    known_page_names: PageNames,
    /// The leader of the last emitted link `::after` content, set while
    /// `inline_pieces` turns the following page number into a `Piece::TocPage`.
    pending_leader: Option<LeaderKind>,
}

impl<'d, 'c> Layout<'d, 'c> {
    #[expect(
        clippy::too_many_arguments,
        reason = "constructing one layout pass takes the shared resources and pass state"
    )]
    fn new(
        settings: &'c Settings,
        context: &'c mut Context,
        fonts: Fonts,
        images: ImageStore,
        max_depth: usize,
        output_limit: usize,
        anchor_pages: HashMap<String, usize>,
        known_page_count: usize,
        known_page_names: PageNames,
        dry_run: bool,
    ) -> Self {
        let geom0 = settings.page_geom(0, &known_page_names);
        let top0 = geom0.height - geom0.top;
        let width0 = geom0.width - geom0.left - geom0.right;
        let initial_section_numbers = init_section_numbers(&settings.number_offset);
        Layout {
            s: settings,
            ctx: context,
            pages: vec![PageBuf::default()],
            page: 0,
            y: top0,
            pending_gap: 0.0,
            frames: Vec::new(),
            frame_z: 0,
            outer_frame_pad: 0.0,
            mods: Vec::new(),
            marker: None,
            list_depth: 0,
            anchors: Vec::new(),
            note_anchors: Vec::new(),
            outlines: Vec::new(),
            links: Vec::new(),
            link_areas: Vec::new(),
            link_elems: Vec::new(),
            notes: Vec::new(),
            max_depth,
            content_bytes: 0,
            output_limit,
            page_top: top0,
            images,
            tags: Tagger::default(),
            ts: Typeset {
                fonts,
                styles: Vec::new(),
                index: Vec::new(),
            },
            formulas: Vec::new(),
            math_alphabet_fallback: None,
            col: 0,
            col_dx: 0.0,
            col_top: top0,
            columns_on: false,
            html_ignored: Vec::new(),
            x_ref_left: geom0.left,
            w_ref: width0,
            ancestor_classes: Vec::new(),
            ancestor_ids: Vec::new(),
            page_strings: Vec::new(),
            anchor_pages,
            known_page_count,
            used_target_anchors: HashSet::new(),
            dry_run,
            pending_diagnostics: Vec::new(),
            section_numbers: initial_section_numbers,
            min_heading_level: 1,
            heading_index: HashMap::new(),
            figure_counter: 0,
            table_counter: 0,
            has_title_on_page_1: false,
            dir_stack: settings.dir.into_iter().collect(),
            page_names: PageNames::default(),
            known_page_names,
            pending_leader: None,
        }
    }

    fn run_document(&mut self, doc: &'d weavon_ast::Pandoc, info: &DocInfo) -> Result<()> {
        let has_nonzero_offset = self.s.number_offset.iter().any(|&v| v != 0);
        self.min_heading_level = if has_nonzero_offset {
            1
        } else {
            self.find_min_heading_level(&doc.blocks).unwrap_or(1)
        };
        self.title_block(info)?;
        self.abstract_block(doc, info)?;
        if self.s.table_of_contents {
            // The contents and the pages share one heading order, so a
            // heading without an id gets the same anchor on both sides.
            self.heading_index = heading_order(&doc.blocks)
                .into_iter()
                .enumerate()
                .map(|(index, key)| (key, index))
                .collect();
            self.toc_block(doc, info)?;
        }
        if self.s.list_of_figures {
            self.lof_block(doc)?;
        }
        if self.s.list_of_tables {
            self.lot_block(doc)?;
        }
        if self.s.columns > 1 {
            self.flush_gap();
            self.columns_on = true;
            self.col_top = self.y;
            self.page_top = self.y;
        }
        let (x, w) = self.content_box();
        self.x_ref_left = x;
        self.w_ref = w;
        self.blocks(&doc.blocks, x, w, 0)?;
        self.endnotes()
    }
}

fn hl_color_to_rgb(c: HlColor) -> Rgb {
    [
        f64::from(c.r) / 255.0,
        f64::from(c.g) / 255.0,
        f64::from(c.b) / 255.0,
    ]
}

fn is_dark_rgb(rgb: Rgb) -> bool {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2] < 0.25
}

fn code_border_for_bg(bg: Rgb) -> Rgb {
    if is_dark_rgb(bg) {
        [
            (bg[0] + 0.12).min(1.0),
            (bg[1] + 0.12).min(1.0),
            (bg[2] + 0.12).min(1.0),
        ]
    } else {
        CODE_BORDER
    }
}

fn line_number_fallback_color(bg: Rgb, fg: Rgb) -> Rgb {
    if is_dark_rgb(bg) {
        [
            0.55 * fg[0] + 0.45 * bg[0],
            0.55 * fg[1] + 0.45 * bg[1],
            0.55 * fg[2] + 0.45 * bg[2],
        ]
    } else {
        MUTED
    }
}

fn token_run_style(
    base: &RunStyle,
    hl: &HighlightStyle,
    token: TokenType,
    fallback_bg: Option<Rgb>,
) -> RunStyle {
    let mut style = base.clone();
    if let Some(ts) = hl.token_styles.get(&token) {
        if let Some(c) = ts.color {
            style.color = hl_color_to_rgb(c);
        }
        if let Some(bg) = ts.background {
            style.bg = Some(hl_color_to_rgb(bg));
        } else if fallback_bg.is_some() {
            style.bg = fallback_bg;
        }
        style.bold = ts.bold;
        style.italic = ts.italic;
        style.underline = ts.underline;
    }
    style
}

fn has_number_lines(attr: &Attr) -> bool {
    attr.classes
        .iter()
        .any(|c| c == "numberLines" || c == "number-lines")
}

fn code_start_from(attr: &Attr) -> i64 {
    attr.attributes
        .iter()
        .find(|(k, _)| k == "startFrom")
        .and_then(|(_, v)| v.trim().parse::<i64>().ok())
        .unwrap_or(1)
}

fn code_line_number_digits(start_from: i64, line_count: usize) -> usize {
    let end_num = start_from.saturating_add(line_count.saturating_sub(1) as i64);
    start_from
        .to_string()
        .len()
        .max(end_num.to_string().len())
        .max(2)
}

/// Writes the text of an SVG image with the embedded fonts.
struct SvgText<'a>(&'a mut Fonts);

impl SvgText<'_> {
    fn pick_font(font_family: &str, bold: bool, italic: bool) -> Font {
        let family = font_family.to_ascii_lowercase();
        let mono = [
            "mono",
            "courier",
            "consol",
            "menlo",
            "monaco",
            "cousine",
            "fira code",
            "firacode",
            "source code",
            "cascadia",
        ]
        .iter()
        .any(|word| family.contains(word));
        Font::pick(bold, italic, mono)
    }

    fn resolve_rgb(fill: Option<&VecFill>, stroke: Option<&VecStroke>) -> Option<Rgb> {
        let paint = fill
            .filter(|f| f.opacity > 0.0)
            .map(|f| &f.paint)
            .or_else(|| {
                stroke
                    .filter(|s| s.width > 0.0 && s.opacity > 0.0)
                    .map(|s| &s.paint)
            })?;
        let color = match paint {
            Paint::Solid(c) => *c,
            Paint::LinearGradient(g) => sample_gradient_stops(&g.stops, 0.5, g.spread),
            Paint::RadialGradient(g) => sample_gradient_stops(&g.stops, 0.5, g.spread),
        };
        if color.a == 0 {
            return None;
        }
        Some([color.r, color.g, color.b].map(|c| f64::from(c) / 255.0))
    }
}

impl PdfTextEmitter for SvgText<'_> {
    fn emit_text(&mut self, item: &TextItem, out: &mut String) -> bool {
        let size = item.font_size;
        if !(size.is_finite() && size > 0.0) {
            return false;
        }
        let Some(rgb) = Self::resolve_rgb(item.fill.as_ref(), item.stroke.as_ref()) else {
            return true;
        };
        let font = Self::pick_font(&item.font_family, item.bold, item.italic);
        let base_dir = paragraph_direction(&item.text);
        let width = measure_text_with_checkboxes_dir(self.0, &item.text, font, size, base_dir);
        let x = match item.anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => -width / 2.0,
            TextAnchor::End => -width,
        };
        draw_text_with_checkboxes(
            self.0,
            out,
            &item.text,
            font,
            size,
            rgb,
            (x, 0.0),
            false,
            base_dir,
        );
        true
    }

    fn emit_text_chunk(&mut self, chunk: &TextChunk, out: &mut String) -> bool {
        let mut prepared = Vec::with_capacity(chunk.spans.len());
        let mut total_width = 0.0;
        for span in &chunk.spans {
            let size = span.font_size;
            if !(size.is_finite() && size > 0.0) {
                return false;
            }
            let font = Self::pick_font(&span.font_family, span.bold, span.italic);
            let base_dir = paragraph_direction(&span.text);
            let width = measure_text_with_checkboxes_dir(self.0, &span.text, font, size, base_dir);
            let rgb = Self::resolve_rgb(span.fill.as_ref(), span.stroke.as_ref());
            total_width += span.dx + width;
            prepared.push((span, font, size, base_dir, width, rgb));
        }
        let mut pen_x = match chunk.anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => -total_width / 2.0,
            TextAnchor::End => -total_width,
        };
        for (span, font, size, base_dir, width, rgb) in prepared {
            pen_x += span.dx;
            if let Some(rgb) = rgb {
                // Local PDF text space has Y growing upward, so SVG Y-down `y_offset` negates.
                draw_text_with_checkboxes(
                    self.0,
                    out,
                    &span.text,
                    font,
                    size,
                    rgb,
                    (pen_x, -span.y_offset),
                    false,
                    base_dir,
                );
            }
            pen_x += width;
        }
        true
    }
}

/// Measures text at `size`, using BiDi-aware shaping when RTL is present and
/// replacing Unicode ballot boxes (`☐`, `☑`, `☒`) with their vector checkbox
/// advance widths.
fn measure_text_with_checkboxes_dir(
    fonts: &mut Fonts,
    text: &str,
    font: Font,
    size: f64,
    base_dir: Direction,
) -> f64 {
    let has_rtl = base_dir == Direction::Rtl || text.chars().any(is_rtl);
    if !has_rtl {
        return measure_text_with_checkboxes(fonts, text, font, size);
    }
    let mut total = 0.0;
    for run in reorder_bidi(text, Some(base_dir)) {
        let Some(slice) = text.get(run.range) else {
            continue;
        };
        if !slice.chars().any(|c| Checkbox::from_char(c).is_some()) {
            total += fonts.measure_with_dir(slice, font, run.direction) * size;
            continue;
        }
        let mut start = 0;
        for (offset, c) in slice.char_indices() {
            if Checkbox::from_char(c).is_some() {
                if let Some(before) = slice.get(start..offset).filter(|s| !s.is_empty()) {
                    total += fonts.measure_with_dir(before, font, run.direction) * size;
                }
                total += Checkbox::advance(size);
                start = offset + c.len_utf8();
            }
        }
        if let Some(tail) = slice.get(start..).filter(|s| !s.is_empty()) {
            total += fonts.measure_with_dir(tail, font, run.direction) * size;
        }
    }
    total
}

/// Measures text at `size`, replacing Unicode ballot boxes (`☐`, `☑`, `☒`)
/// with their vector checkbox advance widths.
fn measure_text_with_checkboxes(fonts: &mut Fonts, text: &str, font: Font, size: f64) -> f64 {
    measure_text_with_checkboxes_in(fonts, text, font, size, None)
}

/// [`measure_text_with_checkboxes`] with the face `family` when it is set.
fn measure_text_with_checkboxes_in(
    fonts: &mut Fonts,
    text: &str,
    font: Font,
    size: f64,
    family: Option<usize>,
) -> f64 {
    if !text.chars().any(|c| Checkbox::from_char(c).is_some()) {
        return fonts.measure_face(text, family, font) * size;
    }
    let mut total = 0.0;
    let mut start = 0;
    for (offset, c) in text.char_indices() {
        if Checkbox::from_char(c).is_some() {
            if let Some(before) = text.get(start..offset).filter(|s| !s.is_empty()) {
                total += fonts.measure(before, font) * size;
            }
            total += Checkbox::advance(size);
            start = offset + c.len_utf8();
        }
    }
    if let Some(tail) = text.get(start..).filter(|s| !s.is_empty()) {
        total += fonts.measure(tail, font) * size;
    }
    total
}

/// Draws text at `(x, y)` using embedded fonts while rendering Unicode ballot
/// boxes (`☐`, `☑`, `☒`) as crisp vector graphics so they never fall back to
/// `?` or emit `W_PDF_GLYPH_MISSING`.
#[expect(
    clippy::too_many_arguments,
    reason = "one text-with-checkboxes draw needs each value"
)]
fn draw_text_with_checkboxes(
    fonts: &mut Fonts,
    out: &mut String,
    text: &str,
    font: Font,
    size: f64,
    color: Rgb,
    (x, y): (f64, f64),
    artifact: bool,
    base_dir: Direction,
) {
    draw_text_with_checkboxes_in(
        fonts,
        out,
        text,
        font,
        size,
        color,
        (x, y),
        artifact,
        base_dir,
        None,
    )
}

/// [`draw_text_with_checkboxes`] with the face `family` when it is set.
#[expect(
    clippy::too_many_arguments,
    reason = "one text object needs each value"
)]
fn draw_text_with_checkboxes_in(
    fonts: &mut Fonts,
    out: &mut String,
    text: &str,
    font: Font,
    size: f64,
    color: Rgb,
    (x, y): (f64, f64),
    artifact: bool,
    base_dir: Direction,
    family: Option<usize>,
) {
    let has_rtl = base_dir == Direction::Rtl || text.chars().any(is_rtl);
    if !text.chars().any(|c| Checkbox::from_char(c).is_some()) {
        if !has_rtl {
            fonts.show_in_family(
                out,
                text,
                font,
                size,
                color,
                (x, y),
                Direction::Ltr,
                1.0,
                family,
            );
            return;
        }
        let mut cursor = x;
        for run in reorder_bidi(text, Some(base_dir)) {
            let Some(slice) = text.get(run.range) else {
                continue;
            };
            fonts.show(
                out,
                slice,
                font,
                size,
                color,
                (cursor, y),
                run.direction,
                1.0,
            );
            cursor += fonts.measure_with_dir(slice, font, run.direction) * size;
        }
        return;
    }
    enum SvgPart<'a> {
        Text(&'a str),
        Box(Checkbox),
    }
    let runs: Vec<(Range<usize>, Direction)> = if has_rtl {
        reorder_bidi(text, Some(base_dir))
            .into_iter()
            .map(|run| (run.range, run.direction))
            .collect()
    } else {
        vec![(0..text.len(), Direction::Ltr)]
    };
    let mut cursor = x;
    for (range, dir) in runs {
        let Some(slice) = text.get(range) else {
            continue;
        };
        let mut parts = Vec::new();
        let mut start = 0;
        for (offset, c) in slice.char_indices() {
            if let Some(kind) = Checkbox::from_char(c) {
                if let Some(before) = slice.get(start..offset).filter(|s| !s.is_empty()) {
                    parts.push(SvgPart::Text(before));
                }
                parts.push(SvgPart::Box(kind));
                start = offset + c.len_utf8();
            }
        }
        if let Some(tail) = slice.get(start..).filter(|s| !s.is_empty()) {
            parts.push(SvgPart::Text(tail));
        }
        if dir == Direction::Rtl {
            parts.reverse();
        }
        for part in parts {
            match part {
                SvgPart::Text(chunk) => {
                    fonts.show(out, chunk, font, size, color, (cursor, y), dir, 1.0);
                    cursor += fonts.measure(chunk, font) * size;
                }
                SvgPart::Box(kind) => {
                    let advance = Checkbox::advance(size);
                    write_checkbox_ops(
                        out,
                        fonts,
                        kind,
                        size,
                        advance,
                        color,
                        (cursor, y),
                        artifact,
                    );
                    cursor += advance;
                }
            }
        }
    }
}

/// Returns `true` for a character of a right-to-left script.
/// Tells whether `pieces` contains at least one visible text or checkbox item,
/// matching `Layout::raw_text`.
fn has_visible_piece(pieces: &[Piece]) -> bool {
    pieces.iter().any(|piece| {
        matches!(
            piece,
            Piece::Text(..) | Piece::Checkbox(..) | Piece::Ruby(_) | Piece::TocPage(..)
        )
    })
}

/// Splits a single-font `Fonts::show` output (`BT ... /Fn sz Tf <hex> Tj ET\n`
/// or `[...] TJ ET\n`) into `(prefix_including_Tf_space, font_spec, glyph_body)`
/// so consecutive justified words can be merged into one `TJ` array.
fn parse_simple_show(raw: &str) -> Option<(&str, &str, &str)> {
    let body = raw.strip_prefix("BT ")?.strip_suffix(" ET\n")?;
    if body.contains("/Span") || body.contains(" Tr ") {
        return None;
    }
    let (before_tf, after_tf) = body.split_once(" Tf ")?;
    if after_tf.contains(" Tf ") {
        return None;
    }
    let (font_start, _) = before_tf.rmatch_indices('/').next()?;
    let font_spec = before_tf.get(font_start..)?;
    // Include "BT " and everything through " Tf ".
    let prefix = raw.get(..3 + before_tf.len() + 4)?;
    let glyphs = if let Some(hex) = after_tf.strip_suffix(" Tj") {
        hex
    } else {
        after_tf
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix("] TJ"))?
    };
    Some((prefix, font_spec, glyphs))
}

pub(super) fn is_rtl(c: char) -> bool {
    matches!(u32::from(c), 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

/// Computes the base direction of a paragraph once from `explicit` (document,
/// CSS, or enclosing `Div`/`Span` `dir`) or else from the first strong
/// character of the full paragraph text (UAX #9 rules P2 and P3).
fn paragraph_base_direction(pieces: &[Piece], explicit: Option<Direction>) -> Direction {
    if let Some(dir) = explicit {
        return dir;
    }
    let has_rtl = pieces
        .iter()
        .any(|piece| matches!(piece, Piece::Text(t, _) if t.chars().any(is_rtl)));
    if !has_rtl {
        return Direction::Ltr;
    }
    let mut full = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(t, _) => full.push_str(t),
            Piece::Space(_) => full.push(' '),
            _ => {}
        }
    }
    paragraph_direction(&full)
}

/// Extracts an explicit `dir="rtl"` / `dir="ltr"` or inline CSS `direction`
/// from an element's attributes.
fn attr_direction(attr: &Attr) -> Option<Direction> {
    let mut found = None;
    for (key, value) in &attr.attributes {
        if key.eq_ignore_ascii_case("dir") {
            found = css::parse_direction(value).or(found);
        } else if key.eq_ignore_ascii_case("style") {
            let mut rule = BoxRule::default();
            let decls = css::declarations(value);
            css::parse_box_declarations(&decls, &mut rule);
            found = rule.direction.or(found);
        }
    }
    found
}

/// Returns the first-strong direction of a list's items.
fn list_blocks_direction(items: &[Vec<Block>]) -> Direction {
    let mut text = String::new();
    for item in items {
        let s = stringify_blocks(item);
        if !s.trim().is_empty() {
            text.push_str(&s);
            if text.chars().any(|c| c.is_alphabetic() || is_rtl(c)) {
                break;
            }
        }
    }
    paragraph_direction(&text)
}

/// Returns the segments of a line in visual order: the segment index, the
/// byte range of its text and the direction. A line without right-to-left
/// text and with an LTR paragraph base keeps its order.
fn visual_order(line: &Line) -> Vec<(usize, Range<usize>, Direction)> {
    let rtl =
        line.base_dir == Direction::Rtl || line.segs.iter().any(|seg| seg.text.chars().any(is_rtl));
    if !rtl {
        return line
            .segs
            .iter()
            .enumerate()
            .map(|(index, seg)| (index, 0..seg.text.len(), Direction::Ltr))
            .collect();
    }
    let mut text = String::new();
    let mut spans = Vec::with_capacity(line.segs.len());
    for seg in &line.segs {
        let start = text.len();
        if seg.boxed.is_some() {
            text.push('\u{FFFC}');
        } else {
            text.push_str(&seg.text);
        }
        spans.push(start..text.len());
    }
    let mut out = Vec::new();
    for run in reorder_bidi(&text, Some(line.base_dir)) {
        let mut parts = Vec::new();
        for (index, (seg, span)) in line.segs.iter().zip(&spans).enumerate() {
            let from = span.start.max(run.range.start);
            let to = span.end.min(run.range.end);
            if from >= to {
                continue;
            }
            let range = if seg.boxed.is_some() {
                0..0
            } else {
                from - span.start..to - span.start
            };
            parts.push((index, range, run.direction));
        }
        if run.direction == Direction::Rtl {
            parts.reverse();
        }
        out.extend(parts);
    }
    out
}

impl<'d> Layout<'d, '_> {
    // Geometry.

    fn page_geom(&self, page_index: usize) -> PageGeom {
        if page_index <= self.page {
            self.s.page_geom(page_index, &self.page_names)
        } else {
            // Pages ahead of this pass use the names of the previous pass.
            self.s.page_geom(page_index, &self.known_page_names)
        }
    }

    fn shift_x(&self, x: f64) -> f64 {
        x + (self.page_geom(self.page).left - self.x_ref_left)
    }

    /// Computes the effective available width for a box originally sized to `w`
    /// at nominal `x`, adapting cleanly when a page break changes page width or
    /// horizontal margins (`@page :first` / `:left` / `:right`).
    fn effective_width(&self, x: f64, w: f64) -> f64 {
        let (cur_x, cur_w) = self.content_box();
        let dw = cur_w - self.w_ref;
        if dw.abs() < 0.01 {
            return w;
        }
        let sx = self.shift_x(x);
        let max_avail = (cur_x + cur_w - sx).max(1.0);
        if self.frame_z == 0 {
            (w + dw).clamp(1.0, max_avail)
        } else {
            w.min(max_avail).max(1.0)
        }
    }

    fn content_box_for(&self, page_index: usize) -> (f64, f64) {
        let g = self.page_geom(page_index);
        let full = g.width - g.left - g.right;
        if self.columns_on {
            let count = self.s.columns as f64;
            let gap = (self.s.font_size * 2.0).min(full / 4.0);
            (g.left, (full - gap * (count - 1.0)) / count)
        } else {
            (g.left, full)
        }
    }

    fn top(&self) -> f64 {
        let g = self.page_geom(self.page);
        g.height - g.top
    }

    fn bottom(&self) -> f64 {
        self.page_geom(self.page).bottom
    }

    fn content_box(&self) -> (f64, f64) {
        let g = self.page_geom(self.page);
        let full = g.width - g.left - g.right;
        if self.columns_on {
            let count = self.s.columns as f64;
            let gap = (self.s.font_size * 2.0).min(full / 4.0);
            (g.left, (full - gap * (count - 1.0)) / count)
        } else {
            (g.left, full)
        }
    }

    fn current_column_gap(&self) -> f64 {
        let g = self.page_geom(self.page);
        let full = g.width - g.left - g.right;
        (self.s.font_size * 2.0).min(full / 4.0)
    }

    fn body_lh(&self) -> f64 {
        self.s.font_size * self.s.line_height
    }

    fn para_gap(&self) -> f64 {
        self.s.font_size * 0.6
    }

    fn page_index(&self) -> usize {
        self.page
    }

    #[inline(never)]
    fn page_mut(&mut self, index: usize) -> &mut PageBuf {
        &mut self.pages[index]
    }

    fn page(&mut self) -> &mut PageBuf {
        let index = self.page;
        self.page_mut(index)
    }

    /// Returns the foreground of the current page, with the marked-content
    /// sequence of `mark` open.
    #[inline(never)]
    fn fg(&mut self, mark: Mark) -> &mut String {
        let index = self.page;
        let page = &mut self.pages[index];
        self.tags.mark(&mut page.fg, index, mark);
        &mut page.fg
    }

    /// Opens a structure element, runs `body` and closes the element.
    fn tagged(
        &mut self,
        tag: &'static str,
        body: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.tags.begin(tag);
        let result = body(self);
        self.tags.end();
        result
    }

    fn at_top(&self) -> bool {
        self.y >= self.page_top - 0.01
    }

    fn at_physical_page_top(&self) -> bool {
        self.col == 0 && self.at_top()
    }

    #[inline(never)]
    fn bg(&mut self, z: usize) -> &mut String {
        let dx = self.col_dx;
        let page = self.page();
        if let Some((_, _, ops)) = page.bg.last() {
            page.bg_done += ops.len();
        }
        page.bg.push((z, dx, String::new()));
        let last = page.bg.len() - 1;
        &mut page.bg[last].2
    }

    /// Writes a text object into the foreground of the current page.
    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    fn show_text(
        &mut self,
        mark: Mark,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
    ) {
        self.show_text_in_family(mark, text, font, size, color, at, dir, None);
    }

    /// Writes a text object like [`Layout::show_text`] with the face
    /// `family` when it is set, which shapes the text with that face alone.
    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    fn show_text_in_family(
        &mut self,
        mark: Mark,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
        family: Option<usize>,
    ) {
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        self.ts
            .fonts
            .show_in_family(&mut page.fg, text, font, size, color, at, dir, 1.0, family);
    }

    /// Writes a text object into the foreground like [`Layout::show_text`],
    /// resolving shared CJK marks from the CJK fallback faces first.
    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    fn show_text_prefer_cjk(
        &mut self,
        mark: Mark,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
    ) {
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        self.ts
            .fonts
            .show_prefer_cjk(&mut page.fg, text, font, size, color, at, dir, 1.0);
    }

    /// Writes a text object into the foreground of the current page, wrapping
    /// its glyph run in `/Span << /ActualText ... >> BDC ... EMC` when outside
    /// artifact content.
    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    fn show_text_with_actual(
        &mut self,
        mark: Mark,
        text: &str,
        actual: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
    ) {
        let artifact = self.tags.is_artifact() || mark == Mark::Artifact;
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        if artifact {
            self.ts
                .fonts
                .show(&mut page.fg, text, font, size, color, at, dir, 1.0);
        } else {
            self.ts.fonts.show_with_actual(
                &mut page.fg,
                text,
                actual,
                font,
                size,
                color,
                at,
                dir,
                1.0,
            );
        }
    }

    /// Writes a sequence of same-style LTR positioned pieces
    /// `(text, x, lead_shift, raw_scaled, extra_advance)` as a single PDF `TJ`
    /// array when all pieces share one embedded font run, falling back to
    /// individual text objects when fallback fonts or `/ActualText` are involved.
    #[expect(
        clippy::too_many_arguments,
        reason = "one justified text run needs each value"
    )]
    fn show_justified_text(
        &mut self,
        mark: Mark,
        pieces: &[(&str, f64, f64, f64, f64)],
        font: Font,
        size: f64,
        color: Rgb,
        y: f64,
        tz: f64,
        cjk_precise: bool,
        prefer_cjk: bool,
        family: Option<usize>,
    ) {
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);

        // Fast direct emission for justified CJK lines: resolves single-char
        // glyphs directly without temporary string formatting/re-parsing, uses
        // PDF `Tc` for the line's dominant inter-character spacing, and
        // coalesces consecutive zero-adjustment glyphs into one hex string.
        if cjk_precise && !pieces.is_empty() && family.is_none() {
            let mut fast_variant: Option<usize> = None;
            let mut fast_gids: Vec<(u16, f64, f64)> = Vec::with_capacity(pieces.len());
            let mut fast_ok = true;
            for (text, x, lead_shift, raw_scaled, _) in pieces {
                let mut it = text.chars();
                let (Some(ch), None) = (it.next(), it.next()) else {
                    fast_ok = false;
                    break;
                };
                let Some((v_idx, gid)) =
                    self.ts.fonts.resolve_single_glyph_cjk(ch, font, prefer_cjk)
                else {
                    fast_ok = false;
                    break;
                };
                if let Some(prev_v) = fast_variant {
                    if prev_v != v_idx {
                        fast_ok = false;
                        break;
                    }
                } else {
                    fast_variant = Some(v_idx);
                }
                fast_gids.push((gid, *x + *lead_shift, *raw_scaled));
            }
            if fast_ok
                && let Some(v_idx) = fast_variant
                && let Some(font_name) = self.ts.fonts.variant_name(v_idx)
            {
                let tz_scale = tz / 100.0;
                let denom = (size * tz_scale).max(1e-6);
                // Find the dominant inter-glyph gap via O(N) majority vote so
                // PDF `Tc` carries uniform CJK justification spacing with zero
                // per-character `TJ` overhead.
                let mut cand_q = 0i32;
                let mut votes = 0i32;
                for i in 0..fast_gids.len().saturating_sub(1) {
                    let gap = fast_gids[i + 1].1 - (fast_gids[i].1 + fast_gids[i].2);
                    let q = (gap * 1000.0).round() as i32;
                    if votes == 0 {
                        cand_q = q;
                        votes = 1;
                    } else if (q - cand_q).abs() <= 2 {
                        votes += 1;
                    } else {
                        votes -= 1;
                    }
                }
                let mut cand_sum = 0.0f64;
                let mut cand_matches = 0usize;
                for i in 0..fast_gids.len().saturating_sub(1) {
                    let gap = fast_gids[i + 1].1 - (fast_gids[i].1 + fast_gids[i].2);
                    let q = (gap * 1000.0).round() as i32;
                    if (q - cand_q).abs() <= 2 {
                        cand_sum += gap;
                        cand_matches += 1;
                    }
                }
                let tc_emitted = if cand_matches >= 3 && cand_q.abs() >= 5 {
                    let mean_gap = cand_sum / (cand_matches as f64);
                    let raw_tc = mean_gap / tz_scale.max(1e-6);
                    (raw_tc * 10_000.0).round() / 10_000.0
                } else {
                    0.0
                };
                let tc_scaled = tc_emitted * tz_scale;

                use std::fmt::Write as _;
                let [r, g, b] = color;
                let _ = write!(
                    page.fg,
                    "BT {} {} {} rg {} {} Td /{} {} Tf ",
                    super::pdf::Num(r),
                    super::pdf::Num(g),
                    super::pdf::Num(b),
                    super::pdf::Num(fast_gids[0].1),
                    super::pdf::Num(y),
                    font_name,
                    super::pdf::Num(size)
                );
                if tc_emitted != 0.0 {
                    push_tc_num(&mut page.fg, tc_emitted);
                    page.fg.push_str(" Tc ");
                }

                // Check whether any boundary still needs a `TJ` adjustment
                // relative to `tc_scaled`.
                let mut pdf_cursor = fast_gids[0].1;
                let mut any_adjust = false;
                for i in 0..fast_gids.len().saturating_sub(1) {
                    pdf_cursor += fast_gids[i].2 + tc_scaled;
                    let target = fast_gids[i + 1].1;
                    let adjust = (-(target - pdf_cursor) / denom * 1000.0).round() as i32;
                    if adjust != 0 {
                        any_adjust = true;
                        break;
                    }
                }

                if !any_adjust {
                    page.fg.push('<');
                    for &(gid, _, _) in &fast_gids {
                        push_hex_gid(&mut page.fg, gid);
                    }
                    page.fg.push_str("> Tj");
                } else {
                    page.fg.push_str("[<");
                    let mut pdf_cursor = fast_gids[0].1;
                    for (i, &(gid, _, raw_scaled)) in fast_gids.iter().enumerate() {
                        push_hex_gid(&mut page.fg, gid);
                        pdf_cursor += raw_scaled + tc_scaled;
                        if let Some(&(_, next_target, _)) = fast_gids.get(i + 1) {
                            let adjust =
                                (-(next_target - pdf_cursor) / denom * 1000.0).round() as i32;
                            if adjust != 0 {
                                page.fg.push_str("> ");
                                push_i64(&mut page.fg, i64::from(adjust));
                                page.fg.push_str(" <");
                                pdf_cursor -= f64::from(adjust) / 1000.0 * denom;
                            }
                        }
                    }
                    page.fg.push_str(">] TJ");
                }
                if tc_emitted != 0.0 {
                    page.fg.push_str(" 0 Tc");
                }
                page.fg.push_str(" ET\n");
                return;
            }
        }

        let mut rendered: Vec<String> = Vec::with_capacity(pieces.len());
        for (text, x, lead_shift, _, _) in pieces {
            let mut buf = String::new();
            if let Some(family) = family {
                self.ts.fonts.show_in_family(
                    &mut buf,
                    text,
                    font,
                    size,
                    color,
                    (*x + *lead_shift, y),
                    Direction::Ltr,
                    1.0,
                    Some(family),
                );
            } else if prefer_cjk {
                self.ts.fonts.show_prefer_cjk(
                    &mut buf,
                    text,
                    font,
                    size,
                    color,
                    (*x + *lead_shift, y),
                    Direction::Ltr,
                    1.0,
                );
            } else {
                self.ts.fonts.show(
                    &mut buf,
                    text,
                    font,
                    size,
                    color,
                    (*x + *lead_shift, y),
                    Direction::Ltr,
                    1.0,
                );
            }
            rendered.push(buf);
        }

        let mut first_prefix: Option<&str> = None;
        let mut expected_font: Option<&str> = None;
        let mut parts: Vec<(&str, f64, f64, f64, f64)> = Vec::with_capacity(rendered.len());
        let mut can_merge = true;

        for (raw, (_, x, lead_shift, raw_scaled, extra)) in rendered.iter().zip(pieces) {
            if raw.is_empty() {
                continue;
            }
            let Some((prefix, font_spec, glyph_body)) = parse_simple_show(raw) else {
                can_merge = false;
                break;
            };
            if let Some(prev_font) = expected_font {
                if prev_font != font_spec {
                    can_merge = false;
                    break;
                }
            } else {
                first_prefix = Some(prefix);
                expected_font = Some(font_spec);
            }
            parts.push((glyph_body, *x, *lead_shift, *raw_scaled, *extra));
        }

        if can_merge
            && let Some(prefix) = first_prefix
            && !parts.is_empty()
        {
            let denom = (size * (tz / 100.0)).max(1e-6);
            page.fg.push_str(prefix);
            page.fg.push('[');
            if cjk_precise {
                let mut pdf_cursor = parts[0].1 + parts[0].2;
                for (idx, &(body, _, _, raw_scaled, _)) in parts.iter().enumerate() {
                    if idx > 0 {
                        page.fg.push(' ');
                    }
                    page.fg.push_str(body);
                    pdf_cursor += raw_scaled;
                    if let Some(&(_, next_x, next_lead, _, _)) = parts.get(idx + 1) {
                        let target = next_x + next_lead;
                        let adjust = (-(target - pdf_cursor) / denom * 1000.0).round() as i32;
                        if adjust != 0 {
                            page.fg.push(' ');
                            push_i64(&mut page.fg, i64::from(adjust));
                            pdf_cursor -= f64::from(adjust) / 1000.0 * denom;
                        }
                    }
                }
            } else {
                for (idx, &(body, _, _, _, extra)) in parts.iter().enumerate() {
                    if idx > 0 {
                        page.fg.push(' ');
                    }
                    page.fg.push_str(body);
                    if idx + 1 < parts.len() {
                        let adjust = (-extra / denom * 1000.0).round() as i32;
                        if adjust != 0 {
                            page.fg.push(' ');
                            push_i64(&mut page.fg, i64::from(adjust));
                        }
                    }
                }
            }
            page.fg.push_str("] TJ ET\n");
        } else {
            for raw in rendered {
                page.fg.push_str(&raw);
            }
        }
    }

    /// Draws a vector checkbox into the foreground of the current page,
    /// wrapped in `/ActualText` with an invisible glyph outside artifact
    /// content so copy-paste, Poppler extraction, and accessibility preserve
    /// the Unicode ballot-box character.
    fn draw_checkbox(
        &mut self,
        mark: Mark,
        kind: Checkbox,
        size: f64,
        advance: f64,
        color: Rgb,
        at: (f64, f64),
    ) {
        let artifact = self.tags.is_artifact() || mark == Mark::Artifact;
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        write_checkbox_ops(
            &mut page.fg,
            &mut self.ts.fonts,
            kind,
            size,
            advance,
            color,
            at,
            artifact,
        );
    }

    /// Interns a style and adds the NFC-normalized words of a text.
    fn words(&mut self, out: &mut Vec<Piece>, text: &str, style: &RunStyle) -> Result<()> {
        let id = self.ts.intern(style)?;
        let norm = normalize_nfc(text);
        push_words_with(
            out,
            &norm,
            id,
            style.caps,
            self.s.line_break,
            self.s.word_break,
        );
        Ok(())
    }

    fn effective_dir(&self) -> Option<Direction> {
        self.dir_stack.last().copied()
    }

    // Vertical flow.

    fn flow_pos(&self) -> FlowPos {
        FlowPos {
            page: self.page,
            col: self.col,
            col_dx: self.col_dx,
            col_top: self.col_top,
            page_top: self.page_top,
            y: self.y,
        }
    }

    fn switch_page(&mut self, target: usize) {
        let old = self.page;
        if old != target {
            let old_len = if let Some(p) = self.pages.get_mut(old) {
                self.tags.close(&mut p.fg);
                p.len()
            } else {
                0
            };
            let target_len = self.pages.get(target).map_or(0, PageBuf::len);
            self.content_bytes = self
                .content_bytes
                .saturating_add(old_len)
                .saturating_sub(target_len);
            self.page = target;
        }
    }

    fn switch_pos(&mut self, pos: FlowPos) {
        let old = self.page;
        if let Some(p) = self.pages.get_mut(old) {
            self.tags.set_offset(&mut p.fg, pos.col_dx);
        }
        self.switch_page(pos.page);
        self.col = pos.col;
        self.col_dx = pos.col_dx;
        self.col_top = pos.col_top;
        self.page_top = pos.page_top;
        self.y = pos.y;
        self.pending_gap = 0.0;
    }

    fn total_frame_pad(&self) -> f64 {
        self.outer_frame_pad
            + self
                .frames
                .iter()
                .map(|frame| frame.kind.padding())
                .sum::<f64>()
    }

    fn max_frame_pad(&self) -> f64 {
        ((self.top() - self.bottom() - self.body_lh()).max(0.0)) * 0.5
    }

    fn reserved_bottom_pad(&self) -> f64 {
        self.total_frame_pad().min(self.max_frame_pad())
    }

    fn content_bottom(&self) -> f64 {
        self.bottom() + self.reserved_bottom_pad()
    }

    fn gap(&mut self, gap: f64) {
        self.pending_gap = self.pending_gap.max(gap);
    }

    fn flush_gap(&mut self) {
        if !self.at_top() {
            let floor = self.content_bottom();
            if self.y >= floor {
                self.y = (self.y - self.pending_gap).max(floor);
            } else {
                self.y -= self.pending_gap;
            }
        }
        self.pending_gap = 0.0;
    }

    fn ensure(&mut self, height: f64) -> Result<()> {
        if self.y - height < self.content_bottom() - 0.01 && !self.at_top() {
            self.new_page()?;
        }
        Ok(())
    }

    /// Draws the active frames on the outgoing page or column before a break,
    /// stepping each enclosing frame below its inner frame by its bottom padding
    /// while staying above the content area bottom when content fit above it.
    fn draw_outgoing_frames(&mut self) {
        if self.frames.is_empty() {
            return;
        }
        let max_pad = self.max_frame_pad();
        let mut prefix_pads = Vec::with_capacity(self.frames.len());
        let mut pad_acc = self.outer_frame_pad;
        for frame in &self.frames {
            prefix_pads.push(pad_acc.min(max_pad));
            pad_acc += frame.kind.padding();
        }
        let mut bottoms = vec![0.0; self.frames.len()];
        let mut bottom = self.y;
        for ((frame, &pad), slot) in self.frames.iter().zip(&prefix_pads).zip(&mut bottoms).rev() {
            let floor = (self.bottom() + pad).min(self.y);
            bottom = (bottom - frame.kind.padding()).max(floor);
            *slot = bottom;
        }
        let frames = self.frames.clone();
        for (frame, bottom) in frames.into_iter().zip(bottoms) {
            self.draw_frame(frame, frame.top, bottom);
        }
    }

    fn new_page(&mut self) -> Result<()> {
        self.ctx.check_deadline()?;
        if self.columns_on && self.col + 1 < self.s.columns {
            return self.next_column();
        }
        self.new_physical_page()
    }

    /// Advances directly to column 0 of the next physical page, finishing all
    /// columns on the current page (used by CSS `break-before: page|left|right`).
    fn new_physical_page(&mut self) -> Result<()> {
        self.ctx.check_deadline()?;
        let next = self.page + 1;
        if next >= self.pages.len() && self.pages.len() >= self.s.max_pages {
            return Err(pdf_err(cat_u2(
                "The document needs more than ",
                self.s.max_pages as u64,
                " pages. Increase the limit with -V pdf-max-pages=N (up to ",
                MAX_EMBEDDED_MAX_PAGES as u64,
                ") or shorten the document.",
            )));
        }
        self.draw_outgoing_frames();
        let old = self.page;
        let (old_box_x, old_box_w) = self.content_box();
        if let Some(p) = self.pages.get_mut(old) {
            self.tags.set_offset(&mut p.fg, 0.0);
        }
        if next >= self.pages.len() {
            self.pages.push(PageBuf::default());
        }
        self.switch_page(next);
        self.check_size()?;
        let (new_box_x, new_box_w) = self.content_box();
        self.y = self.top();
        self.col = 0;
        self.col_dx = 0.0;
        self.col_top = self.y;
        self.y -= self.outer_frame_pad.min(self.max_frame_pad());
        self.reopen_frames(old_box_x, old_box_w, new_box_x, new_box_w);
        Ok(())
    }

    /// Moves the flow to the top of the next column of the page. The new
    /// column draws with a translation, so the layout keeps the
    /// coordinates of the first column.
    fn next_column(&mut self) -> Result<()> {
        self.draw_outgoing_frames();
        let index = self.page_index();
        self.col += 1;
        let (box_x, w) = self.content_box();
        self.col_dx = self.col as f64 * (w + self.current_column_gap());
        if let Some(p) = self.pages.get_mut(index) {
            self.tags.set_offset(&mut p.fg, self.col_dx);
        }
        self.y = self.col_top - self.outer_frame_pad.min(self.max_frame_pad());
        self.reopen_frames(box_x, w, box_x, w);
        Ok(())
    }

    fn reopen_frames(&mut self, old_box_x: f64, old_box_w: f64, new_box_x: f64, new_box_w: f64) {
        let dx = new_box_x - old_box_x;
        let dw = new_box_w - old_box_w;
        let new_right = new_box_x + new_box_w;
        let max_pad = self.max_frame_pad();
        let mut used_pad = self.outer_frame_pad.min(max_pad);
        for frame in &mut self.frames {
            frame.x += dx;
            if dw.abs() >= 0.01 {
                if self.frame_z == 0 {
                    let max_w = (new_right - frame.x).max(1.0);
                    frame.w = (frame.w + dw).clamp(1.0, max_w);
                } else {
                    if frame.x >= new_right - 1.0 {
                        frame.x = new_box_x;
                    }
                    frame.w = frame.w.min((new_right - frame.x).max(1.0)).max(1.0);
                }
            }
            frame.top = self.y;
            let next_used = (used_pad + frame.kind.padding()).min(max_pad);
            self.y -= (next_used - used_pad).max(0.0);
            used_pad = next_used;
        }
        self.page_top = self.y;
    }

    /// Stops the layout when the finished pages and the current page
    /// together pass the output limit.
    fn check_size(&mut self) -> Result<()> {
        let current = self.page().len();
        if self.content_bytes.saturating_add(current) > self.output_limit {
            return Err(pdf_err(cat_u(
                "The PDF output exceeds ",
                self.output_limit as u64,
                " bytes.",
            )));
        }
        Ok(())
    }

    fn begin_frame(&mut self, kind: FrameKind, x: f64, w: f64, min_height: f64) -> Result<()> {
        self.flush_gap();
        self.ensure(min_height)?;
        let at_top = self.at_top();
        let frame_x = self.shift_x(x);
        let frame_w = self.effective_width(x, w);
        self.frames.push(Frame {
            kind,
            x: frame_x,
            w: frame_w,
            top: self.y,
            z: self.frame_z + self.frames.len() + 1,
        });
        self.y -= kind.padding();
        // A frame that opens at the top of a page keeps the page top inside
        // the frame, so the first block does not break the page again.
        if at_top {
            self.page_top = self.y;
        }
        Ok(())
    }

    fn end_frame(&mut self) {
        self.pending_gap = 0.0;
        if let Some(frame) = self.frames.pop() {
            self.y -= frame.kind.padding();
            self.draw_frame(frame, frame.top, self.y);
        }
        let gap = self.para_gap();
        self.gap(gap);
    }

    fn draw_frame(&mut self, frame: Frame, top: f64, bottom: f64) {
        let height = top - bottom;
        if height < 0.5 {
            return;
        }
        let out = self.bg(frame.z);
        match frame.kind {
            FrameKind::Quote => fill(out, QUOTE_BAR, frame.x, bottom, 2.5, height),
            FrameKind::Callout { accent, fill: tint } => {
                fill(out, tint, frame.x, bottom, frame.w, height);
                fill(out, accent, frame.x, bottom, 3.0, height);
            }
            FrameKind::Code {
                fill: bg,
                border: stroke,
            } => {
                fill(out, bg, frame.x, bottom, frame.w, height);
                stroke_rect(out, stroke, frame.x, bottom, frame.w, height);
            }
            FrameKind::Box {
                fill: bg,
                border,
                radius,
                ..
            } => {
                if radius > 0.01 {
                    if let Some(color) = bg {
                        fill_rounded_rect(out, color, frame.x, bottom, frame.w, height, radius);
                    }
                    if let Some((color, width)) = border {
                        stroke_rounded_rect(
                            out, color, width, frame.x, bottom, frame.w, height, radius,
                        );
                    }
                } else {
                    if let Some(color) = bg {
                        fill(out, color, frame.x, bottom, frame.w, height);
                    }
                    if let Some((color, width)) = border {
                        stroke_rect_width(out, color, width, frame.x, bottom, frame.w, height);
                    }
                }
            }
        }
    }

    // Styles and inline flattening.

    fn style(&mut self, size: f64) -> RunStyle {
        let mut style = RunStyle {
            cjk: 0,
            size,
            bold: false,
            italic: false,
            mono: false,
            family: None,
            caps: false,
            color: self.s.color,
            underline: false,
            strike: false,
            bg: None,
            scale: 1.0,
            rise: 0.0,
            link: None,
            emphasis: self.s.text_emphasis,
        };
        for change in &self.mods {
            match change {
                Mod::Inserted => {
                    style.color = INSERTED;
                    style.underline = true;
                }
                Mod::Deleted => {
                    style.color = DELETED;
                    style.strike = true;
                }
                Mod::Caption => {
                    style.color = MUTED;
                    style.italic = true;
                }
                Mod::Style(div_style) => {
                    if let Some(color) = div_style.color {
                        style.color = color;
                    }
                    if let Some(bold) = div_style.bold {
                        style.bold = bold;
                    }
                    if let Some(italic) = div_style.italic {
                        style.italic = italic;
                    }
                    if let Some(family) = &div_style.family {
                        style.mono = family.mono;
                        style.family = self.ts.fonts_mut().resolve_family(&family.names);
                    }
                    style.underline |= div_style.underline;
                    style.strike |= div_style.strike;
                }
            }
        }
        style
    }

    fn inlines(
        &mut self,
        inlines: &'d [Inline],
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
    ) -> Result<()> {
        self.inline_pieces(inlines, style, depth, out, false)
    }

    fn inline_pieces(
        &mut self,
        inlines: &'d [Inline],
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<()> {
        if depth > self.max_depth {
            return self.words(out, &stringify(inlines), style);
        }
        let first_piece = out.len();
        let mut current = style.clone();
        let mut hidden = false;
        // The styles and hidden state before each open HTML tag of this list.
        let mut open: Vec<(String, RunStyle, bool)> = Vec::new();
        let mut prev_redline: Option<u8> = None;
        struct RubyAccum {
            base: String,
            annotation: String,
            base_style: RunStyle,
            in_rt: bool,
            in_rp: bool,
        }
        let mut ruby: Option<RubyAccum> = None;
        let flush_ruby =
            |layout: &mut Self, acc: &mut RubyAccum, out: &mut Vec<Piece>| -> Result<()> {
                if acc.base.is_empty() && acc.annotation.is_empty() {
                    return Ok(());
                }
                let base = normalize_nfc(&acc.base).into_owned();
                let annotation = normalize_nfc(&acc.annotation).into_owned();
                acc.base.clear();
                acc.annotation.clear();
                if annotation.is_empty() {
                    return layout.words(out, &base, &acc.base_style);
                }
                let style_id = layout.ts.intern(&acc.base_style)?;
                let base_width = layout.ts.measure(&base, style_id);
                let ruby_size = (acc.base_style.font_size() * 0.42).max(4.0);
                let ruby_width =
                    layout.ts.fonts.measure(&annotation, acc.base_style.font()) * ruby_size;
                let width = base_width.max(ruby_width);
                out.push(Piece::Ruby(RubyPiece {
                    base,
                    annotation,
                    style: style_id,
                    base_width,
                    ruby_width,
                    width,
                    ruby_size,
                    left_overhang: 0.0,
                    right_overhang: 0.0,
                }));
                Ok(())
            };
        for inline in inlines {
            if let Inline::RawInline(b) = inline
                && inline_html::is_html(&b.0.0)
            {
                prev_redline = None;
                for event in inline_html::events(&b.1) {
                    match event {
                        Event::Open(name, tag) => {
                            if !hidden {
                                match &tag {
                                    Tag::Ruby => {
                                        ruby = Some(RubyAccum {
                                            base: String::new(),
                                            annotation: String::new(),
                                            base_style: current.clone(),
                                            in_rt: false,
                                            in_rp: false,
                                        });
                                        continue;
                                    }
                                    Tag::RubyBase => {
                                        if let Some(acc) = ruby.as_mut() {
                                            if !acc.base.is_empty() && !acc.annotation.is_empty() {
                                                flush_ruby(self, acc, out)?;
                                            }
                                            acc.in_rt = false;
                                            acc.in_rp = false;
                                        }
                                        continue;
                                    }
                                    Tag::RubyText => {
                                        if let Some(acc) = ruby.as_mut() {
                                            acc.in_rt = true;
                                            acc.in_rp = false;
                                        }
                                        continue;
                                    }
                                    Tag::RubyParen => {
                                        if let Some(acc) = ruby.as_mut() {
                                            acc.in_rp = true;
                                        }
                                        continue;
                                    }
                                    _ => {}
                                }
                            }
                            let mut next = current.clone();
                            self.apply_tag(&tag, &mut next);
                            let mut next_hidden = hidden;
                            if let Tag::Span(attr) = &tag
                                && self.is_hidden_attr("span", attr)
                            {
                                next_hidden = true;
                            }
                            open.push((
                                name,
                                std::mem::replace(&mut current, next),
                                std::mem::replace(&mut hidden, next_hidden),
                            ));
                        }
                        Event::Close(name) => {
                            if !hidden && ruby.is_some() {
                                match name.as_str() {
                                    "ruby" => {
                                        if let Some(mut acc) = ruby.take() {
                                            flush_ruby(self, &mut acc, out)?;
                                        }
                                        continue;
                                    }
                                    "rt" => {
                                        if let Some(acc) = ruby.as_mut() {
                                            acc.in_rt = false;
                                            if !acc.base.is_empty() {
                                                flush_ruby(self, acc, out)?;
                                            }
                                        }
                                        continue;
                                    }
                                    "rp" => {
                                        if let Some(acc) = ruby.as_mut() {
                                            acc.in_rp = false;
                                        }
                                        continue;
                                    }
                                    "rb" => continue,
                                    _ => {}
                                }
                            }
                            if let Some(position) =
                                open.iter().rposition(|(tag, _, _)| *tag == name)
                                && let Some((_, saved_style, saved_hidden)) = open.get(position)
                            {
                                current = saved_style.clone();
                                hidden = *saved_hidden;
                                open.truncate(position);
                            }
                        }
                        Event::Break => {
                            if !hidden && ruby.is_none() {
                                out.push(Piece::Break);
                            }
                        }
                        Event::Text(text) => {
                            if !hidden {
                                if let Some(acc) = ruby.as_mut() {
                                    if !acc.in_rp {
                                        if acc.in_rt {
                                            acc.annotation.push_str(&text);
                                        } else {
                                            if acc.base.is_empty() {
                                                acc.base_style = current.clone();
                                            }
                                            acc.base.push_str(&text);
                                        }
                                    }
                                } else {
                                    self.words(out, &text, &current)?;
                                }
                            }
                        }
                        Event::Ignored(name) if !measure => {
                            self.html_ignored.push(name);
                        }
                        Event::Ignored(_) => {}
                    }
                }
                continue;
            }
            if !hidden {
                if let Some(acc) = ruby.as_mut() {
                    if !acc.in_rp {
                        let s = stringify(slice::from_ref(inline));
                        if acc.in_rt {
                            acc.annotation.push_str(&s);
                        } else {
                            if acc.base.is_empty() {
                                acc.base_style = current.clone();
                            }
                            acc.base.push_str(&s);
                        }
                    }
                    continue;
                }
                let curr_redline = redline_span_kind(inline);
                if let (Some(prev), Some(curr)) = (prev_redline, curr_redline)
                    && prev != curr
                    && needs_redline_gap(out, inline)
                {
                    out.push(Piece::Space(self.ts.intern(&current)?));
                }
                self.inline(inline, &current, depth, out, measure)?;
                prev_redline = curr_redline;
            }
        }
        if let Some(mut acc) = ruby.take() {
            flush_ruby(self, &mut acc, out)?;
        }
        if depth == 0 {
            self.cjk_run_faces(out.get_mut(first_piece..).unwrap_or(&mut []))?;
        }
        Ok(())
    }

    /// Gives each run of CJK text in `pieces` one CJK face (see
    /// [`Fonts::cjk_run_font`]). A letter of a different script, such as a
    /// Latin word, ends a run.
    fn cjk_run_faces(&mut self, pieces: &mut [Piece]) -> Result<()> {
        if !self.ts.fonts.cjk_runs() {
            return Ok(());
        }
        let mut run: Vec<usize> = Vec::new();
        for index in 0..=pieces.len() {
            let (ends_run, has_cjk) = match pieces.get(index) {
                Some(Piece::Text(text, _)) => (
                    text.chars()
                        .any(|c| cjk::classify_char(c) == cjk::CjkClass::Alpha),
                    cjk::has_cjk(text),
                ),
                Some(_) => (false, false),
                None => (true, false),
            };
            if ends_run {
                self.cjk_run_face(pieces, &run)?;
                run.clear();
            }
            if has_cjk {
                run.push(index);
            }
        }
        Ok(())
    }

    /// Gives the text pieces `run` of each font family one CJK face.
    fn cjk_run_face(&mut self, pieces: &mut [Piece], run: &[usize]) -> Result<()> {
        let mut families: Vec<(Font, String)> = Vec::new();
        for &index in run {
            let Some(Piece::Text(text, id)) = pieces.get(index) else {
                continue;
            };
            let font = self.ts.style(*id).font();
            match families.iter_mut().find(|(f, _)| *f == font) {
                Some((_, all)) => all.push_str(text),
                None => families.push((font, text.clone())),
            }
        }
        for (font, text) in families {
            let cjk = self.ts.fonts.cjk_run_font(font, &text).cjk();
            if cjk == 0 {
                continue;
            }
            for &index in run {
                let Some(Piece::Text(_, id)) = pieces.get_mut(index) else {
                    continue;
                };
                let mut style = self.ts.style(*id).clone();
                if style.font() != font {
                    continue;
                }
                style.cjk = cjk;
                *id = self.ts.intern(&style)?;
            }
        }
        Ok(())
    }

    fn inline(
        &mut self,
        inline: &'d Inline,
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<()> {
        let mut inner = style.clone();
        match inline {
            Inline::Str(text) => self.words(out, text, style)?,
            Inline::Space | Inline::SoftBreak => out.push(Piece::Space(self.ts.intern(style)?)),
            Inline::LineBreak => out.push(Piece::Break),
            Inline::Emph(children) => {
                inner.italic = !inner.italic;
                self.inline_pieces(children, &inner, depth + 1, out, measure)?;
            }
            Inline::Strong(children) => {
                inner.bold = true;
                self.inline_pieces(children, &inner, depth + 1, out, measure)?;
            }
            Inline::Underline(children) => {
                inner.underline = true;
                self.inline_pieces(children, &inner, depth + 1, out, measure)?;
            }
            Inline::Strikeout(children) => {
                inner.strike = true;
                self.inline_pieces(children, &inner, depth + 1, out, measure)?;
            }
            Inline::Superscript(children) => {
                inner.rise += 0.33 * inner.scale;
                inner.scale *= 0.7;
                self.inline_pieces(children, &inner, depth + 1, out, measure)?;
            }
            Inline::Subscript(children) => {
                inner.rise -= 0.15 * inner.scale;
                inner.scale *= 0.7;
                self.inline_pieces(children, &inner, depth + 1, out, measure)?;
            }
            Inline::SmallCaps(children) => {
                inner.caps = true;
                self.inline_pieces(children, &inner, depth + 1, out, measure)?;
            }
            Inline::Quoted(kind, children) => {
                let (open, close) = match kind {
                    QuoteType::SingleQuote => ("\u{2018}", "\u{2019}"),
                    QuoteType::DoubleQuote => ("\u{201C}", "\u{201D}"),
                };
                self.words(out, open, style)?;
                self.inline_pieces(children, style, depth + 1, out, measure)?;
                self.words(out, close, style)?;
            }
            Inline::Cite(b) => {
                let (_, children) = &**b;
                self.inline_pieces(children, style, depth + 1, out, measure)?
            }
            Inline::Code(b) => {
                let (attr, text) = &**b;
                if self.is_hidden_attr("code", attr) {
                    return Ok(());
                }
                inner.mono = true;
                inner.bg = Some(PILL);
                inner.scale *= 0.92;
                self.words(out, text, &inner)?;
            }
            Inline::Math(kind, text) => {
                let display = *kind == MathType::DisplayMath;
                if display {
                    out.push(Piece::Break);
                }
                match self.formula(text, display, &inner, measure)? {
                    Some(piece) => out.push(Piece::Math(piece)),
                    None => {
                        inner.italic = true;
                        self.words(out, &tex_to_text(text), &inner)?;
                    }
                }
                if display {
                    out.push(Piece::Break);
                }
            }
            Inline::RawInline(b) => {
                let (format, text) = &**b;
                if !measure && inline_html::is_html(&format.0) {
                    for name in inline_html::tag_names(text) {
                        self.html_ignored.push(name);
                    }
                } else if latex_boundary::is_latex(&format.0) {
                    self.raw_latex_inline(text, style, out, measure)?;
                }
            }
            Inline::Link(b) => {
                let (link_attr, children, target) = &**b;
                if self.is_hidden_attr("a", link_attr) {
                    return Ok(());
                }
                let parsed_target = link_target(&target.url);
                let anchor_id = match &parsed_target {
                    Some(LinkTarget::Anchor(id)) => Some(id.clone()),
                    _ => None,
                };
                let link_idx = if let Some(parsed) = parsed_target.filter(|_| !measure) {
                    let idx = self.links.len();
                    inner.link = Some(idx);
                    inner.color = LINK;
                    let text = stringify(children);
                    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                    self.links.push(LinkInfo {
                        target: parsed,
                        text,
                    });
                    Some(idx)
                } else {
                    None
                };
                let before_text = self.emit_link_pseudo(
                    LinkPseudoPos::Before,
                    link_attr,
                    anchor_id.as_deref(),
                    &inner,
                    out,
                    !measure,
                )?;
                self.inline_pieces(children, &inner, depth + 1, out, measure)?;
                self.pending_leader = None;
                let after_text = self.emit_link_pseudo(
                    LinkPseudoPos::After,
                    link_attr,
                    anchor_id.as_deref(),
                    &inner,
                    out,
                    !measure,
                )?;
                // A `leader()` at the start of `::after` marks the trailing page
                // number text as a table of contents page number.
                if let Some(Piece::Text(text, style)) = out.last_mut()
                    && let Some(leader) = self.pending_leader.take()
                    && !text.is_empty()
                {
                    let page = Piece::TocPage(std::mem::take(text), *style, leader);
                    out.pop();
                    out.push(page);
                }
                if let Some(idx) = link_idx
                    && let Some(link_info) = self.links.get_mut(idx)
                    && link_info.text.is_empty()
                {
                    let generated = cat3(&before_text, " ", &after_text);
                    let generated = generated.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !generated.is_empty() {
                        link_info.text = generated;
                    } else if !target.title.trim().is_empty() {
                        link_info.text = target
                            .title
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ");
                    } else if !target.url.trim().is_empty() {
                        link_info.text = target.url.trim().to_owned();
                    }
                }
            }
            Inline::Image(b) => {
                let (attr, alt, target) = &**b;
                if self.is_hidden_attr("img", attr) {
                    return Ok(());
                }
                let alt = image_alt(alt, &target.title);
                if let Some(piece) = self.image_piece(attr, &alt, &target.url, style)? {
                    out.push(Piece::Image(piece));
                } else {
                    inner.color = MUTED;
                    inner.italic = true;
                    let label = if alt.is_empty() {
                        "[image]".to_owned()
                    } else {
                        cat3("[", &alt, "]")
                    };
                    self.words(out, &label, &inner)?;
                }
            }
            Inline::Note(_) if measure => {
                inner.scale *= 0.7;
                self.words(out, "9", &inner)?;
            }
            Inline::Note(blocks) => {
                self.notes.push(blocks);
                let number = self.notes.len();
                inner.link = Some(self.links.len());
                self.links.push(LinkInfo {
                    target: LinkTarget::Note(number - 1),
                    text: cat_u("Note ", number as u64, ""),
                });
                inner.color = LINK;
                inner.rise += 0.33 * inner.scale;
                inner.scale *= 0.7;
                inner.underline = false;
                inner.strike = false;
                out.push(Piece::Text(number.to_string(), self.ts.intern(&inner)?));
            }
            Inline::Span(b) => {
                let (attr, children) = &**b;
                if self.is_hidden_attr("span", attr) {
                    return Ok(());
                }
                if !measure && !attr.id.is_empty() {
                    out.push(Piece::Anchor(attr.id.to_string()));
                }
                self.apply_classes(attr, &mut inner);
                let span_dir = attr_direction(attr);
                if let Some(dir) = span_dir {
                    let iso = match dir {
                        Direction::Rtl => "\u{2067}",
                        Direction::Ltr => "\u{2066}",
                    };
                    out.push(Piece::Text(iso.to_owned(), self.ts.intern(&inner)?));
                }
                self.inline_pieces(children, &inner, depth + 1, out, measure)?;
                if span_dir.is_some() {
                    out.push(Piece::Text("\u{2069}".to_owned(), self.ts.intern(&inner)?));
                }
            }
        }
        Ok(())
    }

    /// The printed page number of 0-based `page_index`: the page counter of
    /// the final layout, plus the pages prepended before the body.
    fn printed_page(&self, page_index: usize) -> u64 {
        let count = self.known_page_count.max(self.pages.len());
        let counters = PageCounter::compute(&self.s.sheet.page, &self.page_names, count);
        if page_index <= self.page {
            return self.s.prepend_pages as u64 + counters.get(page_index);
        }
        // A forward reference lands on a page this pass has not laid out yet,
        // so take its counter from the previous pass's names.
        let known = PageCounter::compute(&self.s.sheet.page, &self.known_page_names, count);
        self.s.prepend_pages as u64 + known.get(page_index)
    }

    /// Appends CSS `::before` / `::after` generated content for a link,
    /// resolving `target-counter(attr(href), page)` from the anchor page map,
    /// and returns the emitted text.
    fn emit_link_pseudo(
        &mut self,
        pos: LinkPseudoPos,
        link_attr: &Attr,
        anchor_id: Option<&str>,
        base: &RunStyle,
        out: &mut Vec<Piece>,
        record_use: bool,
    ) -> Result<String> {
        if self.s.sheet.link_pseudo.is_empty() {
            return Ok(String::new());
        }
        let is_internal = anchor_id.is_some();
        let mut matched: Option<usize> = None;
        for (idx, rule) in self.s.sheet.link_pseudo.iter().enumerate() {
            if rule.matches(
                pos,
                link_attr,
                is_internal,
                &self.ancestor_classes,
                &self.ancestor_ids,
            ) {
                matched = Some(idx);
            }
        }
        let Some(rule) = matched
            .and_then(|idx| self.s.sheet.link_pseudo.get(idx))
            .cloned()
        else {
            return Ok(String::new());
        };
        // A `leader()` is not text. Its width comes from the line, so the layout
        // records it and `inline_pieces` turns the following page number into a
        // `Piece::TocPage`. The leader must open the content to take effect.
        if pos == LinkPseudoPos::After
            && matches!(rule.content.first(), Some(ContentItem::Leader(_)))
        {
            self.pending_leader = rule.leader;
        }
        let mut text = String::new();
        for item in &rule.content {
            if text.len() >= MAX_GENERATED_TEXT_BYTES {
                break;
            }
            match item {
                ContentItem::Leader(_) => {}
                ContentItem::Text(s) => push_bounded(&mut text, s, MAX_GENERATED_TEXT_BYTES),
                ContentItem::TargetCounterPage(style) => {
                    if let Some(id) = anchor_id {
                        if record_use {
                            self.used_target_anchors.insert(id.to_owned());
                        }
                        if let Some(&page) = self.anchor_pages.get(id) {
                            push_bounded(
                                &mut text,
                                &style.format(self.printed_page(page)),
                                MAX_GENERATED_TEXT_BYTES,
                            );
                        } else if self.dry_run {
                            text.push_str("00");
                        } else {
                            text.push('0');
                        }
                    }
                }
                ContentItem::CounterPage(style) => {
                    push_bounded(
                        &mut text,
                        &style.format(self.printed_page(self.page_index())),
                        MAX_GENERATED_TEXT_BYTES,
                    );
                }
                ContentItem::CounterPages => {
                    let total = self.known_page_count.max(self.pages.len()).max(1);
                    push_u64(&mut text, total as u64);
                }
                ContentItem::CounterGroupPages => {
                    let total = self.known_page_count.max(self.pages.len()).max(1);
                    let len = self
                        .page_names
                        .group_len(self.page_index(), total)
                        .unwrap_or(total);
                    push_u64(&mut text, len as u64);
                }
                ContentItem::StringRef(name, policy) => {
                    let resolved = self.resolve_string(name, *policy, self.page_index());
                    push_bounded(&mut text, &resolved, MAX_GENERATED_TEXT_BYTES);
                }
            }
        }
        if text.is_empty() {
            return Ok(String::new());
        }
        let mut style = base.clone();
        if let Some(color) = rule.color {
            style.color = color;
        }
        if let Some(bold) = rule.bold {
            style.bold = bold;
        }
        if let Some(italic) = rule.italic {
            style.italic = italic;
        }
        if let Some(size) = rule.font_size {
            style.size = size.resolve(base.size);
        }
        self.words(out, &text, &style)?;
        Ok(text)
    }

    /// Loads an image and returns it at the size that its attributes ask
    /// for. Returns `None` when the PDF must show the alt text.
    fn image_piece(
        &mut self,
        attr: &Attr,
        alt: &str,
        url: &str,
        style: &RunStyle,
    ) -> Result<Option<ImagePiece>> {
        let Some(index) = self.images.load(self.ctx, url)? else {
            return Ok(None);
        };
        let (_, content_w) = self.content_box();
        let content_h = self.top() - self.bottom();
        let image = self.images.get(index);
        let natural = image.natural;
        let (width, height) = requested_size(attr, natural, (content_w, content_h));
        let align = self.image_align(attr);
        Ok(Some(ImagePiece {
            index,
            width,
            height,
            alt: alt.to_owned(),
            style: self.ts.intern(style)?,
            size: style.font_size(),
            align,
            baseline: image.baseline.map(|b| b * height / natural.1.max(0.01)),
        }))
    }

    fn image_align(&self, attr: &Attr) -> Option<VerticalAlign> {
        let mut align = None;
        for (key, value) in &attr.attributes {
            if key.eq_ignore_ascii_case("style") {
                let decls = css::declarations(value);
                let mut rule = BoxRule::default();
                css::parse_box_declarations(&decls, &mut rule);
                align = rule.vertical_align.or(align);
            }
        }
        align.or_else(|| self.resolve_element_box_rule("img", attr).vertical_align)
    }

    /// Lays out a formula with the embedded fonts. Returns `None` and
    /// gives the warning `W_PDF_MATH_FALLBACK` when the formula does not
    /// lay out, so the caller writes its text form.
    fn formula(
        &mut self,
        tex: &str,
        display: bool,
        style: &RunStyle,
        measure: bool,
    ) -> Result<Option<MathPiece>> {
        let expanded = self.s.macros.expand(tex);
        let depth = self.ctx.limits.max_nesting_depth.clamp(8, 256);
        match math::layout_tex(&expanded, display, depth, &self.ts.fonts) {
            Ok(list) if list.width.is_finite() && list.width > 0.0 => {
                let size = style.font_size();
                let piece = MathPiece {
                    index: self.formulas.len(),
                    width: list.width * size,
                    ascent: list.ascent * size,
                    descent: list.descent * size,
                    display,
                    style: self.ts.intern(style)?,
                };
                if !measure {
                    self.formulas.push(Formula {
                        list,
                        tex: tex.to_owned(),
                        display,
                    });
                }
                Ok(Some(piece))
            }
            Ok(_) => Ok(None),
            Err(_) if measure => Ok(None),
            Err(error) => {
                self.pending_diagnostics.push(
                    Diagnostic::warning(
                        "W_PDF_MATH_FALLBACK",
                        concat_parts(&[
                            "The embedded PDF engine cannot typeset the formula ",
                            &short(tex),
                            ": ",
                            &error.detail(&expanded),
                            ". The PDF shows its text form.",
                        ]),
                    )
                    .with_help("Check the TeX syntax of the formula."),
                );
                Ok(None)
            }
        }
    }

    /// Adds the pieces of a raw LaTeX inline. Commands that the engine
    /// does not support give the warning `W_PDF_UNSUPPORTED_RAW_LATEX`.
    fn raw_latex_inline(
        &mut self,
        text: &str,
        style: &RunStyle,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<()> {
        let mut unknown = Vec::new();
        for item in latex_boundary::parse(text, self.s.font_size) {
            match item {
                Tex::Run(run) => {
                    let mut inner = style.clone();
                    inner.bold |= run.bold;
                    inner.italic ^= run.italic;
                    inner.mono |= run.mono;
                    if run.mono {
                        inner.family = None;
                    }
                    self.words(out, &run.text, &inner)?;
                }
                Tex::Break => out.push(Piece::Break),
                Tex::Package { name, .. } if latex_boundary::is_supported_package(&name) => {}
                Tex::Package { .. } => unknown.push("usepackage".to_owned()),
                Tex::Unknown(name) => unknown.push(name),
                Tex::Env { name, .. } => unknown.push(cat3("begin{", &name, "}")),
                Tex::PageBreak | Tex::VSpace(_) | Tex::Define { .. } => {}
            }
        }
        if !measure {
            self.unsupported_latex(unknown);
        }
        Ok(())
    }

    /// Gives the warning `W_PDF_UNSUPPORTED_RAW_LATEX` for commands.
    fn unsupported_latex(&mut self, names: Vec<String>) {
        let mut shown: Vec<String> = Vec::new();
        let mut more = false;
        for name in names {
            if shown.contains(&name) {
                continue;
            }
            if shown.len() < 5 {
                shown.push(name);
            } else {
                more = true;
            }
        }
        if shown.is_empty() {
            return;
        }
        let shown: Vec<String> = shown.iter().map(|name| cat2("\\", name)).collect();
        let more = if more { ", ..." } else { "" };
        let help = if self.s.fallback == PdfFallbackMode::Fragment {
            "Use --pdf-fallback=document or an external engine, for example --pdf-engine=lualatex, to typeset the whole document."
        } else {
            "Use --pdf-fallback=fragment to compile it with an external LaTeX engine, --pdf-fallback=document or --pdf-engine=lualatex to typeset the whole document with one."
        };
        self.pending_diagnostics.push(
            Diagnostic::warning(
                "W_PDF_UNSUPPORTED_RAW_LATEX",
                concat_parts(&[
                    "The embedded PDF engine does not support this raw LaTeX and skips it: ",
                    &shown.join(", "),
                    more,
                    ".",
                ]),
            )
            .with_help(help),
        );
    }

    /// Flattens the blocks of a table cell or a term into one text flow,
    /// preserving monospace code blocks, list markers and line breaks, block
    /// quotes, definition lists, and multi-paragraph cells.
    fn flow(&mut self, blocks: &'d [Block], style: &RunStyle, depth: usize) -> Result<Vec<Piece>> {
        let mut out = Vec::new();
        self.flow_into(blocks, style, depth, &mut out, false)?;
        Ok(out)
    }

    fn flow_into(
        &mut self,
        blocks: &'d [Block],
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<()> {
        if depth > self.max_depth {
            return self.words(out, &stringify_blocks(blocks), style);
        }
        let mut emitted = false;
        for block in blocks {
            if self.is_hidden_block(block) {
                continue;
            }
            if emitted {
                out.push(Piece::Break);
            }
            match block {
                Block::Plain(inlines) | Block::Para(inlines) => {
                    self.inline_pieces(inlines, style, depth + 1, out, measure)?;
                    emitted = true;
                }
                Block::LineBlock(lines) => {
                    for (number, line) in lines.iter().enumerate() {
                        if number > 0 {
                            out.push(Piece::Break);
                        }
                        self.inline_pieces(line, style, depth + 1, out, measure)?;
                    }
                    emitted = true;
                }
                Block::CodeBlock(b) => {
                    let (attr, text) = &**b;
                    let highlighted = self.highlight_code_lines(attr, text)?;
                    let mut code_style = style.clone();
                    code_style.mono = true;
                    code_style.scale *= 0.92;
                    let (hl_style_opt, dark_cell_bg) = match (&highlighted, &self.s.highlight_style)
                    {
                        (Some(_), Some(hl)) if self.mods.is_empty() => {
                            let bg = hl.background_color.map(hl_color_to_rgb);
                            let dark_bg = bg.filter(|&c| is_dark_rgb(c));
                            code_style.color =
                                hl.default_color.map(hl_color_to_rgb).unwrap_or(CODE_TEXT);
                            if dark_bg.is_some() {
                                code_style.bg = dark_bg;
                            }
                            (Some(hl), dark_bg)
                        }
                        _ => {
                            code_style.color = CODE_TEXT;
                            (None, None)
                        }
                    };
                    let base_id = self.ts.intern(&code_style)?;
                    if let (Some(lines), Some(hl_style)) = (highlighted, hl_style_opt) {
                        let mut token_styles = [None; TokenType::ALL.len()];
                        for (line_idx, source_line) in lines.iter().enumerate() {
                            if line_idx > 0 {
                                out.push(Piece::Break);
                            }
                            let mut at_line_start = true;
                            for (tt, raw_tok) in source_line {
                                let expanded: String = raw_tok
                                    .trim_end_matches('\r')
                                    .replace('\t', "    ")
                                    .chars()
                                    .filter(|c| !c.is_control())
                                    .collect();
                                if expanded.is_empty() {
                                    continue;
                                }
                                let tok_style =
                                    token_run_style(&code_style, hl_style, *tt, dark_cell_bg);
                                let slot = &mut token_styles[*tt as usize];
                                let tok_id = match *slot {
                                    Some(id) => id,
                                    None => {
                                        let id = self.ts.intern(&tok_style)?;
                                        *slot = Some(id);
                                        id
                                    }
                                };
                                let mut rest = expanded.as_str();
                                if at_line_start {
                                    let leading_spaces =
                                        rest.bytes().take_while(|&b| b == b' ').count();
                                    if leading_spaces > 0 {
                                        out.push(Piece::Text(
                                            "\u{00A0}".repeat(leading_spaces),
                                            tok_id,
                                        ));
                                        rest = str_from(rest, leading_spaces);
                                    }
                                    if !rest.is_empty() {
                                        at_line_start = false;
                                    }
                                }
                                if !rest.is_empty() {
                                    self.words(out, rest, &tok_style)?;
                                }
                            }
                        }
                    } else {
                        for (line_idx, raw_line) in text.split('\n').enumerate() {
                            if line_idx > 0 {
                                out.push(Piece::Break);
                            }
                            let expanded = raw_line
                                .trim_end_matches('\r')
                                .replace('\t', "    ")
                                .chars()
                                .filter(|c| !c.is_control())
                                .collect::<String>();
                            if expanded.is_empty() {
                                continue;
                            }
                            // Preserve leading indentation with non-breaking spaces so wrapping keeps it.
                            let leading_spaces =
                                expanded.bytes().take_while(|&b| b == b' ').count();
                            if leading_spaces > 0 {
                                out.push(Piece::Text("\u{00A0}".repeat(leading_spaces), base_id));
                            }
                            let rest = str_from(&expanded, leading_spaces);
                            if !rest.is_empty() {
                                self.words(out, rest, &code_style)?;
                            }
                        }
                    }
                    emitted = true;
                }
                Block::BulletList(items) => {
                    let bullet = if depth.is_multiple_of(2) {
                        "\u{2022}"
                    } else {
                        "\u{2013}"
                    };
                    for (item_idx, item) in items.iter().enumerate() {
                        if item_idx > 0 {
                            out.push(Piece::Break);
                        }
                        if let Some((checkbox, rest_str, rest_inlines, _)) = split_task_item(item) {
                            self.words(out, checkbox.as_str(), style)?;
                            out.push(Piece::Space(self.ts.intern(style)?));
                            if !rest_str.is_empty() {
                                self.words(out, rest_str, style)?;
                            }
                            self.inline_pieces(rest_inlines, style, depth + 1, out, measure)?;
                            if let Some(tail) = item.get(1..)
                                && !tail.is_empty()
                            {
                                out.push(Piece::Break);
                                self.flow_into(tail, style, depth + 1, out, measure)?;
                            }
                        } else {
                            self.words(out, bullet, style)?;
                            out.push(Piece::Space(self.ts.intern(style)?));
                            self.flow_into(item, style, depth + 1, out, measure)?;
                        }
                    }
                    emitted = !items.is_empty();
                }
                Block::OrderedList(b) => {
                    let (attributes, items) = &**b;
                    let markers = ordered_markers(attributes, items.len());
                    for (item_idx, (item, marker)) in items.iter().zip(markers).enumerate() {
                        if item_idx > 0 {
                            out.push(Piece::Break);
                        }
                        self.words(out, &marker, style)?;
                        out.push(Piece::Space(self.ts.intern(style)?));
                        self.flow_into(item, style, depth + 1, out, measure)?;
                    }
                    emitted = !items.is_empty();
                }
                Block::BlockQuote(children) => {
                    let mut qstyle = style.clone();
                    qstyle.italic = true;
                    qstyle.color = MUTED;
                    self.words(out, "\u{2502}", &qstyle)?;
                    out.push(Piece::Space(self.ts.intern(&qstyle)?));
                    self.flow_into(children, &qstyle, depth + 1, out, measure)?;
                    emitted = true;
                }
                Block::DefinitionList(items) => {
                    let mut term_style = style.clone();
                    term_style.bold = true;
                    for (item_idx, (term, definitions)) in items.iter().enumerate() {
                        if item_idx > 0 {
                            out.push(Piece::Break);
                        }
                        self.inline_pieces(term, &term_style, depth + 1, out, measure)?;
                        for def in definitions {
                            out.push(Piece::Break);
                            self.flow_into(def, style, depth + 1, out, measure)?;
                        }
                    }
                    emitted = !items.is_empty();
                }
                Block::Header(b) => {
                    let (_, _, inlines) = &**b;
                    let mut hstyle = style.clone();
                    hstyle.bold = true;
                    self.inline_pieces(inlines, &hstyle, depth + 1, out, measure)?;
                    emitted = true;
                }
                Block::Div(b) => {
                    let (attr, children) = &**b;
                    let mut child_style = style.clone();
                    self.apply_classes(attr, &mut child_style);
                    let div_style = self.resolve_div_style(attr);
                    if let Some(color) = div_style.text.color {
                        child_style.color = color;
                    }
                    if let Some(bold) = div_style.text.bold {
                        child_style.bold = bold;
                    }
                    if let Some(italic) = div_style.text.italic {
                        child_style.italic = italic;
                    }
                    if let Some(family) = &div_style.text.family {
                        child_style.mono = family.mono;
                        child_style.family = self.ts.fonts_mut().resolve_family(&family.names);
                    }
                    child_style.underline |= div_style.text.underline;
                    child_style.strike |= div_style.text.strike;
                    self.flow_into(children, &child_style, depth + 1, out, measure)?;
                    emitted = !children.is_empty();
                }
                Block::Figure(b) => {
                    let (_, caption, children) = &**b;
                    self.flow_into(children, style, depth + 1, out, measure)?;
                    if !caption.long.is_empty() {
                        out.push(Piece::Break);
                        self.flow_into(&caption.long, style, depth + 1, out, measure)?;
                    }
                    emitted = true;
                }
                Block::HorizontalRule => {
                    self.words(out, "---", style)?;
                    emitted = true;
                }
                Block::RawBlock(b) => {
                    let (format, text) = &**b;
                    if !measure && inline_html::is_html(&format.0) {
                        let trimmed = text.trim_start();
                        if !trimmed.starts_with("<!--")
                            && !trimmed.to_ascii_lowercase().starts_with("<style")
                        {
                            self.html_ignored.extend(inline_html::tag_names(text));
                        }
                    }
                }
                other => {
                    let text = stringify_blocks(slice::from_ref(other));
                    if !text.trim().is_empty() {
                        self.words(out, &text, style)?;
                        emitted = true;
                    }
                }
            }
        }
        Ok(())
    }

    // Lines.

    /// Draws one line with its top at `top`. The line does not move the
    /// flow position.
    #[expect(clippy::too_many_arguments, reason = "one line box needs each value")]
    fn draw_line(
        &mut self,
        line: &Line,
        x: f64,
        w: f64,
        top: f64,
        lh: f64,
        base: f64,
        align: Align,
    ) -> f64 {
        let x = self.shift_x(x);
        let baseline = top - (lh - base) / 2.0 - 0.78 * base;
        let align = if line.display() {
            Align::Center
        } else {
            match align.resolve(line.base_dir) {
                Align::Justify if !line.justified && line.base_dir == Direction::Rtl => {
                    Align::Right
                }
                other => other,
            }
        };
        let avail_left = (x + self.col_dx).max(0.0);
        let left_prot = line.left_protrusion.clamp(0.0, avail_left);
        let mut cursor = x + match align {
            Align::Left | Align::Justify | Align::Start => line.indent - left_prot,
            Align::Center => ((w - line.width) / 2.0).max(0.0),
            Align::Right | Align::End => (w - line.width).max(0.0),
        };
        let page = self.page_index();
        if !self.tags.is_artifact()
            && (line.base_dir == Direction::Rtl
                || line.segs.iter().any(|seg| seg.text.chars().any(is_rtl)))
        {
            self.tags
                .set_writing_mode(self.tags.top(), line.base_dir == Direction::Rtl);
        }
        let pill_z = self.frame_z + self.frames.len() + 1;
        let mut areas: Vec<(usize, f64, f64)> = Vec::new();
        let mut active_tz = 100.0f64;
        let ordered = visual_order(line);
        let mut pos = 0usize;
        while let Some((index, range, dir)) = ordered.get(pos) {
            let dir = *dir;
            let Some(seg) = line.segs.get(*index) else {
                pos += 1;
                continue;
            };
            let style = self.ts.style(seg.style).clone();
            let size = style.font_size();
            let y = baseline + style.rise * style.size;
            let want_tz = if seg.boxed.is_none() && seg.expandable {
                line.tz
            } else {
                100.0
            };
            let link_elem = style.link.and_then(|link| self.link_elem(link));
            let mark = link_elem.map_or(Mark::Content, Mark::Elem);

            // Coalesce consecutive LTR text segments of the same style on a
            // justified or CJK-spaced line into one PDF `TJ` array so the line
            // emits a single text object (compact streams and seamless text extraction).
            if (line.justified || line.has_cjk_spacing)
                && seg.boxed.is_none()
                && !seg.discretionary_hyphen
                && dir == Direction::Ltr
                && pos + 1 < ordered.len()
            {
                let mut end_pos = pos + 1;
                while let Some(&(n_idx, _, n_dir)) = ordered.get(end_pos) {
                    let Some(n_seg) = line.segs.get(n_idx) else {
                        break;
                    };
                    if n_seg.boxed.is_some()
                        || n_seg.discretionary_hyphen
                        || n_dir != Direction::Ltr
                        || n_seg.style != seg.style
                        || n_seg.expandable != seg.expandable
                        || n_seg.prefer_cjk_font != seg.prefer_cjk_font
                    {
                        break;
                    }
                    end_pos += 1;
                }
                if end_pos > pos + 1 {
                    if (want_tz - active_tz).abs() >= 0.005 {
                        let fg = self.fg(mark);
                        push_pdf_op(fg, &[want_tz], "Tz");
                        active_tz = want_tz;
                    }
                    let start_cursor = cursor;
                    let mut group_total = 0.0;
                    let mut pieces_to_show: Vec<(&str, f64, f64, f64, f64)> =
                        Vec::with_capacity(end_pos - pos);
                    let tz_scale = want_tz / 100.0;
                    for &(g_idx, ref g_range, _) in ordered.get(pos..end_pos).unwrap_or(&[]) {
                        let Some(g_seg) = line.segs.get(g_idx) else {
                            continue;
                        };
                        let g_part = str_range(&g_seg.text, g_range.start, g_range.end);
                        let full_range = g_range.len() == g_seg.text.len();
                        let g_width = if full_range {
                            g_seg.width
                        } else if g_seg.prefer_cjk_font {
                            self.ts.measure_prefer_cjk(g_part, g_seg.style)
                        } else {
                            self.ts.measure(g_part, g_seg.style)
                        };
                        let g_raw_width = if full_range { g_seg.raw_width } else { g_width };
                        let g_lead = if g_range.start == 0 {
                            g_seg.lead_shift
                        } else {
                            0.0
                        };
                        let g_scaled = if g_seg.expandable {
                            g_width * tz_scale
                        } else {
                            g_width
                        };
                        let g_raw_scaled = if g_seg.expandable {
                            g_raw_width * tz_scale
                        } else {
                            g_raw_width
                        };
                        let g_extra = if g_range.end == g_seg.text.len() {
                            g_seg.extra_advance
                        } else {
                            0.0
                        };
                        pieces_to_show.push((g_part, cursor, g_lead, g_raw_scaled, g_extra));
                        cursor += g_scaled + g_extra;
                        group_total += g_scaled + g_extra;
                    }
                    if let Some(fill_color) = style.bg {
                        let out = self.bg(pill_z);
                        fill(
                            out,
                            fill_color,
                            start_cursor - 1.5,
                            baseline - 0.28 * size,
                            group_total + 3.0,
                            size * 1.12,
                        );
                    }
                    self.show_justified_text(
                        mark,
                        &pieces_to_show,
                        style.font(),
                        size,
                        style.color,
                        y,
                        want_tz,
                        line.has_cjk_spacing,
                        seg.prefer_cjk_font,
                        style.family,
                    );
                    if let Some(emphasis) = style.emphasis {
                        let mut em_ops = String::new();
                        for (g_part, gx, g_lead, _, _) in &pieces_to_show {
                            cjk::draw_emphasis_marks(
                                &mut em_ops,
                                g_part,
                                &emphasis,
                                *gx + *g_lead,
                                y,
                                size,
                                want_tz,
                                style.color,
                                style.font(),
                                &mut self.ts.fonts,
                            );
                        }
                        self.fg(Mark::Artifact).push_str(&em_ops);
                    }
                    let thickness = (size * 0.06).max(0.5);
                    if style.underline {
                        let fg = self.fg(mark);
                        line_to(
                            fg,
                            style.color,
                            thickness,
                            start_cursor,
                            y - size * 0.12,
                            start_cursor + group_total,
                        );
                    }
                    if style.strike {
                        let fg = self.fg(mark);
                        line_to(
                            fg,
                            style.color,
                            thickness,
                            start_cursor,
                            y + size * 0.28,
                            start_cursor + group_total,
                        );
                    }
                    if !self.tags.is_artifact()
                        && let Some(link) = style.link
                    {
                        match areas.last_mut() {
                            Some((last, _, end))
                                if *last == link && (*end - start_cursor).abs() < 0.01 =>
                            {
                                *end = start_cursor + group_total;
                            }
                            _ => areas.push((link, start_cursor, start_cursor + group_total)),
                        }
                    }
                    pos = end_pos;
                    continue;
                }
            }

            let part = str_range(&seg.text, range.start, range.end);
            let width = if range.len() == seg.text.len() {
                seg.width
            } else if seg.prefer_cjk_font {
                self.ts.measure_prefer_cjk(part, seg.style)
            } else {
                self.ts.measure(part, seg.style)
            };
            let scaled_width = if seg.boxed.is_none() && seg.expandable {
                width * (want_tz / 100.0)
            } else {
                width
            };
            let extra = if range.end == seg.text.len() {
                seg.extra_advance
            } else {
                0.0
            };
            let advance = scaled_width + extra;
            if let Some(fill_color) = style.bg
                && matches!(seg.boxed, None | Some(SegBox::Checkbox(_)))
            {
                let out = self.bg(pill_z);
                fill(
                    out,
                    fill_color,
                    cursor - 1.5,
                    baseline - 0.28 * size,
                    advance + 3.0,
                    size * 1.12,
                );
            }
            if (want_tz - active_tz).abs() >= 0.005 {
                let fg = self.fg(mark);
                push_pdf_op(fg, &[want_tz], "Tz");
                active_tz = want_tz;
            }
            match &seg.boxed {
                Some(SegBox::Image(image)) => {
                    let bottom = baseline + image.edges(size, lh).0;
                    let parent = link_elem.unwrap_or_else(|| self.tags.top());
                    let rect = [cursor, bottom, cursor + advance, bottom + image.height];
                    self.draw_image(image.index, rect, &image.alt, parent);
                }
                Some(SegBox::Math(piece)) => {
                    let parent = link_elem.unwrap_or_else(|| self.tags.top());
                    self.draw_formula(piece, (cursor, baseline), style.color, parent);
                }
                Some(SegBox::Checkbox(kind)) => {
                    self.draw_checkbox(mark, *kind, size, advance, style.color, (cursor, y));
                    let thickness = (size * 0.06).max(0.5);
                    if style.underline {
                        let fg = self.fg(mark);
                        line_to(
                            fg,
                            style.color,
                            thickness,
                            cursor,
                            y - size * 0.12,
                            cursor + advance,
                        );
                    }
                    if style.strike {
                        let fg = self.fg(mark);
                        line_to(
                            fg,
                            style.color,
                            thickness,
                            cursor,
                            y + size * 0.28,
                            cursor + advance,
                        );
                    }
                }
                Some(SegBox::Ruby(ruby)) => {
                    let half_excess = ((ruby.ruby_width - ruby.base_width) * 0.5).max(0.0);
                    let base_x = cursor + (half_excess - ruby.left_overhang).max(0.0);
                    let ruby_x = if ruby.ruby_width >= ruby.base_width {
                        cursor - ruby.left_overhang
                    } else {
                        cursor + (ruby.base_width - ruby.ruby_width) * 0.5
                    };
                    let ruby_y = y + size * 0.84;
                    self.show_text(
                        mark,
                        &ruby.base,
                        style.font(),
                        size,
                        style.color,
                        (base_x, y),
                        Direction::Ltr,
                    );
                    self.show_text(
                        mark,
                        &ruby.annotation,
                        style.font(),
                        ruby.ruby_size,
                        style.color,
                        (ruby_x, ruby_y),
                        Direction::Ltr,
                    );
                }
                None => {
                    let draw_x = cursor
                        + if range.start == 0 {
                            seg.lead_shift
                        } else {
                            0.0
                        };
                    if seg.discretionary_hyphen {
                        self.show_text_with_actual(
                            mark,
                            part,
                            "\u{00AD}",
                            style.font(),
                            size,
                            style.color,
                            (draw_x, y),
                            dir,
                        );
                    } else if style.family.is_some() {
                        self.show_text_in_family(
                            mark,
                            part,
                            style.font(),
                            size,
                            style.color,
                            (draw_x, y),
                            dir,
                            style.family,
                        );
                    } else if seg.prefer_cjk_font {
                        self.show_text_prefer_cjk(
                            mark,
                            part,
                            style.font(),
                            size,
                            style.color,
                            (draw_x, y),
                            dir,
                        );
                    } else {
                        self.show_text(
                            mark,
                            part,
                            style.font(),
                            size,
                            style.color,
                            (draw_x, y),
                            dir,
                        );
                    }
                    if let Some(emphasis) = style.emphasis {
                        let mut em_ops = String::new();
                        cjk::draw_emphasis_marks(
                            &mut em_ops,
                            part,
                            &emphasis,
                            draw_x,
                            y,
                            size,
                            want_tz,
                            style.color,
                            style.font(),
                            &mut self.ts.fonts,
                        );
                        self.fg(Mark::Artifact).push_str(&em_ops);
                    }
                    let thickness = (size * 0.06).max(0.5);
                    if style.underline {
                        let fg = self.fg(mark);
                        line_to(
                            fg,
                            style.color,
                            thickness,
                            cursor,
                            y - size * 0.12,
                            cursor + advance,
                        );
                    }
                    if style.strike {
                        let fg = self.fg(mark);
                        line_to(
                            fg,
                            style.color,
                            thickness,
                            cursor,
                            y + size * 0.28,
                            cursor + advance,
                        );
                    }
                }
            }
            if !self.tags.is_artifact()
                && let Some(link) = style.link
            {
                match areas.last_mut() {
                    Some((last, _, end)) if *last == link && (*end - cursor).abs() < 0.01 => {
                        *end = cursor + advance;
                    }
                    _ => areas.push((link, cursor, cursor + advance)),
                }
            }
            cursor += advance;
            pos += 1;
        }
        if (active_tz - 100.0).abs() >= 0.005
            && let Some(p) = self.pages.get_mut(page)
        {
            p.fg.push_str("100 Tz\n");
        }
        if !self.tags.is_artifact() {
            let dx = self.col_dx;
            for (link, start, end) in areas {
                if let Some(elem) = self.link_elem(link) {
                    let rect = [
                        start + dx,
                        baseline - 0.25 * base,
                        end + dx,
                        baseline + 0.85 * base,
                    ];
                    self.link_areas.push((page, rect, link, Some(elem)));
                }
            }
            for anchor in &line.anchors {
                if let Err(i) = self
                    .anchors
                    .binary_search_by(|(k, _)| k.as_str().cmp(anchor.as_str()))
                {
                    self.anchors
                        .insert(i, (anchor.clone(), (page, x + self.col_dx, top)));
                }
            }
        }
        baseline
    }

    /// Draws formula `piece` with its origin at `(x, baseline)` as a
    /// `/Formula` element with the TeX source as alt text, as a child of
    /// `parent`. Inside artifact content, the formula makes no element.
    fn draw_formula(
        &mut self,
        piece: &MathPiece,
        (x, baseline): (f64, f64),
        color: Rgb,
        parent: usize,
    ) {
        let Some(formula) = self.formulas.get(piece.index) else {
            return;
        };
        let size = if formula.list.width > 0.0 {
            piece.width / formula.list.width
        } else {
            0.0
        };
        let mark = if self.tags.is_artifact() {
            Mark::Artifact
        } else {
            let elem = self.tags.create("Formula", parent);
            self.tags.set_alt(elem, &formula.tex);
            let dx = self.col_dx;
            self.tags.set_attributes(elem, {
                let mut s = cat3(
                    "/O /Layout /Placement /",
                    if formula.display { "Block" } else { "Inline" },
                    " /BBox ",
                );
                push_rect(
                    &mut s,
                    [
                        x + dx,
                        baseline - piece.descent,
                        x + dx + piece.width,
                        baseline + piece.ascent,
                    ],
                );
                s
            });
            Mark::Elem(elem)
        };
        let artifact = self.tags.is_artifact();
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        let fallback = math::draw(
            &formula.list,
            &mut self.ts.fonts,
            &mut page.fg,
            (x, baseline),
            size,
            color,
            artifact,
        );
        self.math_alphabet_fallback = self.math_alphabet_fallback.or(fallback);
    }

    /// Returns the `/Link` structure element of a link, and makes it on
    /// first use. Artifact content has no structure element.
    fn link_elem(&mut self, link: usize) -> Option<usize> {
        if self.tags.is_artifact() {
            return None;
        }
        if let Some(elem) = self.link_elems.get(link).copied().flatten() {
            return Some(elem);
        }
        let elem = self.tags.create("Link", self.tags.top());
        if link >= self.link_elems.len() {
            self.link_elems.resize(link + 1, None);
        }
        if let Some(slot) = self.link_elems.get_mut(link) {
            *slot = Some(elem);
        }
        Some(elem)
    }

    /// Draws image `index` in the rectangle `[x1, y1, x2, y2]` as a
    /// `/Figure` element with alt text, as a child of `parent`. An image
    /// without alt text is decoration, so it is artifact content. Inside
    /// artifact content, such as a repeated table header, the image makes
    /// no element.
    fn draw_image(&mut self, index: usize, rect: [f64; 4], alt: &str, parent: usize) {
        let [x1, y1, x2, y2] = rect;
        let mark = if self.tags.is_artifact() {
            Mark::Artifact
        } else {
            let figure = self.tags.create("Figure", parent);
            if !alt.trim().is_empty() {
                self.tags.set_alt(figure, alt);
            }
            let dx = self.col_dx;
            self.tags.set_attributes(figure, {
                let mut s = String::from("/O /Layout /Placement /Block /BBox ");
                push_rect(&mut s, [x1 + dx, y1, x2 + dx, y2]);
                s
            });
            Mark::Elem(figure)
        };
        let fg = self.fg(mark);
        {
            fg.push_str("q ");
            push_num(fg, x2 - x1);
            fg.push_str(" 0 0 ");
            push_num(fg, y2 - y1);
            fg.push(' ');
            push_num(fg, x1);
            fg.push(' ');
            push_num(fg, y1);
            fg.push_str(" cm /Im");
            push_u64(fg, (index + 1) as u64);
            fg.push_str(" Do Q\n");
        }
    }

    /// Places an image on its own line, centered, at most `w` wide. The
    /// image goes to a new page when it does not fit on the current page.
    /// An image taller than an empty page scales down to fit.
    fn block_image(&mut self, piece: &ImagePiece, x: f64, w: f64) -> Result<()> {
        self.block_image_with_anchor(piece, x, w, "")
    }

    fn block_image_with_anchor(
        &mut self,
        piece: &ImagePiece,
        x: f64,
        w: f64,
        anchor_id: &str,
    ) -> Result<()> {
        self.flush_gap();
        if self.marker.is_some() {
            self.place_marker()?;
        }
        let frame_pad = self.reserved_bottom_pad();
        let page_room = (self.top() - self.bottom() - 2.0 * frame_pad).max(1.0);
        let cur_w = self.effective_width(x, w);
        let (mut iw, mut ih) = fit((piece.width, piece.height), cur_w, page_room);
        self.ensure(ih)?;
        let ew = self.effective_width(x, w);
        let new_page_room =
            (self.top() - self.bottom() - 2.0 * self.reserved_bottom_pad()).max(1.0);
        if (ew - cur_w).abs() >= 0.5 || (new_page_room - page_room).abs() >= 0.5 {
            (iw, ih) = fit((piece.width, piece.height), ew, new_page_room);
        }
        let sx = self.shift_x(x);
        self.anchor_at(anchor_id, sx, self.y);
        let room = self.y - self.content_bottom();
        if ih > room {
            (iw, ih) = fit((iw, ih), ew, room.max(1.0));
        }
        let left = sx + ((ew - iw) / 2.0).max(0.0);
        let bottom = self.y - ih;
        let link = self.ts.style(piece.style).link;
        let link_elem = link.and_then(|link| self.link_elem(link));
        let parent = link_elem.unwrap_or_else(|| self.tags.top());
        self.draw_image(
            piece.index,
            [left, bottom, left + iw, self.y],
            &piece.alt,
            parent,
        );
        if let (Some(link), Some(elem)) = (link, link_elem) {
            let page = self.page_index();
            let dx = self.col_dx;
            self.link_areas.push((
                page,
                [left + dx, bottom, left + iw + dx, self.y],
                link,
                Some(elem),
            ));
        }
        self.y = bottom;
        self.gap(self.s.font_size * 0.3);
        self.check_size()
    }

    /// Places one line in the flow, with a page break first when needed.
    fn emit_line(
        &mut self,
        line: &Line,
        x: f64,
        w: f64,
        lh: f64,
        base: f64,
        align: Align,
    ) -> Result<()> {
        let (above, below) = line.line_vertical_extra(base, lh, &self.ts);
        let (above, below) = (above.max(0.0), below.max(0.0));
        self.ensure(lh + above + below)?;
        let top = self.y - above;
        let baseline = self.draw_line(line, x, w, top, lh, base, align);
        if let Some(marker) = self.marker.take() {
            self.draw_marker(&marker, baseline);
        }
        self.y -= lh + above + below;
        self.check_size()
    }

    fn draw_marker(&mut self, marker: &Marker, baseline: f64) {
        let style = self.ts.style(marker.style).clone();
        let size = style.font_size();
        let x_delta = self.page_geom(self.page).left - self.x_ref_left;
        match &marker.kind {
            MarkerKind::Text(text) => {
                let width = self.ts.measure(text, marker.style);
                let draw_x = match marker.pos {
                    MarkerPos::RightAligned { right, min_x } => (right - width).max(min_x),
                    MarkerPos::LeftAligned { x, .. } => x,
                } + x_delta;
                if marker.dir == Direction::Rtl {
                    let mut cursor = draw_x;
                    let font = style.font();
                    for run in reorder_bidi(text, Some(Direction::Rtl)) {
                        let Some(slice) = text.get(run.range) else {
                            continue;
                        };
                        self.show_text(
                            Mark::Elem(marker.elem),
                            slice,
                            font,
                            size,
                            style.color,
                            (cursor, baseline),
                            run.direction,
                        );
                        cursor += self.ts.fonts.measure_with_dir(slice, font, run.direction) * size;
                    }
                } else {
                    self.show_text(
                        Mark::Elem(marker.elem),
                        text,
                        style.font(),
                        size,
                        style.color,
                        (draw_x, baseline),
                        Direction::Ltr,
                    );
                }
            }
            MarkerKind::Checkbox(kind) => {
                let (width, draw_x) = match marker.pos {
                    MarkerPos::RightAligned { right, min_x } => {
                        let w = Checkbox::advance(size).min((right - min_x).max(0.01));
                        (w, (right - w).max(min_x) + x_delta)
                    }
                    MarkerPos::LeftAligned { x, max_w } => {
                        let w = Checkbox::advance(size).min(max_w.max(0.01));
                        (w, x + x_delta)
                    }
                };
                self.draw_checkbox(
                    Mark::Elem(marker.elem),
                    *kind,
                    size,
                    width,
                    style.color,
                    (draw_x, baseline),
                );
            }
        }
    }

    /// Draws a list marker that no text line took, at the current position.
    fn place_marker(&mut self) -> Result<()> {
        let Some(marker) = self.marker.take() else {
            return Ok(());
        };
        self.flush_gap();
        let lh = self.body_lh();
        self.ensure(lh)?;
        let base = self.s.font_size;
        let baseline = self.y - (lh - base) / 2.0 - 0.78 * base;
        self.draw_marker(&marker, baseline);
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one paragraph box needs each value"
    )]
    fn paragraph(
        &mut self,
        pieces: &[Piece],
        x: f64,
        w: f64,
        base: f64,
        lh: f64,
        align: Align,
        gap: f64,
    ) -> Result<()> {
        self.flush_gap();
        // An image that is too tall for a text line goes on its own line,
        // between the text before it and the text after it.
        let mut start = 0;
        for (index, piece) in pieces.iter().enumerate() {
            if let Piece::Image(image) = piece
                && image.height > image.inline_cap()
            {
                self.text_lines(
                    pieces.get(start..index).unwrap_or(&[]),
                    x,
                    w,
                    base,
                    lh,
                    align,
                )?;
                self.block_image(image, x, w)?;
                start = index + 1;
            }
        }
        let tail = pieces.get(start..).unwrap_or(&[]);
        // A table of contents entry ends its page number with a leader fill.
        if tail.iter().any(|piece| matches!(piece, Piece::TocPage(..))) {
            self.fill_toc_leaders(tail, x, w, base, lh, align)?;
        } else {
            self.text_lines(tail, x, w, base, lh, align)?;
        }
        self.gap(gap);
        Ok(())
    }

    fn wrap_prose(&mut self, pieces: &[Piece], w: f64, base: f64, align: Align) -> Vec<Line> {
        let left = self.page_geom(self.page).left;
        self.wrap_prose_at(pieces, left, w, base, align)
    }

    fn wrap_prose_at(
        &mut self,
        pieces: &[Piece],
        x: f64,
        w: f64,
        base: f64,
        align: Align,
    ) -> Vec<Line> {
        let base_dir = paragraph_base_direction(pieces, self.effective_dir());
        self.wrap_prose_with_dir(pieces, x, w, base, align, base_dir)
    }

    fn wrap_prose_with_dir(
        &mut self,
        pieces: &[Piece],
        x: f64,
        w: f64,
        base: f64,
        align: Align,
        base_dir: Direction,
    ) -> Vec<Line> {
        let resolved_align = align.resolve(base_dir);
        let sx = self.shift_x(x);
        let page_w = self.page_geom(self.page).width;
        let max_left_protrusion = (sx + self.col_dx).max(0.0);
        let max_right_protrusion = (page_w - (sx + self.col_dx + w)).max(0.0);
        let mut lines = knuth_plass::break_paragraph(
            pieces,
            BreakConfig {
                width: w,
                base_size: base,
                align: resolved_align,
                hyphens: if resolved_align == Align::Center {
                    Hyphens::None
                } else {
                    self.s.hyphens
                },
                lang: self.s.lang,
                protrusion: self.s.protrusion && base_dir != Direction::Rtl,
                expansion: self.s.expansion,
                max_left_protrusion,
                max_right_protrusion,
                autospace: self.s.text_autospace,
                spacing_trim: self.s.text_spacing_trim,
                line_break: self.s.line_break,
                word_break: self.s.word_break,
                text_indent: self.s.text_indent,
            },
            &mut self.ts,
        );
        for line in &mut lines {
            line.base_dir = base_dir;
        }
        lines
    }

    fn table_cell_break_config(&self, width: f64, base: f64, align: Align) -> BreakConfig {
        BreakConfig {
            width,
            base_size: base,
            align,
            hyphens: if align == Align::Center {
                Hyphens::None
            } else {
                self.s.hyphens
            },
            lang: self.s.lang,
            protrusion: false,
            expansion: self.s.expansion,
            max_left_protrusion: 0.0,
            max_right_protrusion: 0.0,
            autospace: self.s.text_autospace,
            spacing_trim: self.s.text_spacing_trim,
            line_break: self.s.line_break,
            word_break: self.s.word_break,
            text_indent: 0.0,
        }
    }

    fn wrap_table_cell(
        &mut self,
        pieces: &[Piece],
        w: f64,
        base: f64,
        align: Align,
        cell_dir: Direction,
    ) -> Vec<Line> {
        let resolved_align = align.resolve(cell_dir);
        let cfg = self.table_cell_break_config(w, base, resolved_align);
        let mut lines = knuth_plass::break_paragraph(pieces, cfg, &mut self.ts);
        for line in &mut lines {
            line.base_dir = cell_dir;
        }
        lines
    }

    /// Reconstructs remaining wrapped lines back into inline pieces so a
    /// paragraph breaking onto a page with a different width (`@page :first`,
    /// `:left`, `:right`) can re-wrap cleanly without overflowing `/MediaBox`.
    fn lines_to_pieces(&self, lines: &[Line]) -> Vec<Piece> {
        let mut out = Vec::new();
        let mut join_prev_word = false;
        for (line_idx, line) in lines.iter().enumerate() {
            for anchor in &line.anchors {
                out.push(Piece::Anchor(anchor.clone()));
            }
            let mut ended_with_disc_hyphen = false;
            let mut last_style = None;
            let mut first_seg_of_line = true;
            for seg in &line.segs {
                if seg.discretionary_hyphen {
                    ended_with_disc_hyphen = true;
                    continue;
                }
                last_style = Some(seg.style);
                match &seg.boxed {
                    Some(SegBox::Image(im)) => {
                        join_prev_word = false;
                        out.push(Piece::Image(ImagePiece {
                            index: im.index,
                            width: seg.width,
                            height: im.height,
                            alt: im.alt.clone(),
                            style: seg.style,
                            size: self.ts.style(seg.style).font_size(),
                            align: im.align,
                            baseline: im.baseline,
                        }));
                    }
                    Some(SegBox::Math(m)) => {
                        join_prev_word = false;
                        out.push(Piece::Math(*m));
                    }
                    Some(SegBox::Checkbox(kind)) => {
                        join_prev_word = false;
                        out.push(Piece::Checkbox(*kind, seg.style));
                    }
                    Some(SegBox::Ruby(ruby)) => {
                        join_prev_word = false;
                        out.push(Piece::Ruby(ruby.clone()));
                    }
                    None => {
                        if first_seg_of_line && join_prev_word {
                            let (first_word, rest) = match seg.text.split_once(' ') {
                                Some((head, tail)) => (head, Some(tail)),
                                None => (seg.text.as_str(), None),
                            };
                            if let Some(Piece::Text(prev, prev_style)) = out.last_mut()
                                && *prev_style == seg.style
                                && !first_word.is_empty()
                            {
                                let mut combined = std::mem::take(prev);
                                combined.push_str(first_word);
                                out.pop();
                                push_words(&mut out, &combined, seg.style, false);
                                if let Some(tail) = rest {
                                    out.push(Piece::Space(seg.style));
                                    push_words(&mut out, tail, seg.style, false);
                                }
                            } else {
                                push_words(&mut out, &seg.text, seg.style, false);
                            }
                            join_prev_word = false;
                        } else {
                            push_words(&mut out, &seg.text, seg.style, false);
                        }
                    }
                }
                first_seg_of_line = false;
            }
            if line.hard_break_after {
                out.push(Piece::Break);
                join_prev_word = false;
            } else if line_idx + 1 < lines.len() {
                if ended_with_disc_hyphen {
                    join_prev_word = true;
                } else if line.join_without_space {
                    out.push(Piece::Soft);
                    join_prev_word = false;
                } else if let Some(style) = last_style {
                    out.push(Piece::Space(style));
                    join_prev_word = false;
                }
            }
        }
        out
    }

    fn text_lines(
        &mut self,
        pieces: &[Piece],
        x: f64,
        w: f64,
        base: f64,
        lh: f64,
        align: Align,
    ) -> Result<()> {
        let base_dir = paragraph_base_direction(pieces, self.effective_dir());
        let mut cur_w = self.effective_width(x, w);
        let mut lines = self.wrap_prose_with_dir(pieces, x, cur_w, base, align, base_dir);
        if lines.len() >= 2 {
            self.ensure(2.0 * lh)?;
            let next_w = self.effective_width(x, w);
            if (next_w - cur_w).abs() >= 0.5 {
                cur_w = next_w;
                lines = self.wrap_prose_with_dir(pieces, x, cur_w, base, align, base_dir);
            }
        }
        let mut idx = 0;
        while let Some(cur_line) = lines.get(idx) {
            let (above, below) = cur_line.line_vertical_extra(base, lh, &self.ts);
            let (above, below) = (above.max(0.0), below.max(0.0));
            let page_before = self.page;
            self.ensure(lh + above + below)?;
            if self.page != page_before {
                let next_w = self.effective_width(x, w);
                if (next_w - cur_w).abs() >= 0.5 {
                    let remaining = self.lines_to_pieces(lines.get(idx..).unwrap_or(&[]));
                    cur_w = next_w;
                    lines = self.wrap_prose_with_dir(&remaining, x, cur_w, base, align, base_dir);
                    idx = 0;
                    continue;
                }
            }
            let top = self.y - above;
            let baseline = self.draw_line(cur_line, x, cur_w, top, lh, base, align);
            if let Some(marker) = self.marker.take() {
                self.draw_marker(&marker, baseline);
            }
            self.y -= lh + above + below;
            self.check_size()?;
            idx += 1;
        }
        Ok(())
    }

    fn anchor_here(&mut self, id: &str, x: f64) {
        self.anchor_at(id, x, self.y);
    }

    fn anchor_at(&mut self, id: &str, x: f64, y: f64) {
        if !id.is_empty()
            && let Err(i) = self.anchors.binary_search_by(|(k, _)| k.as_str().cmp(id))
        {
            let place = (self.page_index(), x + self.col_dx, y);
            self.anchors.insert(i, (id.to_owned(), place));
        }
    }

    // Blocks.

    fn title_block(&mut self, info: &DocInfo) -> Result<()> {
        let size = self.s.font_size;
        let (x, w) = self.content_box();
        let mut any = false;
        let mut part = |layout: &mut Self, text: &str, scale: f64, bold: bool, color: Rgb| {
            let mut style = layout.style(size * scale);
            style.bold = bold;
            style.color = color;
            let mut pieces = Vec::new();
            layout.words(&mut pieces, text, &style)?;
            any = true;
            layout.tagged("P", |layout| {
                layout.paragraph(
                    &pieces,
                    x,
                    w,
                    size * scale,
                    size * scale * 1.25,
                    Align::Center,
                    size * 0.35,
                )
            })
        };
        if let Some(title) = &info.title {
            part(self, title, 2.0, true, HEADING)?;
        }
        if let Some(subtitle) = &info.subtitle {
            part(self, subtitle, 1.3, false, MUTED)?;
        }
        if !info.authors.is_empty() {
            part(self, &info.authors.join(", "), 1.1, false, TEXT)?;
        }
        if let Some(date) = &info.date {
            part(self, date, 1.0, false, MUTED)?;
        }
        if any {
            self.has_title_on_page_1 = true;
            self.gap(size * 1.8);
        }
        Ok(())
    }

    fn is_hidden_attr(&self, tag: &str, attr: &Attr) -> bool {
        self.resolve_element_box_rule(tag, attr).display == Some(Display::None)
    }

    fn is_hidden_block(&self, block: &Block) -> bool {
        match block {
            Block::Div(b) => self.is_hidden_attr("div", &b.0),
            Block::Header(b) => {
                const HTAGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
                let index = usize::try_from(b.0.clamp(1, 6)).unwrap_or(1) - 1;
                let rule = self.resolve_element_box_rule(HTAGS[index], &b.1);
                match rule.display {
                    Some(Display::None) => true,
                    Some(_) => false,
                    None => self.s.sheet.headings[index].display == Some(Display::None),
                }
            }
            Block::Table(table) => self.is_hidden_attr("table", &table.attr),
            Block::CodeBlock(b) => {
                self.is_hidden_attr("pre", &b.0) || self.is_hidden_attr("code", &b.0)
            }
            Block::Figure(b) => self.is_hidden_attr("figure", &b.0),
            Block::Para(_) | Block::Plain(_) => self.s.sheet.para.display == Some(Display::None),
            _ => false,
        }
    }

    fn find_min_heading_level(&self, blocks: &[Block]) -> Option<i64> {
        let mut min_level: Option<i64> = None;
        fn walk(
            layout: &Layout<'_, '_>,
            blocks: &[Block],
            min_level: &mut Option<i64>,
            depth: usize,
        ) {
            if depth > layout.max_depth {
                return;
            }
            for block in blocks {
                if layout.is_hidden_block(block) {
                    continue;
                }
                match block {
                    Block::Header(b) => {
                        let level = b.0.clamp(1, 6);
                        *min_level = Some(min_level.map_or(level, |cur| cur.min(level)));
                    }
                    Block::Div(b) => walk(layout, &b.1, min_level, depth + 1),
                    Block::BlockQuote(children) => walk(layout, children, min_level, depth + 1),
                    _ => {}
                }
            }
        }
        walk(self, blocks, &mut min_level, 0);
        min_level
    }

    fn advance_section_number(
        &self,
        counters: &mut Vec<i64>,
        level: i64,
        attr: &Attr,
    ) -> Option<String> {
        if !self.s.number_sections || attr.classes.iter().any(|c| c == "unnumbered") {
            return None;
        }
        let base = self.min_heading_level;
        let depth = i128::from(level.clamp(1, 6)) - i128::from(base) + 1;
        let depth = usize::try_from(depth)
            .ok()
            .filter(|d| (1..=6).contains(d))?;
        if counters.len() < depth {
            counters.resize(depth, 0);
        }
        counters.truncate(depth);
        if let Some(last) = counters.last_mut() {
            *last = last.wrapping_add(1);
        }
        Some(
            counters
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join("."),
        )
    }

    fn abstract_block(&mut self, doc: &'d weavon_ast::Pandoc, info: &DocInfo) -> Result<()> {
        let meta_val = doc.meta.0.get("abstract");
        let has_override = info
            .abstract_override
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        if !has_override && meta_val.is_none() {
            return Ok(());
        }
        let meta_has_content = match meta_val {
            None | Some(MetaValue::MetaBool(_)) => false,
            Some(MetaValue::MetaBlocks(blocks)) => !blocks.is_empty(),
            Some(MetaValue::MetaInlines(inlines)) => !inlines.is_empty(),
            Some(other) => !stringify_meta(other).trim().is_empty(),
        };
        if !has_override && !meta_has_content {
            return Ok(());
        }
        let size = self.s.font_size;
        let (x, w) = self.content_box();
        let (ax, aw) = indent(x, w, 24.0);
        let aw = (aw - 24.0).max(MIN_WIDTH.min(w));
        let heading_text = info.abstract_title.as_deref().unwrap_or("Abstract");
        let mut hstyle = self.style(size * 1.05);
        hstyle.bold = true;
        hstyle.color = HEADING;
        let mut hpieces = Vec::new();
        self.words(&mut hpieces, heading_text, &hstyle)?;
        self.tagged("P", |layout| {
            layout.paragraph(
                &hpieces,
                ax,
                aw,
                size * 1.05,
                size * 1.05 * 1.3,
                Align::Center,
                size * 0.4,
            )
        })?;
        let abs_size = size * 0.95;
        let abs_lh = abs_size * self.s.line_height;
        let abs_style = self.style(abs_size);
        let align = self.s.text_align;
        let gap = self.para_gap();
        if let Some(override_text) = info.abstract_override.as_deref() {
            let mut pieces = Vec::new();
            self.words(&mut pieces, override_text, &abs_style)?;
            self.tagged("P", |layout| {
                layout.paragraph(&pieces, ax, aw, abs_size, abs_lh, align, gap)
            })?;
        } else if let Some(value) = meta_val {
            match value {
                MetaValue::MetaBlocks(blocks) => {
                    self.blocks(blocks, ax, aw, 1)?;
                }
                MetaValue::MetaInlines(inlines) => {
                    self.tagged("P", |layout| {
                        let mut pieces = Vec::new();
                        layout.inlines(inlines, &abs_style, 0, &mut pieces)?;
                        layout.paragraph(&pieces, ax, aw, abs_size, abs_lh, align, gap)
                    })?;
                }
                other => {
                    let text = stringify_meta(other).into_string();
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        let mut pieces = Vec::new();
                        self.words(&mut pieces, trimmed, &abs_style)?;
                        self.tagged("P", |layout| {
                            layout.paragraph(&pieces, ax, aw, abs_size, abs_lh, align, gap)
                        })?;
                    }
                }
            }
        }
        self.gap(size * 1.2);
        Ok(())
    }

    fn toc_block(&mut self, doc: &'d weavon_ast::Pandoc, info: &DocInfo) -> Result<()> {
        let mut entries: Vec<(usize, String, String)> = Vec::new();
        let mut counters = init_section_numbers(&self.s.number_offset);
        let max_level = self.s.toc_depth.clamp(1, 6) as i64;
        fn collect(
            layout: &Layout<'_, '_>,
            blocks: &[Block],
            max_level: i64,
            counters: &mut Vec<i64>,
            entries: &mut Vec<(usize, String, String)>,
            depth: usize,
        ) {
            if depth > layout.max_depth {
                return;
            }
            for block in blocks {
                if layout.is_hidden_block(block) {
                    continue;
                }
                match block {
                    Block::Header(b) => {
                        let (level, attr, inlines) = &**b;
                        let number = layout.advance_section_number(counters, *level, attr);
                        if *level <= max_level && !attr.classes.iter().any(|c| c == "unlisted") {
                            let raw_title = heading_plain_text(inlines);
                            if !raw_title.is_empty() {
                                let label = match number {
                                    Some(num) if !num.is_empty() => cat3(&num, " ", &raw_title),
                                    _ => raw_title,
                                };
                                let anchor =
                                    match (attr.id.is_empty(), layout.heading_anchor(inlines)) {
                                        (false, _) => attr.id.to_string(),
                                        (true, Some(idx)) => {
                                            cat_u("__weavon_toc_h_", idx as u64, "")
                                        }
                                        (true, None) => continue,
                                    };
                                entries.push((
                                    usize::try_from((*level).clamp(1, 6)).unwrap_or(1),
                                    label,
                                    anchor,
                                ));
                            }
                        }
                    }
                    Block::Div(b) => collect(layout, &b.1, max_level, counters, entries, depth + 1),
                    Block::BlockQuote(children) => {
                        collect(layout, children, max_level, counters, entries, depth + 1)
                    }
                    _ => {}
                }
            }
        }
        collect(self, &doc.blocks, max_level, &mut counters, &mut entries, 0);
        if entries.is_empty() {
            return Ok(());
        }
        let title = info.toc_title.as_deref().unwrap_or("Contents");
        let min_lvl = entries.iter().map(|(l, _, _)| *l).min().unwrap_or(1);
        let mapped: Vec<(usize, String, String)> = entries
            .into_iter()
            .map(|(l, label, anchor)| (l.saturating_sub(min_lvl), label, anchor))
            .collect();
        self.render_index_list(title, &mapped)
    }

    fn lof_block(&mut self, doc: &'d weavon_ast::Pandoc) -> Result<()> {
        let mut entries: Vec<(usize, String, String)> = Vec::new();
        let mut fig_idx = 0usize;
        fn collect(
            layout: &Layout<'_, '_>,
            blocks: &[Block],
            fig_idx: &mut usize,
            entries: &mut Vec<(usize, String, String)>,
            depth: usize,
        ) {
            if depth > layout.max_depth {
                return;
            }
            for block in blocks {
                if layout.is_hidden_block(block) {
                    continue;
                }
                match block {
                    Block::Figure(b) => {
                        let (attr, caption, _) = &**b;
                        let idx = *fig_idx;
                        *fig_idx += 1;
                        let text = stringify_blocks(&caption.long);
                        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                        let label = if text.is_empty() {
                            cat_u("Figure ", (idx + 1) as u64, "")
                        } else {
                            cat_us("Figure ", (idx + 1) as u64, ": ", &text, "")
                        };
                        let anchor = if attr.id.is_empty() {
                            cat_u("__weavon_lof_", idx as u64, "")
                        } else {
                            attr.id.to_string()
                        };
                        entries.push((0, label, anchor));
                    }
                    Block::Para(inlines) | Block::Plain(inlines) => {
                        if let Some((attr, alt, target)) = single_image(inlines)
                            && target.title.starts_with("fig:")
                        {
                            let idx = *fig_idx;
                            *fig_idx += 1;
                            let alt_text = image_alt(alt, &target.title);
                            let label = if alt_text.is_empty() {
                                cat_u("Figure ", (idx + 1) as u64, "")
                            } else {
                                cat_us("Figure ", (idx + 1) as u64, ": ", &alt_text, "")
                            };
                            let anchor = if attr.id.is_empty() {
                                cat_u("__weavon_lof_", idx as u64, "")
                            } else {
                                attr.id.to_string()
                            };
                            entries.push((0, label, anchor));
                        }
                    }
                    Block::Div(b) => collect(layout, &b.1, fig_idx, entries, depth + 1),
                    Block::BlockQuote(children) => {
                        collect(layout, children, fig_idx, entries, depth + 1)
                    }
                    _ => {}
                }
            }
        }
        collect(self, &doc.blocks, &mut fig_idx, &mut entries, 0);
        if entries.is_empty() {
            return Ok(());
        }
        self.render_index_list("List of Figures", &entries)
    }

    fn lot_block(&mut self, doc: &'d weavon_ast::Pandoc) -> Result<()> {
        let mut entries: Vec<(usize, String, String)> = Vec::new();
        let mut tbl_idx = 0usize;
        fn collect(
            layout: &Layout<'_, '_>,
            blocks: &[Block],
            tbl_idx: &mut usize,
            entries: &mut Vec<(usize, String, String)>,
            depth: usize,
        ) {
            if depth > layout.max_depth {
                return;
            }
            for block in blocks {
                if layout.is_hidden_block(block) {
                    continue;
                }
                match block {
                    Block::Table(table) => {
                        let idx = *tbl_idx;
                        *tbl_idx += 1;
                        let text = stringify_blocks(&table.caption.long);
                        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                        if !text.is_empty() {
                            let anchor = if table.attr.id.is_empty() {
                                cat_u("__weavon_lot_", idx as u64, "")
                            } else {
                                table.attr.id.to_string()
                            };
                            entries.push((
                                0,
                                cat_us("Table ", (idx + 1) as u64, ": ", &text, ""),
                                anchor,
                            ));
                        }
                    }
                    Block::Div(b) => collect(layout, &b.1, tbl_idx, entries, depth + 1),
                    Block::BlockQuote(children) => {
                        collect(layout, children, tbl_idx, entries, depth + 1)
                    }
                    _ => {}
                }
            }
        }
        collect(self, &doc.blocks, &mut tbl_idx, &mut entries, 0);
        if entries.is_empty() {
            return Ok(());
        }
        self.render_index_list("List of Tables", &entries)
    }

    fn render_index_list(
        &mut self,
        heading: &str,
        entries: &[(usize, String, String)],
    ) -> Result<()> {
        let size = self.s.font_size;
        let lh = self.body_lh();
        let (x, w) = self.content_box();
        self.x_ref_left = x;
        self.w_ref = w;
        self.tags.begin("TOC");
        let mut hstyle = self.style(size * 1.25);
        hstyle.bold = true;
        hstyle.color = HEADING;
        let mut hpieces = Vec::new();
        self.words(&mut hpieces, heading, &hstyle)?;
        self.tagged("P", |layout| {
            layout.paragraph(
                &hpieces,
                x,
                w,
                size * 1.25,
                size * 1.25 * 1.3,
                Align::Left,
                size * 0.45,
            )
        })?;
        for (indent_level, label, anchor) in entries {
            self.used_target_anchors.insert(anchor.clone());
            let (ix, iw) = indent(x, w, (*indent_level as f64) * 14.0);
            let link_idx = self.links.len();
            self.links.push(LinkInfo {
                target: LinkTarget::Anchor(anchor.clone()),
                text: label.clone(),
            });
            let mut lstyle = self.style(size);
            lstyle.link = Some(link_idx);
            lstyle.color = LINK;
            let mut pieces = Vec::new();
            self.words(&mut pieces, label, &lstyle)?;
            if let Some(&page_idx) = self.anchor_pages.get(anchor) {
                let mut pstyle = self.style(size);
                pstyle.color = MUTED;
                match self.toc_link_leader() {
                    Some(leader) => {
                        let id = self.ts.intern(&pstyle)?;
                        pieces.push(Piece::TocPage((page_idx + 1).to_string(), id, leader));
                    }
                    None => {
                        let page_str = cat_u(" \u{2026} ", (page_idx + 1) as u64, "");
                        self.words(&mut pieces, &page_str, &pstyle)?;
                    }
                }
            }
            self.tagged("TOCI", |layout| {
                layout.paragraph(&pieces, ix, iw, size, lh, Align::Left, size * 0.25)
            })?;
        }
        self.tags.end();
        self.gap(size * 1.2);
        Ok(())
    }

    /// Wraps a table of contents entry and draws each line that ends in its
    /// page number with a leader before the number, so the number ends at the
    /// right edge. The stored lines stay without leaders, so a wrap for a new
    /// page width starts from the entry text alone. A line with less than one
    /// em of room gets a plain space.
    fn fill_toc_leaders(
        &mut self,
        pieces: &[Piece],
        x: f64,
        w: f64,
        base: f64,
        lh: f64,
        align: Align,
    ) -> Result<()> {
        let pages: Vec<(String, LeaderKind)> = pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::TocPage(text, _, kind) => Some((text.clone(), *kind)),
                _ => None,
            })
            .collect();
        let base_dir = paragraph_base_direction(pieces, self.effective_dir());
        let mut cur_w = self.effective_width(x, w);
        let mut lines = self.wrap_prose_with_dir(pieces, x, cur_w, base, align, base_dir);
        let mut idx = 0;
        while let Some(cur_line) = lines.get(idx) {
            let (above, below) = cur_line.line_vertical_extra(base, lh, &self.ts);
            let (above, below) = (above.max(0.0), below.max(0.0));
            let page_before = self.page;
            self.ensure(lh + above + below)?;
            if self.page != page_before {
                let next_w = self.effective_width(x, w);
                if (next_w - cur_w).abs() >= 0.5 {
                    let remaining = self.lines_to_pieces(lines.get(idx..).unwrap_or(&[]));
                    cur_w = next_w;
                    lines = self.wrap_prose_with_dir(&remaining, x, cur_w, base, align, base_dir);
                    idx = 0;
                    continue;
                }
            }
            let line = self.with_leader(cur_line.clone(), &pages, cur_w, base);
            let top = self.y - above;
            let baseline = self.draw_line(&line, x, cur_w, top, lh, base, align);
            if let Some(marker) = self.marker.take() {
                self.draw_marker(&marker, baseline);
            }
            self.y -= lh + above + below;
            self.check_size()?;
            idx += 1;
        }
        Ok(())
    }

    /// Inserts a leader before the page number that ends `line`. The number
    /// can share a segment with the text before it in the same style, so the
    /// last segment is split there.
    fn with_leader(
        &mut self,
        mut line: Line,
        pages: &[(String, LeaderKind)],
        width: f64,
        base: f64,
    ) -> Line {
        let Some(last) = line.segs.last().filter(|seg| seg.boxed.is_none()) else {
            return line;
        };
        let Some((page_text, kind)) = pages
            .iter()
            .find(|(page, _)| last.text.trim_end().ends_with(page.as_str()))
        else {
            return line;
        };
        let text = last.text.trim_end();
        let prefix = text
            .get(..text.len() - page_text.len())
            .unwrap_or("")
            .to_owned();
        let (style, kind, page_text) = (last.style, *kind, page_text.clone());
        let page = Seg::text(page_text, style, &mut self.ts);
        line.segs.pop();
        if !prefix.is_empty() {
            line.segs.push(Seg::text(prefix, style, &mut self.ts));
        }
        let page_width = page.width;
        line.segs.push(page);
        let index = line.segs.len() - 1;
        let before: f64 = line
            .segs
            .iter()
            .take(index)
            .map(|seg| seg.width + seg.extra_advance)
            .sum();
        let available = width - line.indent - before - page_width;
        let gap = base * 0.5;
        let mut leader = if available - gap < base {
            Seg::text(" ".to_owned(), style, &mut self.ts)
        } else {
            Seg::leader(kind, style, available - gap, &mut self.ts)
        };
        leader.extra_advance = (available - leader.width).max(0.0);
        line.width = before + leader.width + leader.extra_advance + page_width;
        line.segs.insert(index, leader);
        line.justified = false;
        line.tz = 100.0;
        line
    }

    /// Returns the leader of the `::after` rule that a table of contents link
    /// matches with its `toc-link` class. Returns `None` when no rule applies,
    /// and `render_index_list` then keeps its fixed ellipsis and page number.
    fn toc_link_leader(&self) -> Option<LeaderKind> {
        let attr = Attr::new("", vec!["toc-link".into()], vec![]);
        self.s
            .sheet
            .link_pseudo
            .iter()
            .rev()
            .find(|rule| {
                rule.leader.is_some()
                    && rule.matches(
                        LinkPseudoPos::After,
                        &attr,
                        true,
                        &self.ancestor_classes,
                        &self.ancestor_ids,
                    )
            })
            .and_then(|rule| rule.leader)
    }

    fn blocks(&mut self, blocks: &'d [Block], x: f64, w: f64, depth: usize) -> Result<()> {
        for (idx, block) in blocks.iter().enumerate() {
            if self.is_hidden_block(block) {
                continue;
            }
            let (mut bx, mut bw) = if depth == 0 {
                let (cx, cw) = self.content_box();
                self.x_ref_left = cx;
                self.w_ref = cw;
                (cx, cw)
            } else {
                (x, w)
            };
            let (br_before, br_inside, br_after) = self.block_breaks(block);
            if br_before.is_some() {
                self.apply_break_before(br_before)?;
                if depth == 0 {
                    let (cx, cw) = self.content_box();
                    self.x_ref_left = cx;
                    self.w_ref = cw;
                    bx = cx;
                    bw = cw;
                }
            }
            let keep_inside = br_inside == Some(BreakInside::Avoid);
            let keep_with_next = br_after == Some(BreakAfter::Avoid) && idx + 1 < blocks.len();
            if keep_inside || keep_with_next {
                let meas_w = self.effective_width(bx, bw);
                let mut req_h = self.measure_block_height(block, meas_w, depth)?;
                if keep_with_next && let Some(next_block) = blocks.get(idx + 1) {
                    let (next_h, _) =
                        self.block_initial_fit_height(next_block, meas_w, 0.0, depth)?;
                    req_h += next_h;
                }
                self.ensure_keep_together(req_h)?;
                if depth == 0 {
                    let (cx, cw) = self.content_box();
                    self.x_ref_left = cx;
                    self.w_ref = cw;
                    bx = cx;
                    bw = cw;
                }
            }
            self.block(block, bx, bw, depth)?;
            if br_after == Some(BreakAfter::Page)
                && idx + 1 < blocks.len()
                && !self.at_physical_page_top()
            {
                self.new_physical_page()?;
                self.pending_gap = 0.0;
            }
        }
        Ok(())
    }

    fn block(&mut self, block: &'d Block, x: f64, w: f64, depth: usize) -> Result<()> {
        self.ctx.check_deadline()?;
        if self.is_hidden_block(block) {
            return Ok(());
        }
        let size = self.s.font_size;
        let lh = self.body_lh();
        if depth > self.max_depth {
            let style = self.style(size);
            let mut pieces = Vec::new();
            self.words(
                &mut pieces,
                &stringify_blocks(slice::from_ref(block)),
                &style,
            )?;
            let gap = self.para_gap();
            return self.tagged("P", |layout| {
                layout.paragraph(&pieces, x, w, size, lh, Align::Left, gap)
            });
        }
        if self.marker.is_some() && !matches!(block, Block::Para(_) | Block::Plain(_)) {
            self.place_marker()?;
        }
        match block {
            Block::Plain(inlines) | Block::Para(inlines) => {
                let gap = if matches!(block, Block::Plain(_)) {
                    size * 0.25
                } else {
                    self.para_gap()
                };
                if let Some((attr, alt, target)) = single_image(inlines)
                    && self.figure_image(attr, alt, target, x, w, depth)?
                {
                    self.gap(gap);
                    return Ok(());
                }
                self.start_page_group(self.s.sheet.para.page.as_ref());
                let style = self.style(size);
                let align = self.s.text_align;
                let span_dir = if self.effective_dir().is_none()
                    && let [Inline::Span(b)] = inlines.as_slice()
                {
                    attr_direction(&b.0)
                } else {
                    None
                };
                if let Some(d) = span_dir {
                    self.dir_stack.push(d);
                }
                let result = self.tagged("P", |layout| {
                    let mut pieces = Vec::new();
                    layout.inlines(inlines, &style, 0, &mut pieces)?;
                    layout.paragraph(&pieces, x, w, size, lh, align, gap)
                });
                if span_dir.is_some() {
                    self.dir_stack.pop();
                }
                result?;
            }
            Block::LineBlock(_) => {
                let style = self.style(size);
                self.tagged("P", |layout| {
                    let pieces = layout.flow(slice::from_ref(block), &style, depth)?;
                    let gap = layout.para_gap();
                    layout.paragraph(&pieces, x, w, size, lh, Align::Start, gap)
                })?;
            }
            Block::CodeBlock(b) => {
                let (attr, text) = &**b;
                self.tagged("Code", |layout| layout.code_block(attr, text, x, w))?;
            }
            Block::RawBlock(b) => {
                let (format, text) = &**b;
                self.raw_block(&format.0, text, x, w)?
            }
            Block::BlockQuote(children) => {
                self.tagged("BlockQuote", |layout| {
                    layout.begin_frame(FrameKind::Quote, x, w, 2.0 * lh)?;
                    let (cx, cw) = indent(x, w, 14.0);
                    layout.blocks(children, cx, cw, depth + 1)?;
                    layout.end_frame();
                    Ok(())
                })?;
            }
            Block::OrderedList(b) => {
                let (attributes, items) = &**b;
                let entries: Vec<(ListBody<'d>, MarkerKind)> = items
                    .iter()
                    .zip(ordered_markers(attributes, items.len()))
                    .map(|(item, marker)| (ListBody::Blocks(item), MarkerKind::Text(marker)))
                    .collect();
                self.list(items, entries, x, w, depth)?;
            }
            Block::BulletList(items) => {
                let bullet = if self.list_depth.is_multiple_of(2) {
                    "\u{2022}"
                } else {
                    "\u{2013}"
                };
                let entries: Vec<(ListBody<'d>, MarkerKind)> = items
                    .iter()
                    .map(|item| match split_task_item(item) {
                        Some((checkbox, rest_str, rest_inlines, is_plain)) => (
                            ListBody::Task {
                                rest_str,
                                rest_inlines,
                                is_plain,
                                tail: item.get(1..).unwrap_or(&[]),
                            },
                            MarkerKind::Checkbox(checkbox),
                        ),
                        None => (ListBody::Blocks(item), MarkerKind::Text(bullet.to_owned())),
                    })
                    .collect();
                self.list(items, entries, x, w, depth)?;
            }
            Block::DefinitionList(items) => {
                self.tags.begin("L");
                for (term, definitions) in items {
                    self.tags.begin("LI");
                    let mut style = self.style(size);
                    style.bold = true;
                    self.tagged("Lbl", |layout| {
                        let mut pieces = Vec::new();
                        layout.inlines(term, &style, 0, &mut pieces)?;
                        layout.paragraph(&pieces, x, w, size, lh, Align::Start, size * 0.2)
                    })?;
                    let (cx, cw) = indent(x, w, 18.0);
                    self.tagged("LBody", |layout| {
                        for definition in definitions {
                            layout.blocks(definition, cx, cw, depth + 1)?;
                        }
                        Ok(())
                    })?;
                    self.tags.end();
                    let gap = self.para_gap();
                    self.gap(gap);
                }
                self.tags.end();
            }
            Block::Header(b) => {
                let (level, attr, inlines) = &**b;
                let h_idx = usize::try_from((*level).clamp(1, 6)).unwrap_or(1) - 1;
                let page = self.s.sheet.headings[h_idx].page.clone();
                self.start_page_group(page.as_ref());
                self.heading(*level, attr, inlines, x, w)?
            }
            Block::HorizontalRule => {
                self.flush_gap();
                self.ensure(size)?;
                self.y -= size * 0.5;
                let y = self.y;
                let rx = self.shift_x(x);
                let ew = self.effective_width(x, w);
                line_to(self.fg(Mark::Artifact), RULE, 0.6, rx, y, rx + ew);
                self.y -= size * 0.5;
                let gap = self.para_gap();
                self.gap(gap);
            }
            Block::Table(table) => {
                self.tagged("Table", |layout| layout.table(table, x, w, depth))?
            }
            Block::Figure(b) => {
                let (attr, caption, children) = &**b;
                let fig_idx = self.figure_counter;
                self.figure_counter += 1;
                self.flush_gap();
                let sx = self.shift_x(x);
                self.anchor_here(&attr.id, sx);
                if attr.id.is_empty() {
                    self.anchor_here(&cat_u("__weavon_lof_", fig_idx as u64, ""), sx);
                }
                let caption_above = self.s.figure_caption_position == CaptionPosition::CaptionAbove;
                self.tagged("Div", |layout| {
                    if caption_above && !caption.long.is_empty() {
                        layout.caption(&caption.long, x, w, depth)?;
                    }
                    layout.blocks(children, x, w, depth + 1)?;
                    if !caption_above && !caption.long.is_empty() {
                        layout.caption(&caption.long, x, w, depth)?;
                    }
                    Ok(())
                })?;
            }
            Block::Div(b) => {
                let (attr, children) = &**b;
                self.div(attr, children, x, w, depth)?
            }
        }
        Ok(())
    }

    /// Draws caption blocks as a `/Caption` element.
    fn caption(&mut self, blocks: &'d [Block], x: f64, w: f64, depth: usize) -> Result<()> {
        self.mods.push(Mod::Caption);
        let result = self.tagged("Caption", |layout| layout.blocks(blocks, x, w, depth + 1));
        self.mods.pop();
        result
    }

    /// Draws a paragraph that holds only an image as a figure. A title that
    /// starts with `fig:` makes the alt text a caption. Returns `false` when
    /// the image does not load, so the paragraph shows the alt text.
    fn figure_image(
        &mut self,
        attr: &Attr,
        alt: &'d [Inline],
        target: &Target,
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<bool> {
        if self.is_hidden_attr("img", attr) {
            return Ok(false);
        }
        let is_fig = target.title.starts_with("fig:");
        let fig_idx = if is_fig {
            let idx = self.figure_counter;
            self.figure_counter += 1;
            Some(idx)
        } else {
            None
        };
        let alt_text = image_alt(alt, &target.title);
        let style = self.style(self.s.font_size);
        let Some(piece) = self.image_piece(attr, &alt_text, &target.url, &style)? else {
            return Ok(false);
        };
        self.flush_gap();
        if let Some(idx) = fig_idx
            && attr.id.is_empty()
        {
            let sx = self.shift_x(x);
            self.anchor_here(&cat_u("__weavon_lof_", idx as u64, ""), sx);
        }
        let caption_above = self.s.figure_caption_position == CaptionPosition::CaptionAbove;
        let emit_caption = |layout: &mut Self| -> Result<()> {
            layout.flush_gap();
            layout.mods.push(Mod::Caption);
            let result = layout.tagged("Caption", |layout| {
                let style = layout.style(layout.s.font_size);
                let mut pieces = Vec::new();
                layout.inlines(alt, &style, depth + 1, &mut pieces)?;
                let (size, lh) = (layout.s.font_size, layout.body_lh());
                let gap = layout.para_gap();
                layout.paragraph(&pieces, x, w, size, lh, Align::Center, gap)
            });
            layout.mods.pop();
            result
        };
        if caption_above && is_fig && !alt.is_empty() {
            emit_caption(self)?;
        }
        self.block_image_with_anchor(&piece, x, w, &attr.id)?;
        if !caption_above && is_fig && !alt.is_empty() {
            emit_caption(self)?;
        }
        Ok(true)
    }

    /// Returns the index of the heading that holds `inlines` in the table of
    /// contents order. Returns `None` when the table of contents is off.
    fn heading_anchor(&self, inlines: &[Inline]) -> Option<usize> {
        self.heading_index.get(&heading_key(inlines)).copied()
    }

    fn heading(
        &mut self,
        level: i64,
        attr: &Attr,
        inlines: &'d [Inline],
        x: f64,
        w: f64,
    ) -> Result<()> {
        let index = usize::try_from(level.clamp(1, 6)).unwrap_or(1) - 1;
        let heading = self.s.headings[index].clone();
        let size = heading.size;
        let lh = size * heading.line_height;
        if index < self.s.heading_break && !self.at_top() {
            self.new_page()?;
            self.pending_gap = 0.0;
        }
        self.gap(heading.before);
        self.flush_gap();
        let mut style = self.style(size);
        style.bold = true;
        style.color = heading.color;
        if let Some(family) = &heading.family {
            style.mono = family.mono;
            style.family = self.ts.fonts_mut().resolve_family(&family.names);
        }
        style.emphasis = self.s.sheet.body.text_emphasis.flatten();
        let mut counters = std::mem::take(&mut self.section_numbers);
        let section_number = self.advance_section_number(&mut counters, level, attr);
        self.section_numbers = counters;
        let mut pieces = Vec::new();
        if let Some(num) = section_number.as_deref().filter(|s| !s.is_empty()) {
            self.words(&mut pieces, num, &style)?;
            pieces.push(Piece::Space(self.ts.intern(&style)?));
        }
        self.inlines(inlines, &style, 0, &mut pieces)?;
        let heading_dir = paragraph_base_direction(
            &pieces,
            attr_direction(attr).or_else(|| self.effective_dir()),
        );
        let mut cur_w = self.effective_width(x, w);
        let heading_align = heading.align;
        let mut lines = self.wrap_heading_lines(&pieces, cur_w, size, heading_align, heading_dir);
        // Keep the heading with at least two lines of the next block.
        let keep = lines.len() as f64 * lh + 2.5 * self.body_lh();
        self.ensure(keep)?;
        let next_w = self.effective_width(x, w);
        if (next_w - cur_w).abs() >= 0.5 {
            cur_w = next_w;
            lines = self.wrap_heading_lines(&pieces, cur_w, size, heading_align, heading_dir);
        }
        let page = self.page_index();
        let top = self.y;
        let sx = self.shift_x(x);
        let raw_title = heading_plain_text(inlines);
        let title = match section_number.as_deref().filter(|s| !s.is_empty()) {
            Some(num) if !raw_title.is_empty() => cat3(num, " ", &raw_title),
            _ => raw_title,
        };
        if !title.is_empty() {
            const HTAGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
            let string_name = self
                .resolve_element_box_rule(HTAGS[index], attr)
                .string_set
                .or_else(|| heading.string_set.clone());
            if let Some(name) = string_name {
                self.record_string_set(&name, page, &title);
            }
            self.outlines.push(Outline {
                level: index + 1,
                title,
                page,
                x: sx + self.col_dx,
                y: top,
            });
        }
        self.anchor_at(&attr.id, sx, top);
        if attr.id.is_empty()
            && let Some(h_idx) = self.heading_anchor(inlines)
        {
            self.anchor_at(&cat_u("__weavon_toc_h_", h_idx as u64, ""), sx, top);
        }
        const TAGS: [&str; 6] = ["H1", "H2", "H3", "H4", "H5", "H6"];
        self.tagged(TAGS[index], |layout| {
            let mut idx = 0;
            while let Some(cur_line) = lines.get(idx) {
                let page_before = layout.page;
                let (above, below) = cur_line.line_vertical_extra(size, lh, &layout.ts);
                let (above, below) = (above.max(0.0), below.max(0.0));
                layout.ensure(lh + above + below)?;
                if layout.page != page_before {
                    let nw = layout.effective_width(x, w);
                    if (nw - cur_w).abs() >= 0.5 {
                        let remaining = layout.lines_to_pieces(lines.get(idx..).unwrap_or(&[]));
                        cur_w = nw;
                        lines = layout.wrap_heading_lines(
                            &remaining,
                            cur_w,
                            size,
                            heading_align,
                            heading_dir,
                        );
                        idx = 0;
                        continue;
                    }
                }
                let line_top = layout.y - above;
                let baseline =
                    layout.draw_line(cur_line, x, cur_w, line_top, lh, size, heading_align);
                if let Some(marker) = layout.marker.take() {
                    layout.draw_marker(&marker, baseline);
                }
                layout.y -= lh + above + below;
                layout.check_size()?;
                idx += 1;
            }
            Ok(())
        })?;
        self.gap(heading.after);
        Ok(())
    }

    fn wrap_heading_lines(
        &mut self,
        pieces: &[Piece],
        w: f64,
        size: f64,
        align: Align,
        heading_dir: Direction,
    ) -> Vec<Line> {
        let mut lines = if knuth_plass::pieces_have_cjk(pieces) {
            knuth_plass::break_paragraph(
                pieces,
                BreakConfig {
                    width: w,
                    base_size: size,
                    align: align.resolve(heading_dir),
                    hyphens: Hyphens::None,
                    lang: self.s.lang,
                    protrusion: false,
                    expansion: false,
                    max_left_protrusion: 0.0,
                    max_right_protrusion: 0.0,
                    autospace: self.s.text_autospace,
                    spacing_trim: self.s.text_spacing_trim,
                    line_break: self.s.line_break,
                    word_break: self.s.word_break,
                    text_indent: 0.0,
                },
                &mut self.ts,
            )
        } else {
            wrap_with_soft_hyphens(pieces, w, false, &mut self.ts)
        };
        for line in &mut lines {
            line.base_dir = heading_dir;
        }
        lines
    }

    fn highlight_code_lines(&self, attr: &Attr, text: &str) -> Result<Option<Vec<SourceLine>>> {
        if self.s.highlight_style.is_none() || attr.classes.is_empty() {
            return Ok(None);
        }
        let registry = self
            .s
            .highlight_registry
            .as_ref()
            .unwrap_or_else(|| HighlightRegistry::embedded());
        match registry.highlight_classes_with_deadline(
            &attr.classes,
            text,
            self.max_depth,
            self.ctx.deadline(),
        ) {
            None => Ok(None),
            Some(Ok(code)) => Ok(Some(code.lines)),
            Some(Err(HighlightError::DeadlinePassed)) => {
                self.ctx.check_deadline()?;
                Ok(None)
            }
            Some(Err(HighlightError::Failed(_))) => Ok(None),
        }
    }

    fn code_block(&mut self, attr: &Attr, text: &str, x: f64, w: f64) -> Result<()> {
        let size = self.s.font_size * 0.86;
        let lh = size * 1.38;
        let highlighted = self.highlight_code_lines(attr, text)?;
        let (frame_fill, frame_border, default_fg, line_num_fg, active_hl) =
            match (&highlighted, &self.s.highlight_style) {
                (Some(_), Some(hl)) => {
                    let bg = hl
                        .background_color
                        .map(hl_color_to_rgb)
                        .unwrap_or(CODE_FILL);
                    let border = hl
                        .background_color
                        .map(|c| code_border_for_bg(hl_color_to_rgb(c)))
                        .unwrap_or(CODE_BORDER);
                    let fg = hl.default_color.map(hl_color_to_rgb).unwrap_or(CODE_TEXT);
                    let num_fg = hl
                        .line_number_color
                        .map(hl_color_to_rgb)
                        .unwrap_or_else(|| line_number_fallback_color(bg, fg));
                    (bg, border, fg, num_fg, Some(hl))
                }
                _ => (CODE_FILL, CODE_BORDER, CODE_TEXT, MUTED, None),
            };
        let frame_kind = FrameKind::Code {
            fill: frame_fill,
            border: frame_border,
        };
        let pad = frame_kind.padding();
        self.begin_frame(frame_kind, x, w, 2.0 * pad + lh)?;

        let mut base_style = self.style(size);
        base_style.mono = true;
        if self.mods.is_empty() {
            base_style.color = default_fg;
        }
        let char_width = self.ts.fonts.measure(" ", Font::MONO) * size;
        let base_id = self.ts.intern(&base_style)?;

        let mut token_ids = [None; TokenType::ALL.len()];
        let logical_lines: Vec<Vec<(StyleId, String)>> = match highlighted {
            Some(lines) if !lines.is_empty() => {
                let mut out_lines = Vec::with_capacity(lines.len());
                for source_line in lines {
                    let mut spans = Vec::with_capacity(source_line.len());
                    for (tt, tok_text) in source_line {
                        let id = if let (Some(hl), true) = (active_hl, self.mods.is_empty()) {
                            let slot = &mut token_ids[tt as usize];
                            match *slot {
                                Some(id) => id,
                                None => {
                                    let styled = token_run_style(&base_style, hl, tt, None);
                                    let id = self.ts.intern(&styled)?;
                                    *slot = Some(id);
                                    id
                                }
                            }
                        } else {
                            base_id
                        };
                        spans.push((id, tok_text));
                    }
                    out_lines.push(spans);
                }
                out_lines
            }
            Some(_) => vec![Vec::new()],
            None => text
                .split('\n')
                .map(|raw| vec![(base_id, raw.to_owned())])
                .collect(),
        };

        let number_lines = has_number_lines(attr);
        let start_from = code_start_from(attr);
        let digits = if number_lines {
            code_line_number_digits(start_from, logical_lines.len().max(1))
        } else {
            0
        };
        let raw_gutter = if number_lines {
            (digits as f64 + 1.5) * char_width
        } else {
            0.0
        };

        let mut ascii_widths = [None; 128];
        for (line_idx, tokens) in logical_lines.into_iter().enumerate() {
            self.ensure(lh)?;
            let cur_w = self.effective_width(x, w);
            let inset = (pad + 2.0).min((cur_w - 1.0).max(0.0) / 2.0);
            let inner_x = x + inset;
            let inner_w = (cur_w - 2.0 * inset).max(1.0);
            let mut gutter_w = if number_lines && raw_gutter < inner_w * 0.4 {
                raw_gutter
            } else {
                0.0
            };
            let mut code_x = inner_x + gutter_w;
            let mut code_w = (inner_w - gutter_w).max(1.0);
            let mut checkbox_w = char_width.min(code_w).max(0.01);

            let line_label = if number_lines {
                Some(format!(
                    "{:>width$}",
                    start_from.saturating_add(line_idx as i64),
                    width = digits
                ))
            } else {
                None
            };
            let mut first_visual = true;
            let mut emitted_visual = false;

            let mut line = Line::default();
            let mut run = String::new();
            let mut run_id = base_id;
            let mut line_w = 0.0;
            let mut line_has_content = false;

            for (tok_id, raw_tok) in tokens {
                let expanded = raw_tok.trim_end_matches('\r').replace('\t', "    ");
                for c in expanded.chars().filter(|c| !c.is_control()) {
                    let cw = if Checkbox::from_char(c).is_some() {
                        checkbox_w
                    } else if (c as u32) < 128 {
                        let slot = &mut ascii_widths[c as usize];
                        if let Some(cached) = *slot {
                            cached
                        } else {
                            let mut buf = [0u8; 4];
                            let measured = self.ts.measure(c.encode_utf8(&mut buf), base_id);
                            *slot = Some(measured);
                            measured
                        }
                    } else {
                        let mut buf = [0u8; 4];
                        self.ts.measure(c.encode_utf8(&mut buf), tok_id)
                    };
                    if line_has_content && line_w + cw > code_w + 0.01 {
                        if !run.is_empty() {
                            line.push(Seg::text(std::mem::take(&mut run), run_id, &mut self.ts));
                        }
                        self.ensure(lh)?;
                        let top = self.y;
                        self.emit_line(&line, code_x, code_w, lh, size, Align::Left)?;
                        if first_visual
                            && gutter_w > 0.0
                            && let Some(label) = line_label.as_deref()
                        {
                            let baseline = top - (lh - size) / 2.0 - 0.78 * size;
                            let gx = self.shift_x(inner_x);
                            self.show_text(
                                Mark::Artifact,
                                label,
                                Font::MONO,
                                size,
                                line_num_fg,
                                (gx, baseline),
                                Direction::Ltr,
                            );
                        }
                        first_visual = false;
                        emitted_visual = true;
                        self.ensure(lh)?;
                        let updated_w = self.effective_width(x, w);
                        let updated_inset = (pad + 2.0).min((updated_w - 1.0).max(0.0) / 2.0);
                        let updated_inner_w = (updated_w - 2.0 * updated_inset).max(1.0);
                        gutter_w = if number_lines && raw_gutter < updated_inner_w * 0.4 {
                            raw_gutter
                        } else {
                            0.0
                        };
                        code_x = x + updated_inset + gutter_w;
                        code_w = (updated_inner_w - gutter_w).max(1.0);
                        checkbox_w = char_width.min(code_w).max(0.01);
                        line = Line::default();
                        line_w = 0.0;
                    }
                    if let Some(kind) = Checkbox::from_char(c) {
                        if !run.is_empty() {
                            line.push(Seg::text(std::mem::take(&mut run), run_id, &mut self.ts));
                        }
                        line.push(Seg::checkbox_with_width(kind, tok_id, checkbox_w));
                    } else {
                        if !run.is_empty() && run_id != tok_id {
                            line.push(Seg::text(std::mem::take(&mut run), run_id, &mut self.ts));
                        }
                        run_id = tok_id;
                        run.push(c);
                    }
                    line_w += cw;
                    line_has_content = true;
                }
            }
            if !run.is_empty() {
                line.push(Seg::text(run, run_id, &mut self.ts));
            }
            if line_has_content || !emitted_visual {
                self.ensure(lh)?;
                let top = self.y;
                self.emit_line(&line, code_x, code_w, lh, size, Align::Left)?;
                if first_visual
                    && gutter_w > 0.0
                    && let Some(label) = line_label.as_deref()
                {
                    let baseline = top - (lh - size) / 2.0 - 0.78 * size;
                    let gx = self.shift_x(inner_x);
                    self.show_text(
                        Mark::Artifact,
                        label,
                        Font::MONO,
                        size,
                        line_num_fg,
                        (gx, baseline),
                        Direction::Ltr,
                    );
                }
            }
        }
        self.end_frame();
        Ok(())
    }

    fn raw_block(&mut self, format: &str, text: &str, x: f64, w: f64) -> Result<()> {
        if inline_html::is_html(format) {
            let trimmed = text.trim_start();
            if !trimmed.starts_with("<!--") && !trimmed.to_ascii_lowercase().starts_with("<style") {
                let names = inline_html::tag_names(text);
                if names.is_empty() {
                    self.html_ignored.push("html".into());
                }
                self.html_ignored.extend(names);
            }
            return Ok(());
        }
        if !latex_boundary::is_latex(format) {
            return Ok(());
        }
        let items = latex_boundary::parse(text, self.s.font_size);
        let unsupported = items.iter().any(|item| match item {
            Tex::Env { .. } | Tex::Unknown(_) => true,
            Tex::Package { name, .. } => !latex_boundary::is_supported_package(name),
            _ => false,
        });
        if unsupported && self.s.fallback == PdfFallbackMode::Fragment {
            match self.fragment(text, x, w)? {
                None => return Ok(()),
                Some(reason) => self.pending_diagnostics.push(
                    Diagnostic::warning(
                        "W_PDF_FRAGMENT_FAILED",
                        cat3(
                            "The raw LaTeX fragment did not compile, so the PDF skips it: ",
                            &reason,
                            ".",
                        ),
                    )
                    .with_help(
                        "Install lualatex, xelatex, or pdflatex, or fix the LaTeX of the fragment.",
                    ),
                ),
            }
        }
        let mut unknown = Vec::new();
        let mut pieces = Vec::new();
        let base = self.style(self.s.font_size);
        for item in items {
            match item {
                Tex::Run(run) => {
                    let mut style = base.clone();
                    style.bold = run.bold;
                    style.italic = run.italic;
                    style.mono = run.mono;
                    style.family = None;
                    self.words(&mut pieces, &run.text, &style)?;
                }
                Tex::Break => pieces.push(Piece::Break),
                Tex::PageBreak | Tex::VSpace(_) => {
                    self.raw_text(&mut pieces, x, w)?;
                    match item {
                        Tex::PageBreak => {
                            if !self.at_top() {
                                self.new_page()?;
                            }
                            self.pending_gap = 0.0;
                        }
                        Tex::VSpace(points) => {
                            self.flush_gap();
                            if !self.at_top() {
                                self.y -= points.min(self.y - self.content_bottom()).max(0.0);
                            }
                        }
                        _ => {}
                    }
                }
                Tex::Package { name, .. } => {
                    if !latex_boundary::is_supported_package(&name) {
                        let help = if self.s.fallback == PdfFallbackMode::Fragment {
                            "Use --pdf-fallback=document or an external engine, for example --pdf-engine=lualatex."
                        } else {
                            "Use --pdf-fallback=fragment or an external engine, for example --pdf-engine=lualatex."
                        };
                        self.pending_diagnostics.push(
                            Diagnostic::warning(
                                "W_PDF_LATEX_PACKAGE_UNSUPPORTED",
                                cat3(
                                    "The embedded PDF engine does not support the LaTeX package ",
                                    &name,
                                    " and skips it.",
                                ),
                            )
                            .with_help(help),
                        );
                    }
                }
                Tex::Define { .. } => {}
                Tex::Env { name, .. } => unknown.push(cat3("begin{", &name, "}")),
                Tex::Unknown(name) => unknown.push(name),
            }
        }
        self.raw_text(&mut pieces, x, w)?;
        self.unsupported_latex(unknown);
        Ok(())
    }

    /// Draws the text of raw LaTeX as a paragraph.
    fn raw_text(&mut self, pieces: &mut Vec<Piece>, x: f64, w: f64) -> Result<()> {
        if !has_visible_piece(pieces) {
            pieces.clear();
            return Ok(());
        }
        let pieces = std::mem::take(pieces);
        let (size, lh, gap) = (self.s.font_size, self.body_lh(), self.para_gap());
        self.tagged("P", |layout| {
            layout.paragraph(&pieces, x, w, size, lh, Align::Left, gap)
        })
    }

    /// Compiles raw LaTeX as a standalone fragment and places its first
    /// page as a vector figure. Returns the reason when it fails.
    fn fragment(&mut self, source: &str, x: f64, w: f64) -> Result<Option<String>> {
        self.ctx.check_deadline()?;
        let preamble = self.s.preamble.clone();
        let mut key_bytes = Vec::with_capacity(preamble.len() + 1 + source.len());
        key_bytes.extend_from_slice(preamble.as_bytes());
        key_bytes.push(0);
        key_bytes.extend_from_slice(source.as_bytes());
        let key = sha256_hex(&key_bytes);

        let (index, natural) = if let Some(cached) = self.images.fragment_cached(&key).cloned() {
            match cached {
                Ok(hit) => hit,
                Err(reason) => return Ok(Some(reason)),
            }
        } else {
            let pdf = match latex_boundary::compile_fragment(self.ctx, &preamble, source) {
                Ok(pdf) => pdf,
                Err(reason) => {
                    self.images.cache_fragment(key, Err(reason.clone()));
                    return Ok(Some(reason));
                }
            };
            let limit = usize::try_from(self.ctx.limits.max_resource_size).unwrap_or(usize::MAX);
            let page = match page_import::import_first_page(&pdf, 20_000, limit) {
                Ok(page) => page,
                Err(reason) => {
                    let msg = cat2("the fragment PDF does not import: ", &reason);
                    self.images.cache_fragment(key, Err(msg.clone()));
                    return Ok(Some(msg));
                }
            };
            let [x1, y1, x2, y2] = page.bbox;
            let natural = (x2 - x1, y2 - y1);
            let Some(index) = self.images.add_form(Form::Page(Box::new(page)), natural) else {
                let msg = "the document has too many images".to_owned();
                self.images.cache_fragment(key, Err(msg.clone()));
                return Ok(Some(msg));
            };
            self.images.cache_fragment(key, Ok((index, natural)));
            (index, natural)
        };
        let style = self.style(self.s.font_size);
        let alt: String = source.trim().chars().take(1000).collect();
        let piece = ImagePiece {
            index,
            width: natural.0,
            height: natural.1,
            alt,
            style: self.ts.intern(&style)?,
            size: style.font_size(),
            align: None,
            baseline: None,
        };
        self.tagged("Div", |layout| layout.block_image(&piece, x, w))?;
        let gap = self.para_gap();
        self.gap(gap);
        Ok(None)
    }

    fn list(
        &mut self,
        items: &'d [Vec<Block>],
        entries: Vec<(ListBody<'d>, MarkerKind)>,
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        let style = self.style(self.s.font_size);
        let id = self.ts.intern(&style)?;
        let marker_size = self.ts.style(id).font_size();
        let widest = entries
            .iter()
            .map(|(_, marker)| match marker {
                MarkerKind::Text(text) => self.ts.measure(text, id),
                MarkerKind::Checkbox(_) => Checkbox::advance(marker_size),
            })
            .fold(0.0, f64::max);
        let gutter = (widest + 8.0).max(18.0);
        let stacked_marker = w - gutter < MIN_LIST_BODY_WIDTH;
        let list_dir = self
            .effective_dir()
            .unwrap_or_else(|| list_blocks_direction(items));
        let rtl_list = list_dir == Direction::Rtl;
        let (cx, cw) = if stacked_marker {
            (x, w)
        } else if rtl_list {
            (x, w - gutter)
        } else {
            (x + gutter, w - gutter)
        };
        let tight = items
            .iter()
            .all(|item| !matches!(item.first(), Some(Block::Para(_))));
        let item_gap = if tight {
            self.s.font_size * 0.25
        } else {
            self.para_gap()
        };
        self.list_depth += 1;
        self.tags.begin("L");
        for (body, marker) in entries {
            self.ctx.check_deadline()?;
            let list_item = self.tags.begin("LI");
            let lbl_elem = self.tags.create("Lbl", list_item);
            if stacked_marker {
                let (body_h, body_break) = match &body {
                    ListBody::Blocks(blocks) => match blocks.first() {
                        Some(first) => self.block_initial_fit_height(first, cw, 0.0, depth + 1)?,
                        None => (0.0, false),
                    },
                    ListBody::Task {
                        rest_str,
                        rest_inlines,
                        tail,
                        ..
                    } => {
                        if !rest_str.is_empty() || !rest_inlines.is_empty() {
                            (
                                self.task_first_fit_height(
                                    rest_str,
                                    rest_inlines,
                                    &style,
                                    id,
                                    cw,
                                    0.0,
                                )?,
                                false,
                            )
                        } else {
                            match tail.first() {
                                Some(first) => {
                                    self.block_initial_fit_height(first, cw, 0.0, depth + 1)?
                                }
                                None => (0.0, false),
                            }
                        }
                    }
                };
                self.flush_gap();
                if body_break && !self.at_top() {
                    self.new_page()?;
                    self.pending_gap = 0.0;
                } else {
                    self.ensure(self.body_lh() + body_h + 0.05)?;
                }
                self.marker = Some(Marker {
                    kind: marker,
                    style: id,
                    pos: if rtl_list {
                        MarkerPos::RightAligned {
                            right: x + w,
                            min_x: x,
                        }
                    } else {
                        MarkerPos::LeftAligned { x, max_w: w }
                    },
                    elem: lbl_elem,
                    dir: list_dir,
                });
                self.place_marker()?;
                self.y -= self.body_lh();
            } else {
                self.marker = Some(Marker {
                    kind: marker,
                    style: id,
                    pos: if rtl_list {
                        MarkerPos::LeftAligned {
                            x: x + cw + 6.0,
                            max_w: (gutter - 6.0).max(1.0),
                        }
                    } else {
                        MarkerPos::RightAligned {
                            right: cx - 6.0,
                            min_x: x,
                        }
                    },
                    elem: lbl_elem,
                    dir: list_dir,
                });
            }
            self.tagged("LBody", |layout| match body {
                ListBody::Blocks(blocks) => layout.blocks(blocks, cx, cw, depth + 1),
                ListBody::Task {
                    rest_str,
                    rest_inlines,
                    is_plain,
                    tail,
                } => {
                    if !rest_str.is_empty() || !rest_inlines.is_empty() {
                        layout.task_first_block(
                            rest_str,
                            rest_inlines,
                            is_plain,
                            cx,
                            cw,
                            depth + 1,
                        )?;
                    }
                    layout.blocks(tail, cx, cw, depth + 1)
                }
            })?;
            if self.marker.is_some() {
                self.place_marker()?;
                self.y -= self.body_lh();
            }
            self.tags.end();
            self.gap(item_gap);
        }
        self.tags.end();
        self.list_depth -= 1;
        let gap = self.para_gap();
        self.gap(gap);
        Ok(())
    }

    fn task_first_block(
        &mut self,
        rest_str: &str,
        rest_inlines: &'d [Inline],
        is_plain: bool,
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        self.ctx.check_deadline()?;
        let size = self.s.font_size;
        let lh = self.body_lh();
        let gap = if is_plain {
            size * 0.25
        } else {
            self.para_gap()
        };
        if depth > self.max_depth {
            let style = self.style(size);
            let mut pieces = Vec::new();
            if !rest_str.is_empty() {
                self.words(&mut pieces, rest_str, &style)?;
            }
            let text = stringify(rest_inlines);
            if !text.is_empty() {
                self.words(&mut pieces, &text, &style)?;
            }
            return self.tagged("P", |layout| {
                layout.paragraph(&pieces, x, w, size, lh, Align::Left, gap)
            });
        }
        if rest_str.is_empty()
            && let Some((attr, alt, target)) = single_image(rest_inlines)
            && self.figure_image(attr, alt, target, x, w, depth)?
        {
            self.gap(gap);
            return Ok(());
        }
        let style = self.style(size);
        let align = self.s.text_align;
        self.tagged("P", |layout| {
            let mut pieces = Vec::new();
            if !rest_str.is_empty() {
                layout.words(&mut pieces, rest_str, &style)?;
            }
            layout.inlines(rest_inlines, &style, 0, &mut pieces)?;
            layout.paragraph(&pieces, x, w, size, lh, align, gap)
        })
    }

    fn push_ancestors(&mut self, attr: &Attr) -> (usize, usize) {
        let prev_classes = self.ancestor_classes.len();
        let prev_ids = self.ancestor_ids.len();
        for cls in &attr.classes {
            self.ancestor_classes.push(cls.to_string());
        }
        if !attr.id.is_empty() {
            self.ancestor_ids.push(attr.id.to_string());
        }
        (prev_classes, prev_ids)
    }

    fn pop_ancestors(&mut self, prev: (usize, usize)) {
        self.ancestor_classes.truncate(prev.0);
        self.ancestor_ids.truncate(prev.1);
    }

    fn resolve_div_style(&self, attr: &Attr) -> DivStyle {
        let base = self
            .s
            .sheet
            .resolve_box("div", attr, &self.ancestor_classes);
        div_style_with_base(base, attr, self.s.font_size)
    }

    /// Applies a CSS `page` property. The name starts a page group at the
    /// current position, which is the page where the box begins.
    ///
    /// The page opened with the rules of the name before it. When the box
    /// starts the page, the flow moves to the top of the named page, so its
    /// size and top margin place the first line.
    fn start_page_group(&mut self, page: Option<&Option<String>>) {
        if let Some(Some(name)) = page {
            let at_start = self.frames.is_empty() && self.at_physical_page_top();
            let old_top = self.top();
            self.page_names.start(self.page, name);
            if at_start {
                let dy = self.top() - old_top;
                self.y += dy;
                self.col_top += dy;
                self.page_top += dy;
            }
        }
    }

    fn record_string_set(&mut self, name: &str, page: usize, value: &str) {
        let pos = self
            .page_strings
            .binary_search_by(|(k, _)| k.as_str().cmp(name));
        if pos.is_err() && self.page_strings.len() >= MAX_PAGE_STRING_NAMES {
            return;
        }
        let mut clean = String::new();
        for word in value.split_whitespace() {
            if !clean.is_empty() {
                push_bounded(&mut clean, " ", MAX_GENERATED_TEXT_BYTES);
            }
            push_bounded(&mut clean, word, MAX_GENERATED_TEXT_BYTES);
            if clean.len() >= MAX_GENERATED_TEXT_BYTES {
                break;
            }
        }
        match pos {
            Ok(i) => self.page_strings[i].1.push((page, clean)),
            Err(i) => self
                .page_strings
                .insert(i, (name.to_owned(), vec![(page, clean)])),
        }
    }

    fn resolve_string(&self, name: &str, policy: StringPolicy, page_index: usize) -> String {
        let Ok(i) = self
            .page_strings
            .binary_search_by(|(k, _)| k.as_str().cmp(name))
        else {
            return String::new();
        };
        let entries = &self.page_strings[i].1;
        match policy {
            StringPolicy::First => {
                if let Some((_, text)) = entries.iter().find(|(p, _)| *p == page_index) {
                    return text.clone();
                }
                entries
                    .iter()
                    .rev()
                    .find(|(p, _)| *p < page_index)
                    .map(|(_, text)| text.clone())
                    .unwrap_or_default()
            }
            StringPolicy::Last => entries
                .iter()
                .rev()
                .find(|(p, _)| *p <= page_index)
                .map(|(_, text)| text.clone())
                .unwrap_or_default(),
            StringPolicy::Start => entries
                .iter()
                .rev()
                .find(|(p, _)| *p < page_index)
                .or_else(|| entries.iter().find(|(p, _)| *p == page_index))
                .map(|(_, text)| text.clone())
                .unwrap_or_default(),
        }
    }

    fn block_breaks(
        &self,
        block: &Block,
    ) -> (Option<BreakBefore>, Option<BreakInside>, Option<BreakAfter>) {
        let empty = Attr::default();
        let (tag, attr) = match block {
            Block::Div(b) => ("div", &b.0),
            Block::Figure(b) => ("figure", &b.0),
            Block::Table(table) => ("table", &table.attr),
            Block::CodeBlock(b) => ("pre", &b.0),
            Block::Header(b) => {
                let (level, attr, _) = &**b;
                let idx = usize::try_from((*level).clamp(1, 6)).unwrap_or(1) - 1;
                let h = &self.s.headings[idx];
                const HTAGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
                let rule = self.resolve_element_box_rule(HTAGS[idx], attr);
                return (
                    rule.break_before.or(h.break_before),
                    rule.break_inside,
                    rule.break_after.or(h.break_after),
                );
            }
            Block::BlockQuote(_) => ("blockquote", &empty),
            Block::BulletList(_) => ("ul", &empty),
            Block::OrderedList(_) => ("ol", &empty),
            Block::Para(_) | Block::Plain(_) => {
                return (
                    self.s.sheet.para.break_before,
                    self.s.sheet.para.break_inside,
                    self.s.sheet.para.break_after,
                );
            }
            _ => return (None, None, None),
        };
        let rule = self.resolve_element_box_rule(tag, attr);
        (rule.break_before, rule.break_inside, rule.break_after)
    }

    fn resolve_element_box_rule(&self, tag: &str, attr: &Attr) -> BoxRule {
        let mut rule = self.s.sheet.resolve_box(tag, attr, &self.ancestor_classes);
        for (key, value) in &attr.attributes {
            if key.eq_ignore_ascii_case("style") {
                let decls = css::declarations(value);
                css::parse_box_declarations(&decls, &mut rule);
            }
        }
        rule
    }

    fn apply_break_before(&mut self, br: Option<BreakBefore>) -> Result<()> {
        match br {
            Some(BreakBefore::Page) => {
                if !self.at_physical_page_top() {
                    self.new_physical_page()?;
                    self.pending_gap = 0.0;
                }
            }
            Some(BreakBefore::Left) => {
                // Target an even 1-based physical page (`page_index % 2 == 1`).
                if !self.at_physical_page_top() || self.page_index().is_multiple_of(2) {
                    self.new_physical_page()?;
                    self.pending_gap = 0.0;
                }
                if self.page_index().is_multiple_of(2) {
                    self.new_physical_page()?;
                    self.pending_gap = 0.0;
                }
            }
            Some(BreakBefore::Right) => {
                // Target an odd 1-based physical page (`page_index % 2 == 0`).
                if !self.at_physical_page_top() || !self.page_index().is_multiple_of(2) {
                    self.new_physical_page()?;
                    self.pending_gap = 0.0;
                }
                if !self.page_index().is_multiple_of(2) {
                    self.new_physical_page()?;
                    self.pending_gap = 0.0;
                }
            }
            Some(BreakBefore::Auto) | None => {}
        }
        Ok(())
    }

    /// Moves to a fresh page when `full_height` does not fit in the remaining
    /// space on the current page AND DOES fit on a fresh page. Blocks taller
    /// than a full page render normally without causing infinite page breaks.
    fn ensure_keep_together(&mut self, full_height: f64) -> Result<()> {
        self.flush_gap();
        if self.at_top() || full_height <= 0.0 {
            return Ok(());
        }
        let avail = self.y - self.content_bottom();
        if full_height <= avail + 0.01 {
            return Ok(());
        }
        let next_g = self.page_geom(self.page + 1);
        let fresh_room =
            (next_g.height - next_g.top - next_g.bottom - 2.0 * self.reserved_bottom_pad())
                .max(1.0);
        if full_height <= fresh_room + 0.01 {
            self.new_page()?;
            self.pending_gap = 0.0;
        }
        Ok(())
    }

    fn div(
        &mut self,
        attr: &Attr,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        let style = self.resolve_div_style(attr);
        if style.display == Some(Display::None) {
            return Ok(());
        }
        let pushed_dir = style.direction;
        if let Some(d) = pushed_dir {
            self.dir_stack.push(d);
        }
        self.start_page_group(style.page.as_ref());
        let res = if let Some(callout) = Callout::from_block(&Block::div(attr.clone(), Vec::new()))
        {
            let prev = self.push_ancestors(attr);
            let res = self.callout(&callout, children, x, w, depth);
            self.pop_ancestors(prev);
            res
        } else if attr.classes.iter().any(|class| class == "columns") {
            let prev = self.push_ancestors(attr);
            let res = self.columns_div(attr, children, x, w, depth);
            self.pop_ancestors(prev);
            res
        } else if style.display == Some(Display::Flex) {
            let prev = self.push_ancestors(attr);
            let res = self.flex_div(attr, &style, children, x, w, depth);
            self.pop_ancestors(prev);
            res
        } else {
            let prev = self.push_ancestors(attr);
            let res = self.styled_div_with(attr, &style, children, x, w, depth, false);
            self.pop_ancestors(prev);
            res.map(|_| ())
        };
        if pushed_dir.is_some() {
            self.dir_stack.pop();
        }
        res
    }

    fn styled_div(
        &mut self,
        attr: &Attr,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        let style = self.resolve_div_style(attr);
        let pushed_dir = style.direction;
        if let Some(d) = pushed_dir {
            self.dir_stack.push(d);
        }
        self.start_page_group(style.page.as_ref());
        let prev = self.push_ancestors(attr);
        let res = self.styled_div_with(attr, &style, children, x, w, depth, false);
        self.pop_ancestors(prev);
        if pushed_dir.is_some() {
            self.dir_stack.pop();
        }
        res.map(|_| ())
    }

    fn push_div_mods(&mut self, attr: &Attr, style: &DivStyle, track_changes: bool) -> usize {
        let mut pushed = 0usize;
        if track_changes {
            if attr.classes.iter().any(|c| c == INSERTION_CLASS) {
                self.mods.push(Mod::Inserted);
                pushed += 1;
            } else if attr.classes.iter().any(|c| c == DELETION_CLASS) {
                self.mods.push(Mod::Deleted);
                pushed += 1;
            }
        }
        if style.text.has_any() {
            self.mods.push(Mod::Style(style.text.clone()));
            pushed += 1;
        }
        pushed
    }

    fn open_div_box(
        &mut self,
        attr: &Attr,
        style: &DivStyle,
        x: f64,
        w: f64,
        min_height_override: Option<f64>,
        pushed: usize,
    ) -> Result<(f64, f64, bool)> {
        let (cx, cw, framed) = if style.has_box() {
            let (pad_y, pad_x) = style.resolved_padding();
            let hpad = pad_x.min((w - MIN_COLUMN_WIDTH.min(w * 0.5)).max(0.0) / 2.0);
            let min_height = min_height_override.unwrap_or_else(|| 2.0 * pad_y + self.body_lh());
            if let Err(err) = self.begin_frame(
                FrameKind::Box {
                    fill: style.fill,
                    border: style.border,
                    pad_y,
                    radius: style.border_radius,
                },
                x,
                w,
                min_height,
            ) {
                self.mods.truncate(self.mods.len().saturating_sub(pushed));
                return Err(err);
            }
            (x + hpad, (w - 2.0 * hpad).max(1.0), true)
        } else {
            (x, w, false)
        };
        let anchor_y = if framed {
            self.frames.last().map_or(self.y, |frame| frame.top)
        } else {
            self.y
        };
        let sx = self.shift_x(x);
        self.anchor_at(&attr.id, sx, anchor_y);
        Ok((cx, cw, framed))
    }

    fn detach_outer_frames(&mut self) -> (FlowPos, Vec<Frame>, usize, f64) {
        let start_pos = self.flow_pos();
        let outer_frames = std::mem::take(&mut self.frames);
        let prev_frame_z = self.frame_z;
        let prev_outer_pad = self.outer_frame_pad;
        let detached_pad: f64 = outer_frames.iter().map(|f| f.kind.padding()).sum();
        self.frame_z += outer_frames.len();
        self.outer_frame_pad = prev_outer_pad + detached_pad;
        (start_pos, outer_frames, prev_frame_z, prev_outer_pad)
    }

    fn restore_outer_frames(
        &mut self,
        outer_frames: Vec<Frame>,
        prev_frame_z: usize,
        prev_outer_pad: f64,
        start_pos: FlowPos,
        furthest: FlowPos,
    ) {
        self.frame_z = prev_frame_z;
        self.outer_frame_pad = prev_outer_pad;
        let restored =
            self.draw_outer_frames_across(outer_frames, prev_outer_pad, start_pos, furthest);
        self.switch_pos(furthest);
        self.frames = restored;
    }

    /// Renders a styled div, optionally returning its outer box `Frame`
    /// undrawn (when `defer_box_frame` is true and the div stayed on its
    /// starting page/column) so a stretched flex row can equalize heights.
    #[expect(
        clippy::too_many_arguments,
        reason = "styled div needs style, geometry, depth and optional deferred frame flag"
    )]
    fn styled_div_with(
        &mut self,
        attr: &Attr,
        style: &DivStyle,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
        defer_box_frame: bool,
    ) -> Result<Option<Frame>> {
        if let Some(mt) = style.margin_top {
            self.gap(mt);
        }
        self.flush_gap();
        let pushed = self.push_div_mods(attr, style, true);
        let start_page = self.page;
        let start_col = self.col;
        let (cx, cw, framed) = self.open_div_box(attr, style, x, w, None, pushed)?;
        if let Some(name) = &style.string_set {
            let text = stringify_blocks(children);
            self.record_string_set(name, self.page_index(), &text);
        }
        let result = self.blocks(children, cx, cw, depth + 1);
        let mut deferred = None;
        if framed {
            self.pending_gap = 0.0;
            if let Some(frame) = self.frames.pop() {
                self.y -= frame.kind.padding();
                if defer_box_frame && self.page == start_page && self.col == start_col {
                    deferred = Some(frame);
                } else {
                    self.draw_frame(frame, frame.top, self.y);
                }
            }
            if !defer_box_frame {
                let gap = style.margin_bottom.unwrap_or_else(|| self.para_gap());
                self.gap(gap);
            }
        } else if let Some(mb) = style.margin_bottom {
            self.gap(mb);
        }
        self.mods.truncate(self.mods.len().saturating_sub(pushed));
        result?;
        Ok(deferred)
    }

    /// Lays out a CSS Flexbox (`display: flex`) Div container.
    fn flex_div(
        &mut self,
        attr: &Attr,
        style: &DivStyle,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        if let Some(mt) = style.margin_top {
            self.gap(mt);
        }
        self.flush_gap();
        let pushed = self.push_div_mods(attr, style, false);
        let (cx, cw, framed) = self.open_div_box(attr, style, x, w, None, pushed)?;

        let col_gap = style.column_gap.unwrap_or(0.0).clamp(0.0, cw * 0.5);
        let row_gap = style.row_gap.unwrap_or(0.0).clamp(0.0, 144.0);
        let direction = style.flex_direction;
        let wrap = style.flex_wrap;
        let justify = style.justify_content;
        let align = style.align_items;

        let result = self.tagged("Div", |layout| match direction {
            FlexDirection::Column => {
                let visible: Vec<&Block> = children
                    .iter()
                    .filter(|child| !layout.is_hidden_block(child))
                    .collect();
                for (idx, child) in visible.iter().enumerate() {
                    layout.ctx.check_deadline()?;
                    if idx > 0 {
                        layout.pending_gap = 0.0;
                        if row_gap > 0.0 {
                            layout.y = (layout.y - row_gap).max(layout.content_bottom());
                        }
                    }
                    let child_style = layout.flex_item_style(child);
                    let item_w = child_style
                        .width
                        .and_then(|b| b.resolve(cw))
                        .or_else(|| child_style.flex_basis.and_then(|b| b.resolve(cw)))
                        .map_or(cw, |bw| bw.clamp(MIN_COLUMN_WIDTH.min(cw), cw));
                    let item_x = match align {
                        AlignItems::Center => cx + (cw - item_w) * 0.5,
                        AlignItems::FlexEnd => cx + (cw - item_w),
                        AlignItems::Stretch | AlignItems::FlexStart => cx,
                    };
                    let (br_before, br_inside, br_after) = layout.block_breaks(child);
                    layout.apply_break_before(br_before)?;
                    if br_inside == Some(BreakInside::Avoid) {
                        let h = layout.measure_block_height(child, item_w, depth + 1)?;
                        layout.ensure_keep_together(h)?;
                    }
                    layout.block(child, item_x, item_w, depth + 1)?;
                    if br_after == Some(BreakAfter::Page)
                        && idx + 1 < visible.len()
                        && !layout.at_physical_page_top()
                    {
                        layout.new_physical_page()?;
                        layout.pending_gap = 0.0;
                    }
                }
                Ok(())
            }
            FlexDirection::Row => {
                let rows = layout.partition_flex_rows(children, cw, col_gap, wrap, depth + 1)?;
                for (row_idx, row_indices) in rows.iter().enumerate() {
                    layout.ctx.check_deadline()?;
                    if row_idx > 0 {
                        layout.pending_gap = row_gap;
                    }
                    layout.flex_row(
                        children,
                        row_indices,
                        cx,
                        cw,
                        col_gap,
                        justify,
                        align,
                        depth + 1,
                    )?;
                }
                Ok(())
            }
        });

        if framed {
            self.end_frame();
        } else {
            let gap = style.margin_bottom.unwrap_or_else(|| self.para_gap());
            self.gap(gap);
        }
        self.mods.truncate(self.mods.len().saturating_sub(pushed));
        result
    }

    fn flex_item_style(&self, block: &Block) -> DivStyle {
        match block {
            Block::Div(b) => self.resolve_div_style(&b.0),
            _ => DivStyle {
                flex_shrink: 1.0,
                ..DivStyle::default()
            },
        }
    }

    /// Estimates the natural (single-line max-content) width of a flex item,
    /// capped at `max_w`.
    fn measure_flex_item_natural_width(
        &mut self,
        block: &'d Block,
        max_w: f64,
        depth: usize,
    ) -> Result<f64> {
        let base_style = self.style(self.s.font_size);
        match block {
            Block::Div(b) => {
                let (attr, children) = &**b;
                let style = self.resolve_div_style(attr);
                let (_, pad_x) = style.resolved_padding();
                let mut widest = 0.0f64;
                for child in children {
                    let pieces = self.measure_flow(slice::from_ref(child), &base_style, depth)?;
                    let lines = wrap(&pieces, f64::INFINITY, &mut self.ts);
                    let w = lines.iter().map(|l| l.width).fold(0.0, f64::max);
                    widest = widest.max(w);
                }
                Ok((widest + 2.0 * pad_x).clamp(MIN_COLUMN_WIDTH.min(max_w), max_w))
            }
            other => {
                let pieces = self.measure_flow(slice::from_ref(other), &base_style, depth)?;
                let lines = wrap(&pieces, f64::INFINITY, &mut self.ts);
                let w = lines.iter().map(|l| l.width).fold(0.0, f64::max);
                Ok(w.clamp(MIN_COLUMN_WIDTH.min(max_w), max_w))
            }
        }
    }

    /// Partitions flex children into rows according to `flex-wrap`, `gap`, and
    /// each item's hypothetical base width.
    fn partition_flex_rows(
        &mut self,
        children: &'d [Block],
        cw: f64,
        col_gap: f64,
        wrap: FlexWrap,
        depth: usize,
    ) -> Result<Vec<Vec<usize>>> {
        if children.is_empty() {
            return Ok(Vec::new());
        }
        if wrap == FlexWrap::Nowrap {
            let visible: Vec<usize> = (0..children.len())
                .filter(|&idx| !self.is_hidden_block(&children[idx]))
                .collect();
            return Ok(if visible.is_empty() {
                Vec::new()
            } else {
                vec![visible]
            });
        }
        let mut rows: Vec<Vec<usize>> = Vec::new();
        let mut current: Vec<usize> = Vec::new();
        let mut used_w = 0.0f64;
        for (idx, child) in children.iter().enumerate() {
            self.ctx.check_deadline()?;
            if self.is_hidden_block(child) {
                continue;
            }
            let style = self.flex_item_style(child);
            let explicit_basis = style
                .flex_basis
                .and_then(|b| b.resolve(cw))
                .or_else(|| style.width.and_then(|w| w.resolve(cw)));
            let hyp_w = match explicit_basis {
                Some(b) if b > 0.0 => b.max(style.min_width.unwrap_or(0.0)).min(cw),
                Some(_) if style.flex_grow > 0.0 => {
                    style.min_width.unwrap_or(MIN_COLUMN_WIDTH).min(cw)
                }
                _ => {
                    let nat = self.measure_flex_item_natural_width(child, cw, depth)?;
                    nat.max(style.min_width.unwrap_or(0.0)).min(cw)
                }
            };
            let needed = if current.is_empty() {
                hyp_w
            } else {
                used_w + col_gap + hyp_w
            };
            if !current.is_empty() && needed > cw + 0.01 {
                rows.push(std::mem::take(&mut current));
                current.push(idx);
                used_w = hyp_w;
            } else {
                current.push(idx);
                used_w = needed;
            }
        }
        if !current.is_empty() {
            rows.push(current);
        }
        Ok(rows)
    }

    /// Resolves final `(x, width)` for each item in a flex row.
    #[expect(
        clippy::too_many_arguments,
        reason = "flex row solver needs container geometry, gap and alignment"
    )]
    fn resolve_flex_row_boxes(
        &mut self,
        children: &'d [Block],
        row_indices: &[usize],
        cx: f64,
        cw: f64,
        col_gap: f64,
        justify: JustifyContent,
        depth: usize,
    ) -> Result<Vec<(f64, f64)>> {
        let k = row_indices.len();
        if k == 0 {
            return Ok(Vec::new());
        }
        let max_gap = if k > 1 {
            ((cw - k as f64 * MIN_COLUMN_WIDTH.min(cw / k as f64)) / (k - 1) as f64).max(0.0)
        } else {
            0.0
        };
        let gap = col_gap.min(max_gap);
        let avail = (cw - gap * (k.saturating_sub(1)) as f64).max(1.0);
        let floor = MIN_COLUMN_WIDTH.min(avail / k as f64);

        let mut bases = Vec::with_capacity(k);
        let mut grows = Vec::with_capacity(k);
        let mut shrinks = Vec::with_capacity(k);
        let mut min_ws = Vec::with_capacity(k);

        for &idx in row_indices {
            let Some(child) = children.get(idx) else {
                continue;
            };
            let style = self.flex_item_style(child);
            let explicit = style
                .flex_basis
                .and_then(|b| b.resolve(cw))
                .or_else(|| style.width.and_then(|w| w.resolve(cw)));
            let grow = if style.flex_grow.is_finite() {
                style.flex_grow.clamp(0.0, MAX_FLEX_FACTOR)
            } else {
                0.0
            };
            let shrink = if style.flex_shrink.is_finite() {
                style.flex_shrink.clamp(0.0, MAX_FLEX_FACTOR)
            } else {
                0.0
            };
            let base = match explicit {
                Some(b) => b,
                None if grow > 0.0 => 0.0,
                None => self.measure_flex_item_natural_width(child, avail, depth)?,
            };
            bases.push(base);
            grows.push(grow);
            shrinks.push(shrink);
            min_ws.push(style.min_width.unwrap_or(floor).min(avail));
        }

        let sum_base: f64 = bases.iter().sum();
        let mut widths = bases.clone();
        if sum_base < avail - 0.01 {
            let total_grow: f64 = grows.iter().sum();
            if total_grow.is_finite() && total_grow > 0.0 {
                let free = avail - sum_base;
                for (width, grow) in widths.iter_mut().zip(grows) {
                    *width += free * (grow / total_grow);
                }
            }
        } else if sum_base > avail + 0.01 {
            let overflow = sum_base - avail;
            let weights = shrinks
                .iter()
                .zip(&bases)
                .map(|(shrink, base)| shrink * base.max(floor));
            let weighted_sum: f64 = weights.clone().sum();
            if weighted_sum.is_finite() && weighted_sum > 0.0 {
                for (width, weight) in widths.iter_mut().zip(weights) {
                    let share = weight / weighted_sum;
                    *width = (*width - overflow * share).max(floor);
                }
            }
            // Final proportional clamp if floor clamping still leaves sum > avail.
            let total_w: f64 = widths.iter().sum();
            if total_w > avail + 0.01 && total_w > 0.0 {
                let scale = avail / total_w;
                for w in &mut widths {
                    *w = (*w * scale).max(1.0);
                }
            }
        }
        for (width, min_width) in widths.iter_mut().zip(min_ws) {
            *width = width.max(min_width.min(avail)).min(avail);
        }
        let total_w: f64 = widths.iter().sum();
        if total_w > avail + 0.01 && total_w > 0.0 {
            let scale = avail / total_w;
            for w in &mut widths {
                *w *= scale;
            }
        }

        let used_items: f64 = widths.iter().sum();
        let remaining = (avail - used_items).max(0.0);
        let (mut cursor_x, step_gap) = match justify {
            JustifyContent::FlexStart => (cx, gap),
            JustifyContent::Center => (cx + remaining * 0.5, gap),
            JustifyContent::FlexEnd => (cx + remaining, gap),
            JustifyContent::SpaceBetween => {
                if k > 1 {
                    (cx, gap + remaining / (k - 1) as f64)
                } else {
                    (cx, gap)
                }
            }
            JustifyContent::SpaceAround => {
                let extra = remaining / k as f64;
                (cx + extra * 0.5, gap + extra)
            }
            JustifyContent::SpaceEvenly => {
                let extra = remaining / (k + 1) as f64;
                (cx + extra, gap + extra)
            }
        };

        let mut boxes = Vec::with_capacity(k);
        for w in widths {
            boxes.push((cursor_x, w));
            cursor_x += w + step_gap;
        }
        Ok(boxes)
    }

    /// Lays out one synchronized row of flex items, respecting
    /// `break-inside: avoid` per row and equalizing card heights when
    /// `align-items: stretch`.
    #[expect(
        clippy::too_many_arguments,
        reason = "flex row rendering takes children, indices, geometry and alignment"
    )]
    fn flex_row(
        &mut self,
        children: &'d [Block],
        row_indices: &[usize],
        cx: f64,
        cw: f64,
        col_gap: f64,
        justify: JustifyContent,
        align: AlignItems,
        depth: usize,
    ) -> Result<()> {
        let boxes =
            self.resolve_flex_row_boxes(children, row_indices, cx, cw, col_gap, justify, depth)?;
        if boxes.is_empty() {
            return Ok(());
        }

        // Measure full row height to keep the row intact (`break-inside: avoid`).
        let mut row_h = self.body_lh();
        for (&idx, &(_, item_w)) in row_indices.iter().zip(&boxes) {
            self.ctx.check_deadline()?;
            if let Some(child) = children.get(idx) {
                let h = self.measure_block_height(child, item_w, depth)?;
                row_h = row_h.max(h);
            }
        }
        self.ensure_keep_together(row_h)?;

        let (start_pos, outer_frames, prev_frame_z, prev_outer_pad) = self.detach_outer_frames();
        let mut furthest = start_pos;

        let stretch = align == AlignItems::Stretch;
        let mut deferred_frames: Vec<(Frame, f64)> = Vec::new();

        for (slot, (&idx, &(item_x, item_w))) in row_indices.iter().zip(&boxes).enumerate() {
            self.ctx.check_deadline()?;
            if slot > 0 {
                self.switch_pos(start_pos);
            }
            let Some(child) = children.get(idx) else {
                continue;
            };
            if self.is_hidden_block(child) {
                continue;
            }
            match child {
                Block::Div(b)
                    if stretch
                        && depth <= self.max_depth
                        && !b.0.classes.iter().any(|c| c == "columns")
                        && Callout::from_block(&Block::div(b.0.clone(), Vec::new())).is_none() =>
                {
                    let (item_attr, item_children) = &**b;
                    let item_style = self.resolve_div_style(item_attr);
                    if item_style.display == Some(Display::None) {
                        continue;
                    }
                    if item_style.display == Some(Display::Flex) {
                        self.tagged("Div", |layout| layout.block(child, item_x, item_w, depth))?;
                    } else {
                        let prev = self.push_ancestors(item_attr);
                        let mut deferred = None;
                        let res = self.tagged("Div", |layout| {
                            deferred = layout.styled_div_with(
                                item_attr,
                                &item_style,
                                item_children,
                                item_x,
                                item_w,
                                depth,
                                true,
                            )?;
                            Ok(())
                        });
                        self.pop_ancestors(prev);
                        res?;
                        if let Some(frame) = deferred {
                            deferred_frames.push((frame, self.y));
                        }
                    }
                }
                _ => {
                    self.tagged("Div", |layout| layout.block(child, item_x, item_w, depth))?;
                }
            }
            let end = self.flow_pos();
            if end.is_after(furthest) {
                furthest = end;
            }
        }

        // Draw any deferred stretched card frames with equalized bottom edge.
        if !deferred_frames.is_empty() {
            let saved_page = self.page;
            let saved_dx = self.col_dx;
            self.switch_page(start_pos.page);
            self.col_dx = start_pos.col_dx;
            let uniform_bottom = if furthest.page == start_pos.page && furthest.col == start_pos.col
            {
                Some(furthest.y)
            } else {
                None
            };
            for (frame, own_bottom) in deferred_frames {
                let target_bottom = uniform_bottom.unwrap_or(own_bottom);
                self.draw_frame(frame, frame.top, target_bottom);
            }
            self.switch_page(saved_page);
            self.col_dx = saved_dx;
        }

        self.restore_outer_frames(
            outer_frames,
            prev_frame_z,
            prev_outer_pad,
            start_pos,
            furthest,
        );
        Ok(())
    }

    /// Pure, side-effect-free measurement of the full vertical height of a
    /// slice of blocks at width `w`.
    fn measure_blocks_height(&mut self, blocks: &'d [Block], w: f64, depth: usize) -> Result<f64> {
        let mut total = 0.0f64;
        let mut pending = 0.0f64;
        for block in blocks {
            self.ctx.check_deadline()?;
            if total > 0.0 {
                total += pending;
            }
            let (h, after_gap) = self.measure_block_height_with_gap(block, w, depth)?;
            total += h;
            pending = after_gap;
        }
        Ok(total)
    }

    /// Pure full-height measurement of one block (excluding trailing margin).
    fn measure_block_height(&mut self, block: &'d Block, w: f64, depth: usize) -> Result<f64> {
        let (h, _) = self.measure_block_height_with_gap(block, w, depth)?;
        Ok(h)
    }

    fn measure_block_height_with_gap(
        &mut self,
        block: &'d Block,
        w: f64,
        depth: usize,
    ) -> Result<(f64, f64)> {
        if self.is_hidden_block(block) {
            return Ok((0.0, 0.0));
        }
        let lh = self.body_lh();
        let para_gap = self.para_gap();
        if depth > self.max_depth {
            return Ok((lh, para_gap));
        }
        match block {
            Block::Para(inlines) | Block::Plain(inlines) => {
                let gap = if matches!(block, Block::Plain(_)) {
                    self.s.font_size * 0.25
                } else {
                    para_gap
                };
                if let Some((attr, _, target)) = single_image(inlines)
                    && let Some(ih) = self.measure_block_image_height(attr, &target.url, w, 0.0)?
                {
                    return Ok((ih, gap));
                }
                let style = self.style(self.s.font_size);
                let mut pieces = Vec::new();
                self.measure_inlines_into(inlines, &style, 0, &mut pieces)?;
                let lines = self.wrap_prose(&pieces, w, self.s.font_size, self.s.text_align);
                let h: f64 = lines
                    .iter()
                    .map(|line| {
                        let (a, b) = line.line_vertical_extra(self.s.font_size, lh, &self.ts);
                        lh + a.max(0.0) + b.max(0.0)
                    })
                    .sum();
                Ok((h, gap))
            }
            Block::LineBlock(lines) => Ok((lines.len() as f64 * lh, para_gap)),
            Block::Header(b) => {
                let (level, _, inlines) = &**b;
                let (idx, heading_lh, line_count) =
                    self.measure_heading_lines(*level, inlines, w)?;
                Ok((
                    line_count as f64 * heading_lh,
                    self.s.headings.get(idx).map_or(0.0, |h| h.after),
                ))
            }
            Block::CodeBlock(b) => {
                let (attr, text) = &**b;
                let size = self.s.font_size * 0.86;
                let code_lh = size * 1.38;
                let pad = FrameKind::Code {
                    fill: CODE_FILL,
                    border: CODE_BORDER,
                }
                .padding();
                let inset = (pad + 2.0).min((w - 1.0).max(0.0) / 2.0);
                let mut inner_w = (w - 2.0 * inset).max(1.0);
                if has_number_lines(attr) {
                    let line_count = text.split('\n').count().max(1);
                    let digits = code_line_number_digits(code_start_from(attr), line_count);
                    let char_width = self.ts.fonts.measure(" ", Font::MONO) * size;
                    let raw_gutter = (digits as f64 + 1.5) * char_width;
                    if raw_gutter < inner_w * 0.4 {
                        inner_w = (inner_w - raw_gutter).max(1.0);
                    }
                }
                let mut style = self.style(size);
                style.mono = true;
                let id = self.ts.intern(&style)?;
                let mut total_lines = 0usize;
                for raw_line in text.split('\n') {
                    let expanded = raw_line.replace('\t', "    ");
                    let pieces = vec![Piece::Text(expanded, id)];
                    let wrapped = wrap(&pieces, inner_w, &mut self.ts);
                    total_lines += wrapped.len().max(1);
                }
                Ok((2.0 * pad + total_lines.max(1) as f64 * code_lh, para_gap))
            }
            Block::BlockQuote(children) => {
                let pad = FrameKind::Quote.padding();
                let (_, cw) = indent(0.0, w, 14.0);
                let inner_h = self.measure_blocks_height(children, cw, depth + 1)?;
                Ok((2.0 * pad + inner_h, para_gap))
            }
            Block::BulletList(items) => {
                let h = self.measure_list_height(items, w, 22.0, depth)?;
                Ok((h, para_gap))
            }
            Block::OrderedList(b) => {
                let (_, items) = &**b;
                let h = self.measure_list_height(items, w, 26.0, depth)?;
                Ok((h, para_gap))
            }
            Block::DefinitionList(items) => {
                let (_, cw) = indent(0.0, w, 18.0);
                let mut h = 0.0f64;
                let mut term_style = self.style(self.s.font_size);
                term_style.bold = true;
                for (term, defs) in items {
                    let term_lines = self.measure_inlines_lines(term, &term_style, w, 0)?;
                    h += term_lines.max(1) as f64 * lh + self.s.font_size * 0.2;
                    for def in defs {
                        h += self.measure_blocks_height(def, cw, depth + 1)?;
                    }
                    h += para_gap;
                }
                Ok((h, para_gap))
            }
            Block::HorizontalRule => Ok((self.s.font_size, para_gap)),
            Block::Figure(b) => {
                let (_, caption, children) = &**b;
                let mut h = self.measure_blocks_height(children, w, depth + 1)?;
                if !caption.long.is_empty() {
                    h += self.measure_blocks_height(&caption.long, w, depth + 1)?;
                }
                Ok((h, para_gap))
            }
            Block::Table(table) => {
                let mut h = 0.0f64;
                if !table.caption.long.is_empty() {
                    h += self.measure_blocks_height(&table.caption.long, w, depth + 1)?;
                }
                h += self.measure_table_total_height(table, w, depth)?;
                Ok((h, para_gap))
            }
            Block::Div(b) => {
                let (attr, children) = &**b;
                if Callout::from_block(&Block::div(attr.clone(), Vec::new())).is_some() {
                    let pad = FrameKind::Callout {
                        accent: TEXT,
                        fill: TEXT,
                    }
                    .padding();
                    let cw = if w - 20.0 >= MIN_WIDTH { w - 20.0 } else { w };
                    let inner_h = self.measure_blocks_height(children, cw, depth + 1)?;
                    return Ok((2.0 * pad + lh + self.s.font_size * 0.3 + inner_h, para_gap));
                }
                let style = self.resolve_div_style(attr);
                let pushed = if style.text.has_any() {
                    self.mods.push(Mod::Style(style.text.clone()));
                    1
                } else {
                    0
                };
                let prev = self.push_ancestors(attr);
                let measured = (|| -> Result<(f64, f64)> {
                    let (pad_y, cw) = if style.has_box() {
                        let (pad_y, pad_x) = style.resolved_padding();
                        let hpad = pad_x.min((w - MIN_COLUMN_WIDTH.min(w * 0.5)).max(0.0) / 2.0);
                        (pad_y, (w - 2.0 * hpad).max(1.0))
                    } else {
                        (0.0, w)
                    };
                    let inner_h = if style.display == Some(Display::Flex) {
                        let col_gap = style.column_gap.unwrap_or(0.0).clamp(0.0, cw * 0.5);
                        let row_gap = style.row_gap.unwrap_or(0.0).clamp(0.0, 144.0);
                        match style.flex_direction {
                            FlexDirection::Column => {
                                let mut ch = 0.0f64;
                                let mut visible_idx = 0usize;
                                for child in children {
                                    if self.is_hidden_block(child) {
                                        continue;
                                    }
                                    if visible_idx > 0 {
                                        ch += row_gap;
                                    }
                                    visible_idx += 1;
                                    let cs = self.flex_item_style(child);
                                    let iw = cs
                                        .width
                                        .and_then(|b| b.resolve(cw))
                                        .or_else(|| cs.flex_basis.and_then(|b| b.resolve(cw)))
                                        .map_or(cw, |bw| bw.clamp(MIN_COLUMN_WIDTH.min(cw), cw));
                                    ch += self.measure_block_height(child, iw, depth + 1)?;
                                }
                                ch
                            }
                            FlexDirection::Row => {
                                let rows = self.partition_flex_rows(
                                    children,
                                    cw,
                                    col_gap,
                                    style.flex_wrap,
                                    depth + 1,
                                )?;
                                let mut ch = 0.0f64;
                                for (r_idx, row_indices) in rows.iter().enumerate() {
                                    if r_idx > 0 {
                                        ch += row_gap;
                                    }
                                    let boxes = self.resolve_flex_row_boxes(
                                        children,
                                        row_indices,
                                        0.0,
                                        cw,
                                        col_gap,
                                        style.justify_content,
                                        depth + 1,
                                    )?;
                                    let mut rh = 0.0f64;
                                    for (&ci, &(_, iw)) in row_indices.iter().zip(&boxes) {
                                        if let Some(child) = children.get(ci) {
                                            rh = rh.max(self.measure_block_height(
                                                child,
                                                iw,
                                                depth + 1,
                                            )?);
                                        }
                                    }
                                    ch += rh;
                                }
                                ch
                            }
                        }
                    } else {
                        self.measure_blocks_height(children, cw, depth + 1)?
                    };
                    let mt = style.margin_top.unwrap_or(0.0);
                    let gap = style.margin_bottom.unwrap_or(para_gap);
                    Ok((mt + 2.0 * pad_y + inner_h, gap))
                })();
                self.pop_ancestors(prev);
                self.mods.truncate(self.mods.len().saturating_sub(pushed));
                measured
            }
            Block::RawBlock(_) => {
                let (h, _) = self.block_initial_fit_height(block, w, 0.0, depth)?;
                Ok((h, para_gap))
            }
        }
    }

    fn measure_heading_lines(
        &mut self,
        level: i64,
        inlines: &'d [Inline],
        w: f64,
    ) -> Result<(usize, f64, usize)> {
        let idx = usize::try_from(level.clamp(1, 6)).unwrap_or(1) - 1;
        let heading = self.s.headings[idx].clone();
        let heading_lh = heading.size * heading.line_height;
        let mut style = self.style(heading.size);
        style.bold = true;
        style.color = heading.color;
        if let Some(family) = &heading.family {
            style.mono = family.mono;
            style.family = self.ts.fonts_mut().resolve_family(&family.names);
        }
        let mut pieces = Vec::new();
        self.measure_inlines_into(inlines, &style, 0, &mut pieces)?;
        let line_count =
            wrap_with_soft_hyphens(&pieces, w, self.s.hyphens != Hyphens::None, &mut self.ts)
                .len()
                .max(1);
        Ok((idx, heading_lh, line_count))
    }

    fn measure_list_height(
        &mut self,
        items: &'d [Vec<Block>],
        w: f64,
        gutter: f64,
        depth: usize,
    ) -> Result<f64> {
        let cw = (w - gutter).max(MIN_LIST_BODY_WIDTH.min(w));
        let mut h = 0.0f64;
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                h += self.s.font_size * 0.25;
            }
            h += self.measure_blocks_height(item, cw, depth + 1)?;
        }
        Ok(h)
    }

    /// Measures a table's total height (`first_row_extra_pad == None`) or
    /// first unbreakable row height (`first_row_extra_pad == Some(extra_pad)`).
    fn measure_table_height(
        &mut self,
        table: &'d Table,
        w: f64,
        first_row_extra_pad: Option<f64>,
        depth: usize,
    ) -> Result<f64> {
        let base_size = self.s.font_size * 0.9;
        let base_pad = 4.0;
        let sections = collect_table_sections(table);
        if sections.is_empty() {
            return Ok(0.0);
        }
        let mut built =
            self.build_table_flows(table, &sections, base_size, base_pad, depth, true)?;
        if built.columns == 0 || built.flows.is_empty() {
            return Ok(0.0);
        }
        let (eff_size, eff_pad) =
            select_table_density(built.columns, &built.minimum, w, base_size, base_pad);
        if (eff_size - base_size).abs() > 0.05 {
            built = self.build_table_flows(table, &sections, eff_size, eff_pad, depth, true)?;
        }
        let table_lh = eff_size * 1.35;
        let widths = column_widths(table, &built.natural, &built.minimum, w, 2.0 * eff_pad);
        if let Some(extra_pad) = first_row_extra_pad {
            let total = built
                .flows
                .first()
                .map(|(_, cells, _)| {
                    cells
                        .iter()
                        .map(|cell| {
                            let width: f64 = widths
                                .get(cell.col..cell.col + cell.col_span)
                                .unwrap_or(&[])
                                .iter()
                                .sum();
                            let cell_dir =
                                paragraph_base_direction(&cell.pieces, self.effective_dir());
                            self.wrap_table_cell(
                                &cell.pieces,
                                (width - 2.0 * eff_pad).max(1.0),
                                eff_size,
                                cell.align,
                                cell_dir,
                            )
                            .len()
                        })
                        .max()
                        .unwrap_or(0)
                })
                .unwrap_or(0)
                .max(1);
            let page_lines = ((self.top()
                - self.bottom()
                - 2.0 * (self.reserved_bottom_pad() + extra_pad)
                - 2.0 * eff_pad)
                / table_lh)
                .floor();
            return Ok(if (total as f64) <= page_lines {
                total as f64 * table_lh + 2.0 * eff_pad
            } else {
                table_lh + 2.0 * eff_pad
            });
        }
        let mut total = 0.0f64;
        for (_, cells, _) in &built.flows {
            let mut max_lines = 1usize;
            for cell in cells {
                let cw: f64 = widths
                    .get(cell.col..cell.col + cell.col_span)
                    .unwrap_or(&[])
                    .iter()
                    .sum();
                let cell_dir = paragraph_base_direction(&cell.pieces, self.effective_dir());
                let lines = self
                    .wrap_table_cell(
                        &cell.pieces,
                        (cw - 2.0 * eff_pad).max(1.0),
                        eff_size,
                        cell.align,
                        cell_dir,
                    )
                    .len();
                max_lines = max_lines.max(lines);
            }
            total += max_lines as f64 * table_lh + 2.0 * eff_pad;
        }
        Ok(total)
    }

    fn measure_table_total_height(
        &mut self,
        table: &'d Table,
        w: f64,
        depth: usize,
    ) -> Result<f64> {
        self.measure_table_height(table, w, None, depth)
    }

    /// Lays out a Pandoc `.columns` fenced div. Contiguous runs of two or
    /// more `.column` child divs lay out side by side with synchronized
    /// tops and advance below the tallest column; single `.column` children,
    /// non-`.column` blocks, and narrow widths fall back cleanly to vertical
    /// stacking.
    fn columns_div(
        &mut self,
        attr: &Attr,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        self.flush_gap();
        let gap = column_gap(attr);
        let style = self.resolve_div_style(attr);
        let pushed = self.push_div_mods(attr, &style, true);
        let (pad_y, cw_est, has_box) = if style.has_box() {
            let (pad_y, pad_x) = style.resolved_padding();
            let hpad = pad_x.min((w - MIN_COLUMN_WIDTH.min(w * 0.5)).max(0.0) / 2.0);
            (pad_y, (w - 2.0 * hpad).max(1.0), true)
        } else {
            (0.0, w, false)
        };
        let (initial_h, force_break) =
            match self.columns_first_unit_fit_height(children, gap, cw_est, pad_y, depth + 1) {
                Ok(fit) => fit,
                Err(err) => {
                    self.mods.truncate(self.mods.len().saturating_sub(pushed));
                    return Err(err);
                }
            };
        if force_break && !self.at_top() {
            if let Err(err) = self.new_page() {
                self.mods.truncate(self.mods.len().saturating_sub(pushed));
                return Err(err);
            }
            self.pending_gap = 0.0;
        }
        let min_override = if has_box {
            Some((2.0 * pad_y + initial_h).max(2.0 * pad_y + self.body_lh()) + 0.05)
        } else {
            if initial_h > 0.0
                && let Err(err) = self.ensure(initial_h + 0.05)
            {
                self.mods.truncate(self.mods.len().saturating_sub(pushed));
                return Err(err);
            }
            None
        };
        let (cx, cw, framed) = self.open_div_box(attr, &style, x, w, min_override, pushed)?;
        let result = self.tagged("Div", |layout| {
            let mut index = 0;
            while index < children.len() {
                layout.ctx.check_deadline()?;
                let mut end = index;
                while children.get(end).is_some_and(is_column_div) {
                    if (end - index).is_multiple_of(256) {
                        layout.ctx.check_deadline()?;
                    }
                    end += 1;
                }
                if end - index >= 2 {
                    let cols: Vec<(&Attr, &'d [Block])> = children
                        .get(index..end)
                        .unwrap_or(&[])
                        .iter()
                        .filter_map(|block| match block {
                            Block::Div(b) => Some((&b.0, b.1.as_slice())),
                            _ => None,
                        })
                        .collect();
                    layout.columns_row(&cols, gap, cx, cw, depth + 1)?;
                    index = end;
                } else {
                    if let Some(child) = children.get(index) {
                        layout.block(child, cx, cw, depth + 1)?;
                    }
                    index += 1;
                }
            }
            Ok(())
        });
        if framed {
            self.end_frame();
        }
        self.mods.truncate(self.mods.len().saturating_sub(pushed));
        result
    }

    /// Lays out one synchronized row of two or more `.column` divs.
    fn columns_row(
        &mut self,
        cols: &[(&Attr, &'d [Block])],
        gap: f64,
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        let count = cols.len();
        if count < 2 || w < count as f64 * MIN_COLUMN_WIDTH {
            for &(col_attr, col_children) in cols {
                self.ctx.check_deadline()?;
                self.tagged("Div", |layout| {
                    layout.column_item(col_attr, col_children, x, w, depth)
                })?;
            }
            return Ok(());
        }
        let max_gap = ((w - count as f64 * MIN_COLUMN_WIDTH) / (count - 1) as f64).max(0.0);
        let gap = gap.min(max_gap);
        let available = w - gap * (count - 1) as f64;
        let specs: Vec<Option<f64>> = cols
            .iter()
            .map(|(col_attr, _)| column_width_spec(col_attr, available))
            .collect();
        let widths = resolve_column_widths(&specs, available, MIN_COLUMN_WIDTH);

        self.flush_gap();
        let lh = self.body_lh();
        let mut min_height = lh;
        let mut force_break = false;
        for (&(col_attr, col_children), &col_w) in cols.iter().zip(&widths) {
            self.ctx.check_deadline()?;
            let (col_h, col_break) =
                self.column_initial_fit_height(col_attr, col_children, col_w, 0.0, depth)?;
            min_height = min_height.max(col_h);
            force_break |= col_break;
        }
        if force_break && !self.at_top() {
            self.new_page()?;
            self.pending_gap = 0.0;
        } else {
            self.ensure(min_height + 0.05)?;
        }

        let (start_pos, outer_frames, prev_frame_z, prev_outer_pad) = self.detach_outer_frames();
        let mut furthest = start_pos;

        let mut col_x = x;
        for (idx, (&(col_attr, col_children), &col_w)) in cols.iter().zip(&widths).enumerate() {
            self.ctx.check_deadline()?;
            if idx > 0 {
                self.switch_pos(start_pos);
            }
            self.tagged("Div", |layout| {
                layout.column_item(col_attr, col_children, col_x, col_w, depth)
            })?;
            let end = self.flow_pos();
            if end.is_after(furthest) {
                furthest = end;
            }
            col_x += col_w + gap;
        }

        self.restore_outer_frames(
            outer_frames,
            prev_frame_z,
            prev_outer_pad,
            start_pos,
            furthest,
        );
        if furthest.is_after(start_pos) {
            let after_gap = self.para_gap();
            self.gap(after_gap);
        }
        Ok(())
    }

    /// Computes the initial fit height of the first visible child or
    /// synchronized `.column` row inside a `.columns` wrapper before recording
    /// its anchor, skipping leading zero-height blocks such as HTML comments.
    fn columns_first_unit_fit_height(
        &mut self,
        children: &'d [Block],
        gap: f64,
        cw: f64,
        extra_pad: f64,
        depth: usize,
    ) -> Result<(f64, bool)> {
        let mut index = 0;
        while let Some(cur) = children.get(index) {
            if is_column_div(cur) {
                let mut end = index;
                while children.get(end).is_some_and(is_column_div) {
                    end += 1;
                }
                if end - index >= 2 && cw >= (end - index) as f64 * MIN_COLUMN_WIDTH {
                    let count = end - index;
                    let max_gap =
                        ((cw - count as f64 * MIN_COLUMN_WIDTH) / (count - 1) as f64).max(0.0);
                    let gap = gap.min(max_gap);
                    let available = cw - gap * (count - 1) as f64;
                    let cols: Vec<(&Attr, &'d [Block])> = children
                        .get(index..end)
                        .unwrap_or(&[])
                        .iter()
                        .filter_map(|blk| match blk {
                            Block::Div(d) => Some((&d.0, d.1.as_slice())),
                            _ => None,
                        })
                        .collect();
                    let specs: Vec<Option<f64>> = cols
                        .iter()
                        .map(|(a, _)| column_width_spec(a, available))
                        .collect();
                    let widths = resolve_column_widths(&specs, available, MIN_COLUMN_WIDTH);
                    let mut max_h = self.body_lh();
                    let mut fb = false;
                    for (&(a, c), &col_w) in cols.iter().zip(&widths) {
                        let (h, b) =
                            self.column_initial_fit_height(a, c, col_w, extra_pad, depth)?;
                        max_h = max_h.max(h);
                        fb |= b;
                    }
                    return Ok((max_h, fb));
                }
            }
            let (h, fb) = self.block_initial_fit_height(cur, cw, extra_pad, depth)?;
            if h > 0.0 || fb {
                return Ok((h, fb));
            }
            index += 1;
        }
        Ok((0.0, false))
    }

    /// Computes the side-effect-free initial fit height of a task list item's
    /// first paragraph or single-image body at width `cw`.
    fn task_first_fit_height(
        &mut self,
        rest_str: &str,
        rest_inlines: &'d [Inline],
        style: &RunStyle,
        id: StyleId,
        cw: f64,
        extra_pad: f64,
    ) -> Result<f64> {
        let lh = self.body_lh();
        if rest_str.is_empty()
            && let Some((attr, _, target)) = single_image(rest_inlines)
            && let Some(ih) = self.measure_block_image_height(attr, &target.url, cw, extra_pad)?
        {
            return Ok(ih);
        }
        let lines = if rest_str.is_empty() {
            self.measure_inlines_lines(rest_inlines, style, cw, 0)?
        } else {
            let mut pieces = Vec::new();
            push_words(&mut pieces, rest_str, id, style.caps);
            self.measure_inlines_into(rest_inlines, style, 0, &mut pieces)?;
            self.wrap_prose(&pieces, cw, self.s.font_size, self.s.text_align)
                .len()
        };
        Ok(if lines >= 2 { 2.0 * lh } else { lh })
    }

    /// Pure equivalent of `flow` for measuring table cells without mutating
    /// links, notes, formulas, anchors, or structure tags.
    fn measure_flow(
        &mut self,
        blocks: &'d [Block],
        style: &RunStyle,
        depth: usize,
    ) -> Result<Vec<Piece>> {
        let mut out = Vec::new();
        self.flow_into(blocks, style, depth, &mut out, true)?;
        Ok(out)
    }

    /// Side-effect-free height of a table's first unbreakable row unit at width
    /// `w`, matching `table_row`'s whole-row page-break rule.
    fn measure_table_first_row_height(
        &mut self,
        table: &'d Table,
        w: f64,
        extra_pad: f64,
        depth: usize,
    ) -> Result<f64> {
        self.measure_table_height(table, w, Some(extra_pad), depth)
    }

    /// Computes the minimum initial vertical height required by a `.column`
    /// item's first unbreakable unit (without mutating links, notes, formulas,
    /// or structure tags), plus whether it requires a fresh page.
    fn column_initial_fit_height(
        &mut self,
        attr: &Attr,
        children: &'d [Block],
        w: f64,
        extra_pad: f64,
        depth: usize,
    ) -> Result<(f64, bool)> {
        let lh = self.body_lh();
        if Callout::from_block(&Block::div(attr.clone(), Vec::new())).is_some() {
            let pad = FrameKind::Callout {
                accent: TEXT,
                fill: TEXT,
            }
            .padding();
            return Ok((2.0 * pad + 2.0 * lh, false));
        }
        let style = self.resolve_div_style(attr);
        let pushed = if style.text.has_any() {
            self.mods.push(Mod::Style(style.text.clone()));
            1
        } else {
            0
        };
        let result = (|| -> Result<(f64, bool)> {
            let (pad_y, cw, box_min) = if style.has_box() {
                let (pad_y, pad_x) = style.resolved_padding();
                let hpad = pad_x.min((w - MIN_COLUMN_WIDTH.min(w * 0.5)).max(0.0) / 2.0);
                (pad_y, (w - 2.0 * hpad).max(1.0), 2.0 * pad_y + lh)
            } else {
                (0.0, w, 0.0)
            };
            let mut child_h = 0.0;
            let mut force_break = false;
            for child in children {
                let (h, fb) =
                    self.block_initial_fit_height(child, cw, extra_pad + pad_y, depth + 1)?;
                if h > 0.0 || fb {
                    child_h = h;
                    force_break = fb;
                    break;
                }
            }
            Ok(((2.0 * pad_y + child_h).max(box_min), force_break))
        })();
        self.mods.truncate(self.mods.len().saturating_sub(pushed));
        result
    }

    /// Side-effect-free estimate of the initial unbreakable fit height of
    /// `block` at width `w` when `extra_pad` of vertical frame padding will be
    /// opened around it.
    fn block_initial_fit_height(
        &mut self,
        block: &'d Block,
        w: f64,
        extra_pad: f64,
        depth: usize,
    ) -> Result<(f64, bool)> {
        let lh = self.body_lh();
        if depth > self.max_depth {
            return Ok((lh, false));
        }
        match block {
            Block::Header(b) => {
                let (level, _, inlines) = &**b;
                let (idx, heading_lh, line_count) =
                    self.measure_heading_lines(*level, inlines, w)?;
                let force_break = idx < self.s.heading_break;
                let keep = line_count as f64 * heading_lh + 2.5 * lh;
                let before = if self.at_top() && extra_pad == 0.0 {
                    0.0
                } else {
                    self.s.headings.get(idx).map_or(0.0, |h| h.before)
                };
                Ok((before + keep, force_break))
            }
            Block::Para(inlines) | Block::Plain(inlines) => {
                if let Some((attr, _, target)) = single_image(inlines)
                    && let Some(ih) =
                        self.measure_block_image_height(attr, &target.url, w, extra_pad)?
                {
                    return Ok((ih, false));
                }
                // Check for a leading block-sized inline image before any text.
                if let Some(Inline::Image(b)) = inlines
                    .iter()
                    .find(|i| !matches!(i, Inline::Space | Inline::SoftBreak))
                {
                    let (attr, _, target) = &**b;
                    if let Some(ih) =
                        self.measure_block_image_height(attr, &target.url, w, extra_pad)?
                        && ih > self.s.font_size * 1.15
                    {
                        return Ok((ih, false));
                    }
                }
                let style = self.style(self.s.font_size);
                let lines = self.measure_inlines_lines(inlines, &style, w, 0)?;
                Ok((if lines >= 2 { 2.0 * lh } else { lh }, false))
            }
            Block::Figure(b) => {
                let (_, _, children) = &**b;
                match children.first() {
                    Some(first) => self.block_initial_fit_height(first, w, extra_pad, depth + 1),
                    None => Ok((0.0, false)),
                }
            }
            Block::CodeBlock(_) => {
                let size = self.s.font_size * 0.86;
                let code_lh = size * 1.38;
                let pad = FrameKind::Code {
                    fill: CODE_FILL,
                    border: CODE_BORDER,
                }
                .padding();
                Ok((2.0 * pad + code_lh, false))
            }
            Block::BlockQuote(children) => {
                let pad = FrameKind::Quote.padding();
                let (_, cw) = indent(0.0, w, 14.0);
                let (child_h, fb) = match children.first() {
                    Some(first) => {
                        self.block_initial_fit_height(first, cw, extra_pad + pad, depth + 1)?
                    }
                    None => (0.0, false),
                };
                Ok(((2.0 * pad + child_h).max(2.0 * lh), fb))
            }
            Block::BulletList(items) => {
                let Some(first_item) = items.first() else {
                    return Ok((0.0, false));
                };
                let style = self.style(self.s.font_size);
                let id = self.ts.intern(&style)?;
                let marker_size = self.ts.style(id).font_size();
                let bullet = if self.list_depth.is_multiple_of(2) {
                    "\u{2022}"
                } else {
                    "\u{2013}"
                };
                let bullet_w = self.ts.measure(bullet, id);
                let cb_w = Checkbox::advance(marker_size);
                let widest = items
                    .iter()
                    .map(|item| {
                        if split_task_item(item).is_some() {
                            cb_w
                        } else {
                            bullet_w
                        }
                    })
                    .fold(0.0, f64::max);
                let gutter = (widest + 8.0).max(18.0);
                let stacked = w - gutter < MIN_LIST_BODY_WIDTH;
                let cw = if stacked { w } else { w - gutter };
                let (body_h, fb) =
                    if let Some((_, rest_str, rest_inlines, _)) = split_task_item(first_item) {
                        if !rest_str.is_empty() || !rest_inlines.is_empty() {
                            (
                                self.task_first_fit_height(
                                    rest_str,
                                    rest_inlines,
                                    &style,
                                    id,
                                    cw,
                                    extra_pad,
                                )?,
                                false,
                            )
                        } else {
                            match first_item.get(1) {
                                Some(first) => {
                                    self.block_initial_fit_height(first, cw, extra_pad, depth + 1)?
                                }
                                None => (0.0, false),
                            }
                        }
                    } else {
                        match first_item.first() {
                            Some(first) => {
                                self.block_initial_fit_height(first, cw, extra_pad, depth + 1)?
                            }
                            None => (if stacked { 0.0 } else { lh }, false),
                        }
                    };
                if stacked {
                    Ok((lh + body_h, fb))
                } else {
                    Ok((body_h, fb))
                }
            }
            Block::OrderedList(b) => {
                let (attributes, items) = &**b;
                let Some(first_item) = items.first() else {
                    return Ok((0.0, false));
                };
                let style = self.style(self.s.font_size);
                let id = self.ts.intern(&style)?;
                let widest = ordered_markers(attributes, items.len())
                    .iter()
                    .map(|text| self.ts.measure(text, id))
                    .fold(0.0, f64::max);
                let gutter = (widest + 8.0).max(18.0);
                let stacked = w - gutter < MIN_LIST_BODY_WIDTH;
                let cw = if stacked { w } else { w - gutter };
                let (body_h, fb) = match first_item.first() {
                    Some(first) => {
                        self.block_initial_fit_height(first, cw, extra_pad, depth + 1)?
                    }
                    None => (if stacked { 0.0 } else { lh }, false),
                };
                if stacked {
                    Ok((lh + body_h, fb))
                } else {
                    Ok((body_h, fb))
                }
            }
            Block::DefinitionList(items) => {
                let Some((term, _)) = items.first() else {
                    return Ok((0.0, false));
                };
                let mut style = self.style(self.s.font_size);
                style.bold = true;
                let lines = self.measure_inlines_lines(term, &style, w, 0)?;
                Ok((if lines >= 2 { 2.0 * lh } else { lh }, false))
            }
            Block::HorizontalRule => Ok((self.s.font_size, false)),
            Block::Table(table) => {
                if !table.caption.long.is_empty() {
                    return match table.caption.long.first() {
                        Some(first) => {
                            self.block_initial_fit_height(first, w, extra_pad, depth + 1)
                        }
                        None => Ok((lh, false)),
                    };
                }
                Ok((
                    self.measure_table_first_row_height(table, w, extra_pad, depth)?,
                    false,
                ))
            }
            Block::Div(b) => {
                let (attr, children) = &**b;
                if attr.classes.iter().any(|c| c == "columns") {
                    let style = self.resolve_div_style(attr);
                    let (pad_y, cw, box_min) = if style.has_box() {
                        let (pad_y, pad_x) = style.resolved_padding();
                        let hpad = pad_x.min((w - MIN_COLUMN_WIDTH.min(w * 0.5)).max(0.0) / 2.0);
                        (pad_y, (w - 2.0 * hpad).max(1.0), 2.0 * pad_y + lh)
                    } else {
                        (0.0, w, 0.0)
                    };
                    let (child_h, fb) = self.columns_first_unit_fit_height(
                        children,
                        column_gap(attr),
                        cw,
                        extra_pad + pad_y,
                        depth + 1,
                    )?;
                    return Ok(((2.0 * pad_y + child_h).max(box_min), fb));
                }
                self.column_initial_fit_height(attr, children, w, extra_pad, depth)
            }
            Block::LineBlock(lines) => Ok((if lines.len() >= 2 { 2.0 * lh } else { lh }, false)),
            Block::RawBlock(b) => {
                let (format, text) = &**b;
                if !latex_boundary::is_latex(&format.0) {
                    return Ok((0.0, false));
                }
                let items = latex_boundary::parse(text, self.s.font_size);
                let unsupported = items.iter().any(|item| match item {
                    Tex::Env { .. } | Tex::Unknown(_) => true,
                    Tex::Package { name, .. } => !latex_boundary::is_supported_package(name),
                    _ => false,
                });
                if unsupported && self.s.fallback == PdfFallbackMode::Fragment {
                    return Ok((lh, false));
                }
                let mut pieces = Vec::new();
                let base = self.style(self.s.font_size);
                for item in items {
                    match item {
                        Tex::Run(run) => {
                            let mut style = base.clone();
                            style.bold = run.bold;
                            style.italic = run.italic;
                            style.mono = run.mono;
                            style.family = None;
                            self.words(&mut pieces, &run.text, &style)?;
                        }
                        Tex::Break => pieces.push(Piece::Break),
                        Tex::PageBreak => {
                            if has_visible_piece(&pieces) {
                                let lines = self
                                    .wrap_prose(&pieces, w, self.s.font_size, Align::Left)
                                    .len();
                                return Ok((if lines >= 2 { 2.0 * lh } else { lh }, false));
                            }
                            return Ok((0.0, true));
                        }
                        Tex::VSpace(pts) => {
                            if has_visible_piece(&pieces) {
                                let lines = self
                                    .wrap_prose(&pieces, w, self.s.font_size, Align::Left)
                                    .len();
                                return Ok((if lines >= 2 { 2.0 * lh } else { lh }, false));
                            }
                            if pts > 0.0 {
                                return Ok((pts, false));
                            }
                        }
                        Tex::Package { .. }
                        | Tex::Define { .. }
                        | Tex::Env { .. }
                        | Tex::Unknown(_) => {}
                    }
                }
                if !has_visible_piece(&pieces) {
                    Ok((0.0, false))
                } else {
                    let lines = self
                        .wrap_prose(&pieces, w, self.s.font_size, Align::Left)
                        .len();
                    Ok((if lines >= 2 { 2.0 * lh } else { lh }, false))
                }
            }
        }
    }

    fn measure_block_image_height(
        &mut self,
        attr: &Attr,
        url: &str,
        w: f64,
        extra_pad: f64,
    ) -> Result<Option<f64>> {
        if self.is_hidden_attr("img", attr) {
            return Ok(None);
        }
        let Some(index) = self.images.load(self.ctx, url)? else {
            return Ok(None);
        };
        let (_, content_w) = self.content_box();
        let content_h = self.top() - self.bottom();
        let natural = self.images.get(index).natural;
        let (req_w, req_h) = requested_size(attr, natural, (content_w, content_h));
        let frame_pad = (self.total_frame_pad() + extra_pad).min(self.max_frame_pad());
        let page_room = (self.top() - self.bottom() - 2.0 * frame_pad).max(1.0);
        let (_, ih) = fit((req_w, req_h), w, page_room);
        Ok(Some(ih))
    }

    fn measure_inlines_lines(
        &mut self,
        inlines: &'d [Inline],
        style: &RunStyle,
        w: f64,
        depth: usize,
    ) -> Result<usize> {
        let mut pieces = Vec::new();
        self.measure_inlines_into(inlines, style, depth, &mut pieces)?;
        Ok(self
            .wrap_prose(&pieces, w, style.size, self.s.text_align)
            .len())
    }

    fn measure_inlines_into(
        &mut self,
        inlines: &'d [Inline],
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
    ) -> Result<()> {
        self.inline_pieces(inlines, style, depth, out, true)
    }

    fn column_item(
        &mut self,
        attr: &Attr,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        if let Some(callout) = Callout::from_block(&Block::div(attr.clone(), Vec::new())) {
            return self.callout_body(&callout, children, x, w, depth);
        }
        self.styled_div(attr, children, x, w, depth)
    }

    /// Draws detached enclosing frames once on every page or newspaper column
    /// spanned between `start_pos` and `furthest`, and returns them ready to
    /// resume on `furthest` with each frame positioned inside its enclosing
    /// frames' top padding.
    fn draw_outer_frames_across(
        &mut self,
        mut outer_frames: Vec<Frame>,
        prev_outer_pad: f64,
        start_pos: FlowPos,
        furthest: FlowPos,
    ) -> Vec<Frame> {
        if outer_frames.is_empty()
            || (furthest.page, furthest.col) <= (start_pos.page, start_pos.col)
        {
            return outer_frames;
        }
        let max_pad = self.max_frame_pad();
        let mut prefix_pads = Vec::with_capacity(outer_frames.len());
        let mut pad_acc = prev_outer_pad;
        for frame in &outer_frames {
            prefix_pads.push(pad_acc.min(max_pad));
            pad_acc += frame.kind.padding();
        }
        let saved_dx = self.col_dx;
        let (start_box_x, start_box_w) = self.content_box_for(start_pos.page);
        let start_left = self.page_geom(start_pos.page).left;
        let start_bottom = self.page_geom(start_pos.page).bottom;
        self.switch_page(start_pos.page);
        self.col_dx = start_pos.col_dx;
        for (&frame, &prefix_pad) in outer_frames.iter().zip(&prefix_pads) {
            self.draw_frame(frame, frame.top, start_bottom + prefix_pad);
        }
        let (mut p, mut c) = (start_pos.page, start_pos.col);
        while (p, c) < (furthest.page, furthest.col) {
            let (slot_top, dx) = if self.columns_on && c + 1 < self.s.columns {
                c += 1;
                let g = self.page_geom(p);
                let full = g.width - g.left - g.right;
                let gap = (self.s.font_size * 2.0).min(full / 4.0);
                let cw = (full - gap * (self.s.columns as f64 - 1.0)) / self.s.columns as f64;
                let top = if p == start_pos.page {
                    start_pos.col_top
                } else {
                    g.height - g.top
                };
                (top, c as f64 * (cw + gap))
            } else {
                p += 1;
                c = 0;
                let g = self.page_geom(p);
                (g.height - g.top, 0.0)
            };
            if (p, c) < (furthest.page, furthest.col) {
                let g = self.page_geom(p);
                let (box_x, box_w) = self.content_box_for(p);
                let frame_dx = g.left - start_left;
                let frame_dw = box_w - start_box_w;
                let box_right = box_x + box_w;
                self.switch_page(p);
                self.col_dx = dx;
                for (&frame, &prefix_pad) in outer_frames.iter().zip(&prefix_pads) {
                    let mut shifted = frame;
                    shifted.x += frame_dx;
                    if frame_dw.abs() >= 0.01 {
                        if self.frame_z == 0 {
                            let max_w = (box_right - shifted.x).max(1.0);
                            shifted.w = (shifted.w + frame_dw).clamp(1.0, max_w);
                        } else {
                            shifted.w = shifted.w.min((box_right - shifted.x).max(1.0)).max(1.0);
                        }
                    }
                    self.draw_frame(shifted, slot_top - prefix_pad, g.bottom + prefix_pad);
                }
            }
        }
        self.col_dx = saved_dx;
        let furthest_dx = self.page_geom(furthest.page).left - start_left;
        let (furthest_box_x, furthest_box_w) = self.content_box_for(furthest.page);
        let furthest_dw = furthest_box_w - start_box_w;
        let furthest_right = furthest_box_x + furthest_box_w;
        let _ = start_box_x;
        for (frame, &prefix_pad) in outer_frames.iter_mut().zip(&prefix_pads) {
            frame.x += furthest_dx;
            if furthest_dw.abs() >= 0.01 {
                if self.frame_z == 0 {
                    let max_w = (furthest_right - frame.x).max(1.0);
                    frame.w = (frame.w + furthest_dw).clamp(1.0, max_w);
                } else {
                    frame.w = frame.w.min((furthest_right - frame.x).max(1.0)).max(1.0);
                }
            }
            frame.top = furthest.col_top - prefix_pad;
        }
        outer_frames
    }

    fn callout(
        &mut self,
        callout: &Callout,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        self.tagged("Div", |layout| {
            layout.callout_body(callout, children, x, w, depth)
        })
    }

    fn callout_body(
        &mut self,
        callout: &Callout,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        let (accent, tint) = callout_colors(&callout.kind);
        let size = self.s.font_size;
        let lh = self.body_lh();
        let pad = FrameKind::Callout { accent, fill: tint }.padding();
        self.begin_frame(
            FrameKind::Callout { accent, fill: tint },
            x,
            w,
            2.0 * pad + 2.0 * lh,
        )?;
        let anchor_y = self.frames.last().map_or(self.y, |frame| frame.top);
        let sx = self.shift_x(x);
        self.anchor_at(&callout.id, sx, anchor_y);
        let (cx, cw) = if w - 20.0 >= MIN_WIDTH {
            (x + 12.0, w - 20.0)
        } else {
            (x, w)
        };
        let title = callout
            .title
            .clone()
            .unwrap_or_else(|| text_owned(callout.kind.title()));
        let mut style = self.style(size);
        style.bold = true;
        style.color = accent;
        let mut pieces = Vec::new();
        self.words(&mut pieces, &title, &style)?;
        self.tagged("P", |layout| {
            layout.paragraph(&pieces, cx, cw, size, lh, Align::Left, size * 0.3)
        })?;
        self.blocks(children, cx, cw, depth + 1)?;
        self.end_frame();
        Ok(())
    }

    fn table(&mut self, table: &'d Table, x: f64, w: f64, depth: usize) -> Result<()> {
        let tbl_idx = self.table_counter;
        self.table_counter += 1;
        self.flush_gap();
        let sx = self.shift_x(x);
        self.anchor_here(&table.attr.id, sx);
        if table.attr.id.is_empty() {
            self.anchor_here(&cat_u("__weavon_lot_", tbl_idx as u64, ""), sx);
        }
        let caption_below = self.s.table_caption_position == CaptionPosition::CaptionBelow;
        if !caption_below && !table.caption.long.is_empty() {
            self.caption(&table.caption.long, x, w, depth)?;
            self.flush_gap();
        }
        let base_size = self.s.font_size * 0.9;
        let base_pad = 4.0;
        let sections = collect_table_sections(table);
        let est_cols = estimate_table_columns(table, &sections);

        // For tables up to 24 columns, probe cell metrics side-effect-free so
        // wide portrait tables (including merged-column reports) can tighten
        // padding or step font size smoothly without duplicating links/notes.
        let (eff_size, eff_pad) = if est_cols > 1 && est_cols <= 24 {
            let probe =
                self.build_table_flows(table, &sections, base_size, base_pad, depth, true)?;
            select_table_density(probe.columns, &probe.minimum, w, base_size, base_pad)
        } else {
            (base_size, base_pad)
        };
        let size = eff_size;
        let lh = size * 1.35;

        let BuiltTableFlows {
            flows,
            columns,
            truncated_columns,
            natural,
            minimum,
            spanned_metrics,
        } = self.build_table_flows(table, &sections, size, eff_pad, depth, false)?;
        if columns == 0 {
            return Ok(());
        }

        let minimum_total: f64 = minimum.iter().map(|m| m + 2.0 * eff_pad).sum();
        let too_narrow = columns > 1 && (w / columns as f64) < (size * 2.5);
        let finite_overflow = minimum_total.is_finite() && columns > 4 && minimum_total > w * 1.15;

        // Partition tables that still cannot fit legibly in one portrait width
        // into horizontal column bands, respecting column spans whenever a
        // span-safe cut exists and cleanly clipping ultra-wide banner spans.
        let bands: Vec<Range<usize>> = if too_narrow || (columns > 6 && minimum_total > w * 1.25) {
            plan_table_bands(columns, &minimum, &flows, w, eff_pad, size)
        } else {
            std::iter::once(0..columns).collect()
        };

        if truncated_columns || bands.len() > 1 || too_narrow || finite_overflow {
            self.pending_diagnostics.push(
                Diagnostic::warning(
                    "W_PDF_TABLE_OVERFLOW",
                    {
                        let mut nw = String::new();
                        push_num(&mut nw, w);
                        cat_us(
                            "Table with ",
                            columns as u64,
                            " columns exceeds the available width (",
                            &nw,
                            "pt); columns were wrapped or split across horizontal bands.",
                        )
                    },
                )
                .with_help("Use landscape orientation (-V geometry:landscape) or fewer columns for wide tables."),
            );
        }

        let head_count = table.head.rows.len().min(flows.len());
        let frame_pad = self.reserved_bottom_pad();
        let page_room = (self.top() - self.bottom() - 2.0 * frame_pad).max(1.0);

        for (band_idx, band) in bands.iter().enumerate() {
            if band_idx > 0 {
                let gap = self.para_gap();
                self.gap(gap);
                self.flush_gap();
            }
            let band_cols = band.len();
            let pad = if (w / band_cols as f64) < 12.0 {
                (w / band_cols as f64 * 0.15).clamp(0.5, eff_pad)
            } else {
                eff_pad
            };
            let widths = if bands.len() == 1 {
                column_widths(table, &natural, &minimum, w, 2.0 * pad)
            } else {
                let mut band_nat = natural.get(band.clone()).unwrap_or(&[]).to_vec();
                let mut band_min = minimum.get(band.clone()).unwrap_or(&[]).to_vec();
                let band_spans: Vec<(usize, usize, f64, f64)> = spanned_metrics
                    .iter()
                    .filter_map(|&(col, span, nat, min_w)| {
                        let end = col + span;
                        if end <= band.start || col >= band.end {
                            return None;
                        }
                        let cs = col.max(band.start);
                        let ce = end.min(band.end);
                        let lspan = ce - cs;
                        if lspan > 1 {
                            Some((cs - band.start, lspan, nat, min_w))
                        } else {
                            None
                        }
                    })
                    .collect();
                distribute_spanned_widths(&band_spans, &mut band_nat, &mut band_min, 2.0 * pad);
                shared_widths_slice(&band_nat, &band_min, w, 2.0 * pad)
            };
            let mut lefts = Vec::with_capacity(band_cols);
            let mut left = x;
            for width in &widths {
                lefts.push(left);
                left += width;
            }

            let mut layouts: Vec<RowLayout> = Vec::with_capacity(flows.len());
            for (header, cells, spanned_gaps) in &flows {
                let row_elem = self.tags.create("TR", self.tags.top());
                let mut cell_layouts = Vec::new();
                for cell in cells {
                    let cell_end = cell.col + cell.col_span;
                    if cell_end <= band.start || cell.col >= band.end {
                        continue;
                    }
                    let clipped_start = cell.col.max(band.start);
                    let clipped_end = cell_end.min(band.end);
                    let local_col = clipped_start - band.start;
                    let local_span = clipped_end - clipped_start;
                    let width: f64 = widths
                        .get(local_col..local_col + local_span)
                        .unwrap_or(&[])
                        .iter()
                        .sum();
                    let elem = self
                        .tags
                        .create(if *header { "TH" } else { "TD" }, row_elem);
                    let mut attributes = String::from("/O /Table");
                    if *header {
                        attributes.push_str(" /Scope /Column");
                    }
                    if local_span > 1 {
                        {
                            attributes.push_str(" /ColSpan ");
                            push_u64(&mut attributes, local_span as u64);
                        }
                    }
                    if cell.row_span > 1 {
                        {
                            attributes.push_str(" /RowSpan ");
                            push_u64(&mut attributes, cell.row_span as u64);
                        }
                    }
                    if *header || local_span > 1 || cell.row_span > 1 {
                        self.tags.set_attributes(elem, attributes);
                    }
                    let cell_dir = paragraph_base_direction(&cell.pieces, self.effective_dir());
                    let cell_lines = self.wrap_table_cell(
                        &cell.pieces,
                        (width - 2.0 * pad).max(1.0),
                        size,
                        cell.align,
                        cell_dir,
                    );
                    cell_layouts.push(CellLayout {
                        col: local_col,
                        span: local_span,
                        row_span: cell.row_span,
                        align: cell.align,
                        lines: cell_lines,
                        elem,
                    });
                }
                let local_gaps: Vec<SpannedGap> = spanned_gaps
                    .iter()
                    .filter_map(|g| {
                        let g_end = g.col + g.col_span;
                        if g_end <= band.start || g.col >= band.end {
                            return None;
                        }
                        let cs = g.col.max(band.start);
                        let ce = g_end.min(band.end);
                        Some(SpannedGap {
                            col: cs - band.start,
                            col_span: ce - cs,
                            is_bottom: g.is_bottom,
                        })
                    })
                    .collect();
                layouts.push(RowLayout {
                    header: *header,
                    cells: cell_layouts,
                    spanned_gaps: local_gaps,
                });
            }

            let head_height: f64 = layouts
                .get(..head_count)
                .unwrap_or(&[])
                .iter()
                .map(|row| {
                    let lines = row.cells.iter().map(|cell| cell.lines.len()).max();
                    lines.unwrap_or(0).max(1) as f64 * lh + 2.0 * pad
                })
                .sum();
            let repeat_count = if page_room - head_height >= lh + 2.0 * pad {
                head_count
            } else {
                0
            };
            let geometry = TableGeometry {
                lefts: &lefts,
                widths: &widths,
                size,
                lh,
                pad,
            };
            for (index, row) in layouts.iter().enumerate() {
                self.ctx.check_deadline()?;
                let repeat = if index >= head_count {
                    layouts.get(..repeat_count).unwrap_or(&[])
                } else {
                    &[]
                };
                self.table_row(row, &geometry, repeat)?;
            }
        }
        if caption_below && !table.caption.long.is_empty() {
            self.gap(size * 0.45);
            self.flush_gap();
            self.caption(&table.caption.long, x, w, depth)?;
        }
        let gap = self.para_gap();
        self.gap(gap);
        Ok(())
    }

    fn build_table_flows(
        &mut self,
        table: &'d Table,
        sections: &[Vec<(&'d Row, bool)>],
        size: f64,
        pad: f64,
        depth: usize,
        measure: bool,
    ) -> Result<BuiltTableFlows> {
        let mut flows: Vec<(bool, Vec<CellFlow>, Vec<SpannedGap>)> = Vec::new();
        let mut columns = table.col_specs.len().min(MAX_TABLE_COLUMNS);
        let mut truncated_columns = table.col_specs.len() > MAX_TABLE_COLUMNS;
        let mut natural = vec![0.0f64; columns];
        let mut minimum = vec![0.0f64; columns];
        let mut spanned_metrics: Vec<(usize, usize, f64, f64)> = Vec::new();

        for section in sections {
            let sec_len = section.len();
            // Active spans from earlier rows in this section: `(col, col_span, remaining_rows)`.
            let mut active_spans: Vec<(usize, usize, usize)> = Vec::new();
            for (row_idx, (row, header)) in section.iter().enumerate() {
                self.ctx.check_deadline()?;
                let remaining_in_section = sec_len - row_idx;
                let max_occ = active_spans
                    .iter()
                    .map(|&(c, cs, _)| c + cs)
                    .max()
                    .unwrap_or(0);
                let mut occupied_col = vec![false; max_occ];
                let mut spanned_gaps = Vec::with_capacity(active_spans.len());
                for &(c, cs, rem) in &active_spans {
                    if let Some(slots) = occupied_col.get_mut(c..c + cs) {
                        slots.fill(true);
                    }
                    spanned_gaps.push(SpannedGap {
                        col: c,
                        col_span: cs,
                        is_bottom: rem == 1,
                    });
                }

                let mut style = self.style(size);
                style.bold = *header;
                self.apply_classes(&row.attr, &mut style);
                let mut col = 0usize;
                let mut cells = Vec::new();
                let mut new_spans: Vec<(usize, usize, usize)> = Vec::new();
                for cell in &row.cells {
                    while occupied_col.get(col).copied().unwrap_or(false) {
                        col += 1;
                    }
                    if col >= MAX_TABLE_COLUMNS {
                        truncated_columns = true;
                        break;
                    }
                    let requested_span = usize::try_from(cell.col_span.max(1)).unwrap_or(1);
                    if col.saturating_add(requested_span) > MAX_TABLE_COLUMNS {
                        truncated_columns = true;
                    }
                    let mut col_span = requested_span.min(MAX_TABLE_COLUMNS - col);
                    // Avoid overlapping an already occupied `rowspan` column to the right.
                    for offset in 1..col_span {
                        if occupied_col.get(col + offset).copied().unwrap_or(false) {
                            col_span = offset;
                            break;
                        }
                    }
                    let row_span = usize::try_from(cell.row_span.max(1))
                        .unwrap_or(1)
                        .min(remaining_in_section);
                    let end_col = col + col_span;
                    if end_col > columns {
                        columns = end_col;
                        natural.resize(columns, 0.0);
                        minimum.resize(columns, 0.0);
                    }
                    let mut align = match cell.align {
                        Alignment::AlignDefault => table
                            .col_specs
                            .get(col)
                            .map_or(Align::Start, |spec| Align::from_alignment(&spec.align)),
                        ref other => Align::from_alignment(other),
                    };
                    if let Some(inline_style) = cell
                        .attr
                        .attributes
                        .iter()
                        .find(|(k, _)| k == "style")
                        .map(|(_, v)| css::inline_style(v))
                        && let Some(a) = inline_style.text_align
                    {
                        align = a;
                    }
                    let mut cell_style = style.clone();
                    self.apply_classes(&cell.attr, &mut cell_style);
                    let pieces = if measure {
                        self.measure_flow(&cell.content, &cell_style, depth)?
                    } else {
                        self.flow(&cell.content, &cell_style, depth)?
                    };
                    let measure_cfg = self.table_cell_break_config(f64::INFINITY, size, align);
                    let (cell_nat, cell_min) =
                        knuth_plass::measure_cell_bounds(&pieces, measure_cfg, &mut self.ts);
                    if col_span == 1 {
                        if let Some(slot) = natural.get_mut(col) {
                            *slot = slot.max(cell_nat);
                        }
                        if let Some(slot) = minimum.get_mut(col) {
                            *slot = slot.max(cell_min);
                        }
                    } else {
                        spanned_metrics.push((col, col_span, cell_nat, cell_min));
                    }
                    if row_span > 1 {
                        new_spans.push((col, col_span, row_span - 1));
                    }
                    cells.push(CellFlow {
                        col,
                        col_span,
                        row_span,
                        align,
                        pieces,
                    });
                    col += col_span;
                }
                if max_occ > columns {
                    columns = max_occ.min(MAX_TABLE_COLUMNS);
                    natural.resize(columns, 0.0);
                    minimum.resize(columns, 0.0);
                }
                flows.push((*header, cells, spanned_gaps));
                active_spans.retain_mut(|span_entry| {
                    span_entry.2 = span_entry.2.saturating_sub(1);
                    span_entry.2 > 0
                });
                active_spans.extend(new_spans);
            }
        }
        distribute_spanned_widths(&spanned_metrics, &mut natural, &mut minimum, 2.0 * pad);
        Ok(BuiltTableFlows {
            flows,
            columns,
            truncated_columns,
            natural,
            minimum,
            spanned_metrics,
        })
    }

    /// Draws one table row. A row that does not fit goes to the next page,
    /// and a row taller than a page splits between pages. After each page
    /// break, the header rows in `repeat` draw again.
    fn table_row(
        &mut self,
        row: &RowLayout,
        geometry: &TableGeometry<'_>,
        repeat: &[RowLayout],
    ) -> Result<()> {
        let lh = geometry.lh;
        let pad = geometry.pad;
        let total = row
            .cells
            .iter()
            .map(|cell| cell.lines.len())
            .max()
            .unwrap_or(0)
            .max(1);
        let page_lines =
            ((self.top() - self.bottom() - 2.0 * self.reserved_bottom_pad() - 2.0 * pad) / lh)
                .floor();
        let mut start = 0;
        // After a page break, the row draws at least one line, so the loop
        // always ends.
        let mut fresh = false;
        loop {
            let fit = ((self.y - self.content_bottom() - 2.0 * pad) / lh).floor();
            let remaining = total - start;
            if remaining as f64 <= fit {
                return self.table_segment(row, geometry, start, total);
            }
            let whole_row_fits_on_new_page = start == 0 && remaining as f64 <= page_lines;
            if !fresh && !self.at_top() && (fit < 1.0 || whole_row_fits_on_new_page) {
                self.table_break(geometry, repeat)?;
                fresh = true;
                continue;
            }
            let count = (fit.max(1.0) as usize).min(remaining);
            self.table_segment(row, geometry, start, start + count)?;
            start += count;
            if start >= total {
                return Ok(());
            }
            self.table_break(geometry, repeat)?;
            fresh = true;
        }
    }

    /// Starts a new page and draws the header rows again. The repeated
    /// rows are artifact content, as the first copy is the document content.
    fn table_break(&mut self, geometry: &TableGeometry<'_>, repeat: &[RowLayout]) -> Result<()> {
        self.new_page()?;
        self.tags.begin_artifact();
        let result = repeat
            .iter()
            .try_for_each(|header| self.table_row(header, geometry, &[]));
        self.tags.end_artifact();
        result
    }

    fn table_segment(
        &mut self,
        row: &RowLayout,
        geometry: &TableGeometry<'_>,
        from: usize,
        to: usize,
    ) -> Result<()> {
        let TableGeometry {
            lefts,
            widths,
            size,
            lh,
            pad,
        } = *geometry;
        let top = self.y;
        let line_count = to.saturating_sub(from);
        let mut line_above = vec![0.0f64; line_count];
        let mut line_below = vec![0.0f64; line_count];
        for cell in &row.cells {
            let end = to.min(cell.lines.len());
            for (offset, line) in cell
                .lines
                .get(from.min(end)..end)
                .unwrap_or(&[])
                .iter()
                .enumerate()
            {
                let (above, below) = line.line_vertical_extra(size, lh, &self.ts);
                if let Some(slot) = line_above.get_mut(offset) {
                    *slot = slot.max(above.max(0.0));
                }
                if let Some(slot) = line_below.get_mut(offset) {
                    *slot = slot.max(below.max(0.0));
                }
            }
        }
        let mut line_tops = Vec::with_capacity(line_count);
        let mut cursor_y = top - pad;
        for offset in 0..line_count {
            let above = line_above.get(offset).copied().unwrap_or(0.0);
            let below = line_below.get(offset).copied().unwrap_or(0.0);
            cursor_y -= above;
            line_tops.push(cursor_y);
            cursor_y -= lh + below;
        }
        let height = (top - (cursor_y - pad)).max(line_count as f64 * lh + 2.0 * pad);
        let total_width: f64 = widths.iter().sum();
        if row.header {
            let z = self.frame_z + self.frames.len() + 1;
            let fill_x = self.shift_x(lefts.first().copied().unwrap_or(0.0));
            let out = self.bg(z);
            fill(out, TABLE_HEAD, fill_x, top - height, total_width, height);
        }
        let mut grid = String::new();
        for cell in &row.cells {
            let cell_x = lefts.get(cell.col).copied().unwrap_or(0.0);
            let cell_w: f64 = widths
                .get(cell.col..cell.col + cell.span)
                .unwrap_or(&[])
                .iter()
                .sum();
            let end = to.min(cell.lines.len());
            self.tags.push(cell.elem);
            for (offset, line) in cell
                .lines
                .get(from.min(end)..end)
                .unwrap_or(&[])
                .iter()
                .enumerate()
            {
                let line_top = line_tops
                    .get(offset)
                    .copied()
                    .unwrap_or(top - pad - offset as f64 * lh);
                self.draw_line(
                    line,
                    cell_x + pad,
                    cell_w - 2.0 * pad,
                    line_top,
                    lh,
                    size,
                    cell.align,
                );
            }
            self.tags.end();
            if cell.row_span <= 1 {
                stroke_rect(
                    &mut grid,
                    GRID,
                    self.shift_x(cell_x),
                    top - height,
                    cell_w,
                    height,
                );
            } else {
                stroke_cell_edges(
                    &mut grid,
                    GRID,
                    self.shift_x(cell_x),
                    top - height,
                    cell_w,
                    height,
                    true,
                    false,
                );
            }
        }
        for gap in &row.spanned_gaps {
            let cell_x = lefts.get(gap.col).copied().unwrap_or(0.0);
            let cell_w: f64 = widths
                .get(gap.col..gap.col + gap.col_span)
                .unwrap_or(&[])
                .iter()
                .sum();
            stroke_cell_edges(
                &mut grid,
                GRID,
                self.shift_x(cell_x),
                top - height,
                cell_w,
                height,
                false,
                gap.is_bottom,
            );
        }
        self.fg(Mark::Artifact).push_str(&grid);
        self.y -= height;
        self.check_size()
    }

    fn endnotes(&mut self) -> Result<()> {
        if self.notes.is_empty() {
            return Ok(());
        }
        let size = self.s.font_size;
        let lh = self.body_lh();
        self.gap(size * 1.2);
        self.flush_gap();
        self.ensure(3.0 * lh)?;
        let (x, w) = self.content_box();
        self.x_ref_left = x;
        self.w_ref = w;
        let y = self.y;
        line_to(self.fg(Mark::Artifact), RULE, 0.6, x, y, x + w * 0.3);
        self.y -= size * 0.6;
        let mut style = self.style(size);
        style.bold = true;
        let mut pieces = Vec::new();
        let heading = self.s.notes_title.as_deref().unwrap_or("Notes");
        self.words(&mut pieces, heading, &style)?;
        self.tagged("P", |layout| {
            layout.paragraph(&pieces, x, w, size, lh, Align::Left, size * 0.4)
        })?;
        let gutter = 22.0;
        let mut index = 0;
        while index < self.notes.len() {
            let blocks = self.notes[index];
            self.flush_gap();
            let (_, cur_w) = self.content_box();
            let pre_stacked = cur_w - gutter < MIN_LIST_BODY_WIDTH;
            self.ensure(if pre_stacked { 2.0 * lh } else { lh })?;
            let (x, w) = self.content_box();
            self.x_ref_left = x;
            self.w_ref = w;
            let stacked_marker = w - gutter < MIN_LIST_BODY_WIDTH;
            let (cx, cw) = if stacked_marker {
                (x, w)
            } else {
                (x + gutter, w - gutter)
            };
            if self.note_anchors.len() <= index {
                self.note_anchors.resize(index + 1, None);
            }
            let pos = (self.page_index(), x + self.col_dx, self.y);
            if let Some(slot) = self.note_anchors.get_mut(index) {
                *slot = Some(pos);
            }
            let note = self.tags.begin("Note");
            let style = self.style(size);
            let lbl_elem = self.tags.create("Lbl", note);
            let note_dir = self.effective_dir().unwrap_or(Direction::Ltr);
            if stacked_marker {
                self.marker = Some(Marker {
                    kind: MarkerKind::Text(cat_u("", (index + 1) as u64, ".")),
                    style: self.ts.intern(&style)?,
                    pos: MarkerPos::LeftAligned { x, max_w: w },
                    elem: lbl_elem,
                    dir: note_dir,
                });
                self.place_marker()?;
                self.y -= lh;
            } else {
                self.marker = Some(Marker {
                    kind: MarkerKind::Text(cat_u("", (index + 1) as u64, ".")),
                    style: self.ts.intern(&style)?,
                    pos: MarkerPos::RightAligned {
                        right: cx - 6.0,
                        min_x: x,
                    },
                    elem: lbl_elem,
                    dir: note_dir,
                });
            }
            self.blocks(blocks, cx, cw, 1)?;
            if self.marker.is_some() {
                self.place_marker()?;
                self.y -= lh;
            }
            self.tags.end();
            self.gap(size * 0.3);
            index += 1;
        }
        Ok(())
    }

    /// Gives the deferred pass diagnostics and raw HTML warnings.
    /// Font missing-glyph and complex-script diagnostics are reported by the
    /// caller after watermark/Bates stamps have also shaped their text.
    fn report(&mut self) {
        for diagnostic in std::mem::take(&mut self.pending_diagnostics) {
            self.ctx.emit_diagnostic(diagnostic);
        }
        if let Some((original, replacement)) = self.math_alphabet_fallback {
            let install = if super::pack_coverage::covers("math", original) {
                "Run `weavon setup --fonts math`, or set"
            } else {
                "Set"
            };
            self.ctx.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_MATH_ALPHABET_FALLBACK",
                    { let mut b1 = [0u8; 4]; let mut b2 = [0u8; 4]; concat_parts(&["The PDF shows some mathematical letters or digits in plain form, for example ", replacement.encode_utf8(&mut b1), " for ", original.encode_utf8(&mut b2), "."]) },
                )
                .with_help(cat2(install, " `pdf-font` to a local font file that has the mathematical glyphs.")),
            );
        }
        if !self.html_ignored.is_empty() {
            self.html_ignored.sort_cold();
            self.html_ignored.dedup();
            let shown: Vec<String> = self
                .html_ignored
                .iter()
                .take(MAX_SHOWN_TAGS)
                .map(|name| cat3("<", name, ">"))
                .collect();
            let more = if self.html_ignored.len() > MAX_SHOWN_TAGS {
                ", ..."
            } else {
                ""
            };
            self.ctx.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_RAW_HTML_IGNORED",
                    concat_parts(&["The embedded PDF engine does not show this raw HTML: ", &shown.join(", "), more, "."]),
                )
                .with_help("Use Markdown, or the supported inline tags such as <sup>, <sub>, <mark> and <span style>."),
            );
        }
    }

    /// Writes the page number, the header, the footer, and any CSS `@page`
    /// margin boxes (`@top-left`, `@top-center`, `@top-right`, `@bottom-left`,
    /// `@bottom-center`, `@bottom-right`) as PDF/UA pagination `/Artifact`s.
    fn decorations(
        &mut self,
        index: usize,
        count: usize,
        counters: &PageCounter,
        family_faces: &[(Vec<String>, Option<usize>)],
    ) -> String {
        let mut out = String::new();
        let geom = self.page_geom(index);
        let group = self.page_names.group(index);
        let page_rule = self.s.sheet.page.resolve(index, group);
        let default_size = (self.s.font_size * 0.8).max(6.0);
        let pages_str = (self.s.prepend_pages + count + self.s.append_pages).to_string();
        let counter_value = self.s.prepend_pages as u64 + counters.get(index);
        let format_page = |style: CounterStyle| style.format(counter_value);

        let css_places_page_counter = page_rule.boxes.iter().any(|opt| {
            opt.as_ref().is_some_and(|rule| {
                rule.content.as_ref().is_some_and(|c| {
                    c.as_ref().is_some_and(|items| {
                        items
                            .iter()
                            .any(|item| matches!(item, ContentItem::CounterPage(_)))
                    })
                })
            })
        });

        struct BoxEntry {
            text: String,
            slot_align: Align,
            text_align: Align,
            font: Font,
            /// The face that a `font-family` name selected, if any.
            family: Option<usize>,
            size: f64,
            color: Rgb,
            border_top: Option<(Rgb, f64)>,
            border_bottom: Option<(Rgb, f64)>,
        }

        let eval_css_box =
            |layout: &Self, mbox: &MarginBoxRule, slot_align: Align| -> Option<BoxEntry> {
                let content = mbox.content.as_ref()?;
                let items = content.as_ref()?;
                let has_page_counter = items.iter().any(|item| {
                    matches!(
                        item,
                        ContentItem::CounterPage(_)
                            | ContentItem::CounterPages
                            | ContentItem::CounterGroupPages
                    )
                });
                let border_top = mbox.border_top.flatten();
                let border_bottom = mbox.border_bottom.flatten();
                // Avoid colliding CSS page counters with Bates stamps on body pages.
                let text = if layout.s.has_bates && has_page_counter {
                    String::new()
                } else {
                    let mut text = String::new();
                    for item in items {
                        if text.len() >= MAX_GENERATED_TEXT_BYTES {
                            break;
                        }
                        match item {
                            ContentItem::Text(s) => {
                                push_bounded(&mut text, s, MAX_GENERATED_TEXT_BYTES);
                            }
                            ContentItem::CounterPage(style) => {
                                let formatted = format_page(*style);
                                push_bounded(&mut text, &formatted, MAX_GENERATED_TEXT_BYTES);
                            }
                            ContentItem::CounterPages => {
                                push_bounded(&mut text, &pages_str, MAX_GENERATED_TEXT_BYTES);
                            }
                            ContentItem::CounterGroupPages => {
                                let len =
                                    layout.page_names.group_len(index, count).unwrap_or(count);
                                let s = len.to_string();
                                push_bounded(&mut text, &s, MAX_GENERATED_TEXT_BYTES);
                            }
                            ContentItem::StringRef(name, policy) => {
                                let resolved = layout.resolve_string(name, *policy, index);
                                push_bounded(&mut text, &resolved, MAX_GENERATED_TEXT_BYTES);
                            }
                            ContentItem::TargetCounterPage(_) => {}
                            // A margin box has no line to fill between.
                            ContentItem::Leader(_) => {}
                        }
                    }
                    text.split_whitespace().collect::<Vec<_>>().join(" ")
                };
                if text.is_empty() && border_top.is_none() && border_bottom.is_none() {
                    return None;
                }
                let size = mbox
                    .font_size
                    .map_or(default_size, |sz| sz.resolve(layout.s.font_size))
                    .clamp(4.0, 48.0);
                let family = mbox.family.as_ref().and_then(|family| {
                    family_faces
                        .iter()
                        .find(|(names, _)| names == &family.names)
                        .and_then(|(_, face)| *face)
                });
                let font = Font::pick(
                    mbox.bold.unwrap_or(false),
                    mbox.italic.unwrap_or(false),
                    mbox.family.as_ref().is_some_and(|family| family.mono),
                );
                let color = mbox.color.unwrap_or(MUTED);
                let text_align = mbox.text_align.unwrap_or(slot_align);
                Some(BoxEntry {
                    text,
                    slot_align,
                    text_align,
                    font,
                    family,
                    size,
                    color,
                    border_top,
                    border_bottom,
                })
            };

        let make_fallback = |raw: Option<&String>, slot_align: Align| -> Option<BoxEntry> {
            let raw = raw?;
            let text = raw
                .replace("{page}", &format_page(CounterStyle::Decimal))
                .replace("{pages}", &pages_str);
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                return None;
            }
            Some(BoxEntry {
                text,
                slot_align,
                text_align: slot_align,
                font: Font::REGULAR,
                family: None,
                size: default_size,
                color: MUTED,
                border_top: None,
                border_bottom: None,
            })
        };

        let default_page_num = (self.s.page_numbers && !css_places_page_counter)
            .then(|| format_page(CounterStyle::Decimal));
        let suppress_first_header = index == 0 && self.has_title_on_page_1;
        let rows = [
            (
                "Header",
                true,
                [
                    (
                        MarginBoxPos::TopLeft,
                        Align::Left,
                        (!suppress_first_header)
                            .then_some(self.s.header[0].as_ref())
                            .flatten(),
                    ),
                    (MarginBoxPos::TopCenter, Align::Center, None),
                    (
                        MarginBoxPos::TopRight,
                        Align::Right,
                        (!suppress_first_header)
                            .then_some(self.s.header[1].as_ref())
                            .flatten(),
                    ),
                ],
            ),
            (
                "Footer",
                false,
                [
                    (
                        MarginBoxPos::BottomLeft,
                        Align::Left,
                        self.s.footer[0].as_ref(),
                    ),
                    (
                        MarginBoxPos::BottomCenter,
                        Align::Center,
                        default_page_num.as_ref(),
                    ),
                    (
                        MarginBoxPos::BottomRight,
                        Align::Right,
                        self.s.footer[1].as_ref(),
                    ),
                ],
            ),
        ];

        let left_x = geom.left;
        let right_x = geom.width - geom.right;
        let content_w = (right_x - left_x).max(1.0);

        for (kind, is_header, slots) in rows {
            let mut items: Vec<BoxEntry> = Vec::new();
            for (pos, slot_align, fallback) in slots {
                let entry = match &page_rule.boxes[pos.index()] {
                    Some(mbox) if mbox.content.is_some() => eval_css_box(self, mbox, slot_align),
                    _ => make_fallback(fallback, slot_align),
                };
                if let Some(entry) = entry {
                    items.push(entry);
                }
            }
            if items.is_empty() {
                continue;
            }
            let max_size = items
                .iter()
                .map(|item| item.size)
                .fold(default_size, f64::max);
            let y = if is_header {
                geom.height - (geom.top * 0.5).max(max_size + 4.0)
            } else {
                (geom.bottom * 0.5 - max_size * 0.3).max(4.0)
            };
            push_parts(
                &mut out,
                &["/Artifact <</Type /Pagination /Subtype /", kind, ">> BDC\n"],
            );
            let single = items.len() == 1;
            let has_center = items.iter().any(|item| item.slot_align == Align::Center);
            for item in items {
                let width = if item.text.is_empty() {
                    0.0
                } else {
                    measure_text_with_checkboxes_in(
                        &mut self.ts.fonts,
                        &item.text,
                        item.font,
                        item.size,
                        item.family,
                    )
                };
                let (box_x1, box_x2) = if single {
                    (left_x, right_x)
                } else if !has_center {
                    match item.slot_align {
                        Align::Left | Align::Start | Align::Justify => {
                            (left_x, left_x + content_w * 0.5)
                        }
                        Align::Right | Align::End => (left_x + content_w * 0.5, right_x),
                        Align::Center => (left_x + content_w / 3.0, left_x + 2.0 * content_w / 3.0),
                    }
                } else {
                    match item.slot_align {
                        Align::Left | Align::Start | Align::Justify => {
                            (left_x, left_x + content_w / 3.0)
                        }
                        Align::Center => (left_x + content_w / 3.0, left_x + 2.0 * content_w / 3.0),
                        Align::Right | Align::End => (left_x + 2.0 * content_w / 3.0, right_x),
                    }
                };
                if !item.text.is_empty() {
                    let box_w = (box_x2 - box_x1).max(1.0);
                    let box_dir = self
                        .s
                        .dir
                        .unwrap_or_else(|| paragraph_direction(&item.text));
                    let x = match item.text_align.resolve(box_dir) {
                        Align::Left | Align::Start | Align::Justify => box_x1,
                        Align::Center => box_x1 + ((box_w - width) * 0.5).max(0.0),
                        Align::Right | Align::End => (box_x2 - width).max(box_x1),
                    };
                    let clip = width > box_w + 0.01;
                    if clip {
                        let clip_y = y - item.size * 0.5;
                        let clip_h = item.size * 2.0;
                        {
                            out.push_str("q ");
                            push_pdf_op(&mut out, &[box_x1, clip_y, box_w, clip_h], "re W n");
                        }
                    }
                    draw_text_with_checkboxes_in(
                        &mut self.ts.fonts,
                        &mut out,
                        &item.text,
                        item.font,
                        item.size,
                        item.color,
                        (x, y),
                        true,
                        box_dir,
                        item.family,
                    );
                    if clip {
                        out.push_str("Q\n");
                    }
                }
                if let Some((color, bwidth)) = item.border_bottom {
                    line_to(
                        &mut out,
                        color,
                        bwidth,
                        box_x1,
                        y - item.size * 0.35,
                        box_x2,
                    );
                }
                if let Some((color, bwidth)) = item.border_top {
                    line_to(&mut out, color, bwidth, box_x1, y + item.size * 1.1, box_x2);
                }
            }
            out.push_str("EMC\n");
        }
        out
    }

    fn finish(mut self) -> Result<Rendered> {
        let last = self.page_index();
        if let Some(p) = self.pages.get_mut(last) {
            self.tags.set_offset(&mut p.fg, 0.0);
        }
        self.check_size()?;
        let count = self.pages.len();
        let counters = PageCounter::compute(&self.s.sheet.page, &self.page_names, count);
        // The margin boxes resolve each `font-family` list once, before the
        // pages borrow the layout.
        let rules = &self.s.sheet.page;
        let mut names: Vec<Vec<String>> = rules
            .named
            .iter()
            .flat_map(|(_, named)| {
                std::iter::once(&named.base)
                    .chain([&named.first, &named.left, &named.right])
                    .chain(named.nth.iter().map(|(_, rule)| rule))
            })
            .chain(rules.nth.iter().map(|(_, _, rule)| rule))
            .chain([&rules.default, &rules.first, &rules.left, &rules.right])
            .flat_map(|rule| rule.boxes.iter().flatten())
            .filter_map(|mbox| mbox.family.as_ref().map(|family| family.names.clone()))
            .collect();
        names.sort();
        names.dedup();
        let family_faces: Vec<(Vec<String>, Option<usize>)> = names
            .into_iter()
            .map(|names| {
                let face = self.ts.fonts_mut().resolve_family(&names);
                (names, face)
            })
            .collect();
        let mut pages = Vec::with_capacity(count);
        let mut total_bytes = 0usize;
        for (index, mut page) in std::mem::take(&mut self.pages).into_iter().enumerate() {
            self.ctx.check_deadline()?;
            page.bg.sort_cold_by_key(|(z, _, _)| *z);
            let mut content = String::with_capacity(page.len() + 160);
            if page.bg.iter().any(|(_, _, ops)| !ops.is_empty()) {
                content.push_str("/Artifact BMC\n");
                for (_, dx, ops) in &page.bg {
                    if ops.is_empty() {
                        continue;
                    }
                    if *dx != 0.0 {
                        {
                            content.push_str("q 1 0 0 1 ");
                            push_num(&mut content, *dx);
                            content.push_str(" 0 cm\n");
                        }
                        content.push_str(ops);
                        content.push_str("Q\n");
                    } else {
                        content.push_str(ops);
                    }
                }
                content.push_str("EMC\n");
            }
            content.push_str(&page.fg);
            content.push_str(&self.decorations(index, count, &counters, &family_faces));
            total_bytes = total_bytes.saturating_add(content.len());
            if total_bytes > self.output_limit {
                return Err(pdf_err(cat_u(
                    "The PDF output exceeds ",
                    self.output_limit as u64,
                    " bytes.",
                )));
            }
            pages.push(content);
        }
        let mut images = std::mem::take(&mut self.images).into_images();
        for image in &mut images {
            if let Some(Form::Svg { scene, source }) = &image.form {
                self.ctx.check_deadline()?;
                let mut ops = String::new();
                let budget = self.output_limit.saturating_sub(total_bytes);
                let (width, height, gstates) = match emit_pdf_with_gstates_bounded(
                    scene,
                    &mut ops,
                    Some(&mut SvgText(&mut self.ts.fonts)),
                    budget,
                ) {
                    Ok(gstates) => (scene.width, scene.height, gstates),
                    Err(_) => {
                        total_bytes += budget.min(MAX_PDF_OPS_BYTES);
                        self.ctx.emit_diagnostic(
                            Diagnostic::warning(
                                "W_PDF_IMAGE_FALLBACK",
                                cat3("The SVG image ", source, " exceeds the PDF content stream limit. The PDF shows a placeholder."),
                            )
                            .with_help("Simplify the SVG image, or convert it to PNG."),
                        );
                        ops.push_str("q 0.5 G 0.01 w 0.01 0.01 0.98 0.98 re S 0.01 0.01 m 0.99 0.99 l 0.01 0.99 m 0.99 0.01 l S Q\n");
                        (1.0, 1.0, Vec::new())
                    }
                };
                total_bytes = total_bytes.saturating_add(ops.len());
                image.form = Some(Form::Vector {
                    ops,
                    width,
                    height,
                    gstates,
                });
            }
        }
        let page_sizes: Vec<(f64, f64)> = (0..count)
            .map(|i| {
                let g = self.page_geom(i);
                (g.width, g.height)
            })
            .collect();
        let mut annots = Vec::new();
        for (page, rect, link, elem) in self.link_areas {
            let Some(link_info) = self.links.get(link) else {
                continue;
            };
            let dest = |(page, x, y): (usize, f64, f64)| Action::Dest { page, x, y };
            let action = match &link_info.target {
                LinkTarget::Uri(uri) => Some(Action::Uri(uri.clone())),
                LinkTarget::Anchor(id) => self
                    .anchors
                    .binary_search_by(|(k, _)| k.as_str().cmp(id.as_str()))
                    .ok()
                    .and_then(|i| self.anchors.get(i))
                    .map(|a| dest(a.1)),
                LinkTarget::Note(index) => {
                    self.note_anchors.get(*index).copied().flatten().map(dest)
                }
            };
            let Some(action) = action else {
                // The target is not in the document, so the PDF has no
                // annotation. A `/Link` element needs one, so the element
                // becomes a `/Span`.
                if let Some(elem) = elem {
                    self.tags.retag(elem, "Span");
                }
                continue;
            };
            if let Some(elem) = elem {
                self.tags.add_annot(elem, annots.len());
            }
            annots.push(Annot {
                page,
                rect,
                action,
                contents: link_info.text.clone(),
                elem,
            });
        }
        let (width, height) = page_sizes
            .first()
            .copied()
            .unwrap_or((self.s.width, self.s.height));
        let mut named_dests: Vec<(String, usize, f64, f64)> = self
            .anchors
            .into_iter()
            .filter(|(id, _)| !id.is_empty() && !id.starts_with("__weavon_"))
            .map(|(id, (page, x, y))| (id, page, x, y))
            .collect();
        named_dests.sort_cold_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        Ok(Rendered {
            width,
            height,
            page_sizes,
            pages,
            annots,
            outlines: self.outlines,
            named_dests,
            images,
            tree: self.tags.finish(count),
            fonts: self.ts.fonts,
        })
    }
}

#[derive(Clone, Copy)]
struct TableGeometry<'a> {
    lefts: &'a [f64],
    widths: &'a [f64],
    size: f64,
    lh: f64,
    pad: f64,
}

/// Appends `src` to `dst` without exceeding `max_bytes` UTF-8 bytes.
fn push_bounded(dst: &mut String, src: &str, max_bytes: usize) {
    let remaining = max_bytes.saturating_sub(dst.len());
    if remaining == 0 || src.is_empty() {
        return;
    }
    if src.len() <= remaining {
        dst.push_str(src);
        return;
    }
    let mut cut = remaining;
    while cut > 0 && !src.is_char_boundary(cut) {
        cut -= 1;
    }
    dst.push_str(str_to(src, cut));
}

/// Returns the alt text of an image, or its title when the alt text is
/// empty.
fn image_alt(alt: &[Inline], title: &str) -> String {
    let text = stringify(alt);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !text.is_empty() {
        return text;
    }
    let title = title.strip_prefix("fig:").unwrap_or(title);
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Returns the image of a paragraph that holds one image and nothing else
/// but spaces.
fn single_image(inlines: &[Inline]) -> Option<(&Attr, &[Inline], &Target)> {
    let mut found = None;
    for inline in inlines {
        match inline {
            Inline::Space | Inline::SoftBreak => {}
            Inline::Image(b) if found.is_none() => {
                let (attr, alt, target) = &**b;
                found = Some((attr, alt.as_slice(), target));
            }
            _ => return None,
        }
    }
    found
}

/// Splits text into word and space pieces. A word with a line break
/// opportunity of UAX #14 inside, such as after a hyphen or between two CJK
/// characters, gets a [`Piece::Soft`] there.
pub(super) fn push_words(out: &mut Vec<Piece>, text: &str, id: StyleId, caps: bool) {
    push_words_with(
        out,
        text,
        id,
        caps,
        LineBreakStrictness::Normal,
        WordBreak::Normal,
    );
}

fn push_words_with(
    out: &mut Vec<Piece>,
    text: &str,
    id: StyleId,
    caps: bool,
    strictness: LineBreakStrictness,
    word_break: WordBreak,
) {
    let mut first = true;
    for word in text.split([' ', '\t', '\n', '\r']) {
        if !first {
            out.push(Piece::Space(id));
        }
        first = false;
        if word.is_empty() {
            continue;
        }
        let word: Cow<'_, str> = if caps {
            Cow::Owned(word.to_uppercase())
        } else {
            Cow::Borrowed(word)
        };
        let mut start = 0;
        if !word.is_ascii() || word.contains(['-', '/']) {
            for opportunity in line_break_opportunities_with(&word, strictness, word_break) {
                if opportunity.offset > start
                    && opportunity.offset < word.len()
                    && !str_to(&word, opportunity.offset).ends_with('\u{00AD}')
                {
                    push_chunk(out, str_range(&word, start, opportunity.offset), id);
                    out.push(Piece::Soft);
                    start = opportunity.offset;
                }
            }
        }
        push_chunk(out, str_from(&word, start), id);
    }
}

/// Splits any Unicode ballot-box characters (`☐`, `☑`, `☒`) out of `chunk`
/// into [`Piece::Checkbox`] items before text reaches the font shaper.
fn push_chunk(out: &mut Vec<Piece>, chunk: &str, id: StyleId) {
    let mut text_start = 0;
    for (offset, c) in chunk.char_indices() {
        if let Some(kind) = Checkbox::from_char(c) {
            if offset > text_start {
                out.push(Piece::Text(
                    str_range(chunk, text_start, offset).to_owned(),
                    id,
                ));
            }
            out.push(Piece::Checkbox(kind, id));
            text_start = offset + c.len_utf8();
        }
    }
    if text_start < chunk.len() {
        out.push(Piece::Text(str_from(chunk, text_start).to_owned(), id));
    }
}

/// Returns a short form of a formula for a message.
fn short(tex: &str) -> String {
    let tex = tex.split_whitespace().collect::<Vec<_>>().join(" ");
    if tex.chars().count() > 60 {
        let start: String = tex.chars().take(57).collect();
        cat3("`", &start, "...`")
    } else {
        cat3("`", &tex, "`")
    }
}

/// Applies the style change of a supported HTML tag.
impl Layout<'_, '_> {
    fn apply_tag(&mut self, tag: &Tag, style: &mut RunStyle) {
        match tag {
            Tag::Sup => {
                style.rise += 0.33 * style.scale;
                style.scale *= 0.7;
            }
            Tag::Sub => {
                style.rise -= 0.15 * style.scale;
                style.scale *= 0.7;
            }
            Tag::Underline => style.underline = true,
            Tag::Bold => style.bold = true,
            Tag::Italic => style.italic = !style.italic,
            Tag::Strike => style.strike = true,
            Tag::Ruby | Tag::RubyBase | Tag::RubyText | Tag::RubyParen => {}
            Tag::Span(attr) => self.apply_classes(attr, style),
        }
    }
}

fn redline_span_kind(inline: &Inline) -> Option<u8> {
    let Inline::Span(b) = inline else {
        return None;
    };
    let (attr, _) = &**b;
    if attr.classes.iter().any(|c| c == DELETION_CLASS) {
        Some(1)
    } else if attr.classes.iter().any(|c| c == INSERTION_CLASS) {
        Some(2)
    } else {
        None
    }
}

fn first_inline_char(inline: &Inline) -> Option<char> {
    match inline {
        Inline::Str(s) => s.chars().next(),
        Inline::Code(b) => b.1.chars().next(),
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => Some(' '),
        Inline::Emph(xs)
        | Inline::Strong(xs)
        | Inline::Underline(xs)
        | Inline::Strikeout(xs)
        | Inline::Superscript(xs)
        | Inline::Subscript(xs)
        | Inline::SmallCaps(xs)
        | Inline::Quoted(_, xs) => xs.iter().find_map(first_inline_char),
        Inline::Span(b) => b.1.iter().find_map(first_inline_char),
        Inline::Link(b) => b.1.iter().find_map(first_inline_char),
        Inline::Cite(b) => b.1.iter().find_map(first_inline_char),
        _ => None,
    }
}

fn needs_redline_gap(out: &[Piece], next: &Inline) -> bool {
    let prev_ends_word = match out.last() {
        Some(Piece::Text(text, _)) => text
            .chars()
            .last()
            .is_some_and(|c| !c.is_whitespace() && !matches!(c, '(' | '[' | '{' | '“' | '‘')),
        _ => false,
    };
    if !prev_ends_word {
        return false;
    }
    first_inline_char(next).is_some_and(|c| {
        !c.is_whitespace() && !matches!(c, ',' | '.' | ';' | ':' | '!' | '?' | ')' | ']' | '}')
    })
}

/// Returns the index of the heading block that holds `inlines` in the table
/// of contents order.
fn heading_key(inlines: &[Inline]) -> usize {
    inlines.as_ptr() as usize
}

/// Returns the address of every heading in document order, including the
/// headings inside lists, figures, and the abstract, which the table of
/// contents does not list.
fn heading_order(blocks: &[Block]) -> Vec<usize> {
    fn walk(blocks: &[Block], out: &mut Vec<usize>, depth: usize) {
        if depth > 64 {
            return;
        }
        for block in blocks {
            match block {
                Block::Header(b) => out.push(heading_key(&b.2)),
                Block::Div(b) => walk(&b.1, out, depth + 1),
                Block::BlockQuote(children) => walk(children, out, depth + 1),
                Block::BulletList(items) => {
                    for item in items {
                        walk(item, out, depth + 1);
                    }
                }
                Block::OrderedList(b) => {
                    for item in &b.1 {
                        walk(item, out, depth + 1);
                    }
                }
                Block::DefinitionList(items) => {
                    for (_, definitions) in items {
                        for definition in definitions {
                            walk(definition, out, depth + 1);
                        }
                    }
                }
                Block::Figure(b) => {
                    walk(&b.1.long, out, depth + 1);
                    walk(&b.2, out, depth + 1);
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(blocks, &mut out, 0);
    out
}

fn heading_plain_text(inlines: &[Inline]) -> String {
    fn push_inlines(inlines: &[Inline], out: &mut String, depth: usize) {
        if depth > 32 {
            return;
        }
        for inline in inlines {
            match inline {
                Inline::Str(s) => out.push_str(s),
                Inline::Code(b) => out.push_str(&b.1),
                Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(' '),
                Inline::Math(_, tex) => out.push_str(&tex_to_text(tex)),
                Inline::RawInline(_) | Inline::Note(_) => {}
                Inline::Emph(xs)
                | Inline::Strong(xs)
                | Inline::Underline(xs)
                | Inline::Strikeout(xs)
                | Inline::Superscript(xs)
                | Inline::Subscript(xs)
                | Inline::SmallCaps(xs) => push_inlines(xs, out, depth + 1),
                Inline::Quoted(kind, xs) => {
                    let (open, close) = match kind {
                        QuoteType::SingleQuote => ('\u{2018}', '\u{2019}'),
                        QuoteType::DoubleQuote => ('\u{201C}', '\u{201D}'),
                    };
                    out.push(open);
                    push_inlines(xs, out, depth + 1);
                    out.push(close);
                }
                Inline::Cite(b) => push_inlines(&b.1, out, depth + 1),
                Inline::Link(b) => push_inlines(&b.1, out, depth + 1),
                Inline::Span(b) => push_inlines(&b.1, out, depth + 1),
                Inline::Image(b) => push_inlines(&b.1, out, depth + 1),
            }
        }
    }
    let mut raw = String::new();
    push_inlines(inlines, &mut raw, 0);
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Layout<'_, '_> {
    fn apply_classes(&mut self, attr: &Attr, style: &mut RunStyle) {
        for class in &attr.classes {
            match class.as_str() {
                INSERTION_CLASS => {
                    style.color = INSERTED;
                    style.underline = true;
                }
                DELETION_CLASS => {
                    style.color = DELETED;
                    style.strike = true;
                }
                "smallcaps" => style.caps = true,
                "underline" | "ul" => style.underline = true,
                "mark" => style.bg = Some(MARK),
                "small" => style.scale *= 0.85,
                "kbd" => {
                    style.mono = true;
                    style.bg = Some(PILL);
                    style.scale *= 0.92;
                }
                _ => {}
            }
        }
        if let Some((_, value)) = attr.attributes.iter().find(|(key, _)| key == "style") {
            let css = css::inline_style(value);
            if let Some(bold) = css.bold {
                style.bold = bold;
            }
            if let Some(italic) = css.italic {
                style.italic = italic;
            }
            if let Some(family) = &css.family {
                style.mono = family.mono;
                style.family = self.ts.fonts_mut().resolve_family(&family.names);
            }
            style.underline |= css.underline;
            style.strike |= css.strike;
            if let Some(color) = css.color {
                style.color = color;
            }
            if let Some(bg) = css.background {
                style.bg = Some(bg);
            }
            if let Some(em) = css.emphasis {
                style.emphasis = em;
            }
        }
    }
}

/// Returns the target of a link, or `None` for a link that the PDF must not
/// open, such as `javascript:`.
fn link_target(url: &str) -> Option<LinkTarget> {
    let url = url.trim();
    if let Some(id) = url.strip_prefix('#') {
        return (!id.is_empty()).then(|| LinkTarget::Anchor(id.to_owned()));
    }
    let scheme: String = url
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|prefix| scheme.starts_with(prefix))
        .then(|| LinkTarget::Uri(url.to_owned()))
}

/// One soft-hyphen-delimited chunk inside a greedy-wrapped word.
struct GreedySyllable {
    segs: Vec<Seg>,
    width: f64,
    /// Style for the discretionary hyphen inserted when breaking immediately
    /// after this syllable, or `None` for the final syllable of the word.
    soft_hyphen_style: Option<StyleId>,
}

impl GreedySyllable {
    fn new() -> Self {
        Self {
            segs: Vec::new(),
            width: 0.0,
            soft_hyphen_style: None,
        }
    }

    fn push(&mut self, seg: Seg) {
        self.width += seg.width;
        self.segs.push(seg);
    }
}

/// Wraps pieces greedily into lines of at most `width` points, honoring
/// explicit soft hyphens (`U+00AD`) as discretionary break opportunities.
pub(super) fn wrap(pieces: &[Piece], width: f64, ts: &mut Typeset) -> Vec<Line> {
    wrap_with_soft_hyphens(pieces, width, true, ts)
}

/// Wraps pieces greedily into lines of at most `width` points. When
/// `allow_soft_hyphens` is `true`, explicit soft hyphens (`U+00AD`) act as
/// break opportunities (emitting a discretionary hyphen with `/ActualText`
/// `<FEFF00AD>` when broken) and unused soft hyphens are stripped.
pub(super) fn wrap_with_soft_hyphens(
    pieces: &[Piece],
    width: f64,
    allow_soft_hyphens: bool,
    ts: &mut Typeset,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut line = Line::default();
    let mut word: Vec<GreedySyllable> = Vec::new();
    let mut space: Option<Seg> = None;

    let push_to_cur = |word: &mut Vec<GreedySyllable>, seg: Seg| {
        if word.is_empty() {
            word.push(GreedySyllable::new());
        }
        if let Some(last) = word.last_mut() {
            last.push(seg);
        }
    };

    for piece in pieces {
        match piece {
            Piece::Text(text, style) => {
                let starts_shy = allow_soft_hyphens && text.starts_with('\u{00AD}');
                let ends_shy = allow_soft_hyphens && text.ends_with('\u{00AD}');
                if starts_shy
                    && let Some(last) = word.last_mut()
                    && !last.segs.is_empty()
                    && last.soft_hyphen_style.is_none()
                {
                    last.soft_hyphen_style = Some(*style);
                    word.push(GreedySyllable::new());
                }
                let (clean, soft_offsets) = hyphen::strip_soft_hyphens(text);
                if !clean.is_empty() {
                    if !allow_soft_hyphens || soft_offsets.is_empty() {
                        push_to_cur(&mut word, Seg::text(clean, *style, ts));
                    } else {
                        let mut prev = 0usize;
                        for offset in soft_offsets {
                            if offset <= prev
                                || offset >= clean.len()
                                || !clean.is_char_boundary(offset)
                            {
                                continue;
                            }
                            push_to_cur(
                                &mut word,
                                Seg::text(str_range(&clean, prev, offset).to_owned(), *style, ts),
                            );
                            if let Some(last) = word.last_mut() {
                                last.soft_hyphen_style = Some(*style);
                            }
                            word.push(GreedySyllable::new());
                            prev = offset;
                        }
                        if prev < clean.len() {
                            push_to_cur(
                                &mut word,
                                Seg::text(str_from(&clean, prev).to_owned(), *style, ts),
                            );
                        }
                    }
                }
                if ends_shy
                    && let Some(last) = word.last_mut()
                    && !last.segs.is_empty()
                    && last.soft_hyphen_style.is_none()
                {
                    last.soft_hyphen_style = Some(*style);
                    word.push(GreedySyllable::new());
                }
            }
            Piece::Image(image) => {
                let (w, h) = fit((image.width, image.height), width, image.inline_cap());
                let baseline = image.baseline_at(h);
                push_to_cur(
                    &mut word,
                    Seg {
                        text: String::new(),
                        style: image.style,
                        width: w,
                        raw_width: w,
                        lead_shift: 0.0,
                        extra_advance: 0.0,
                        expandable: false,
                        boxed: Some(SegBox::Image(SegImage {
                            index: image.index,
                            height: h,
                            alt: image.alt.clone(),
                            align: image.align,
                            baseline,
                        })),
                        discretionary_hyphen: false,
                        prefer_cjk_font: false,
                    },
                );
            }
            Piece::Math(math) => push_to_cur(
                &mut word,
                Seg {
                    text: String::new(),
                    style: math.style,
                    width: math.width,
                    raw_width: math.width,
                    lead_shift: 0.0,
                    extra_advance: 0.0,
                    expandable: false,
                    boxed: Some(SegBox::Math(*math)),
                    discretionary_hyphen: false,
                    prefer_cjk_font: false,
                },
            ),
            Piece::Checkbox(kind, style) => {
                push_to_cur(&mut word, Seg::checkbox(*kind, *style, ts));
            }
            Piece::TocPage(text, style, _) => {
                push_to_cur(&mut word, Seg::text(text.clone(), *style, ts));
            }
            Piece::Ruby(ruby) => {
                push_to_cur(
                    &mut word,
                    Seg {
                        text: ruby.base.clone(),
                        style: ruby.style,
                        width: ruby.width,
                        raw_width: ruby.width,
                        lead_shift: 0.0,
                        extra_advance: 0.0,
                        expandable: false,
                        boxed: Some(SegBox::Ruby(ruby.clone())),
                        discretionary_hyphen: false,
                        prefer_cjk_font: false,
                    },
                );
            }
            Piece::Space(style) => {
                place_word(&mut word, &mut space, &mut line, &mut lines, width, ts);
                if !line.segs.is_empty() && space.is_none() {
                    space = Some(Seg::text(" ".to_owned(), *style, ts));
                }
            }
            Piece::Soft => place_word(&mut word, &mut space, &mut line, &mut lines, width, ts),
            Piece::Break => {
                place_word(&mut word, &mut space, &mut line, &mut lines, width, ts);
                line.hard_break_after = true;
                lines.push(std::mem::take(&mut line));
                space = None;
            }
            Piece::Anchor(id) => line.anchors.push(id.clone()),
        }
    }
    place_word(&mut word, &mut space, &mut line, &mut lines, width, ts);
    if !line.segs.is_empty() || !line.anchors.is_empty() {
        lines.push(line);
    }
    lines
}

/// Returns `true` when `c` continues the preceding grapheme cluster and must
/// not be separated onto a new line during a forced break (combining marks,
/// Arabic harakat, Hebrew niqqud, Indic/Thai/Khmer/Myanmar/Tibetan marks,
/// Hangul Jamo, variation selectors, joiners, and emoji modifiers).
fn continues_grapheme_cluster(prev: char, c: char) -> bool {
    let p = u32::from(prev);
    let u = u32::from(c);
    // ZWJ joins the following character into the cluster, and Indic virama /
    // Khmer coeng bind the following consonant into the conjunct.
    if matches!(
        p,
        0x200D
            | 0x094D
            | 0x09CD
            | 0x0A4D
            | 0x0ACD
            | 0x0B4D
            | 0x0BCD
            | 0x0C4D
            | 0x0CCD
            | 0x0D4D
            | 0x0DCA
            | 0x1039
            | 0x17D2
    ) {
        return true;
    }
    // Hangul conjoining Jamo sequences (L + V + T).
    let prev_l = matches!(p, 0x1100..=0x115F | 0xA960..=0xA97C);
    let prev_v = matches!(p, 0x1160..=0x11A7 | 0xD7B0..=0xD7C6);
    let prev_t = matches!(p, 0x11A8..=0x11FF | 0xD7CB..=0xD7FB);
    let prev_lv = (0xAC00..=0xD7A3).contains(&p) && (p - 0xAC00).is_multiple_of(28);
    let prev_lvt = (0xAC00..=0xD7A3).contains(&p) && !(p - 0xAC00).is_multiple_of(28);
    let cur_l = matches!(u, 0x1100..=0x115F | 0xA960..=0xA97C);
    let cur_v = matches!(u, 0x1160..=0x11A7 | 0xD7B0..=0xD7C6);
    let cur_t = matches!(u, 0x11A8..=0x11FF | 0xD7CB..=0xD7FB);
    let cur_s = (0xAC00..=0xD7A3).contains(&u);
    if (prev_l && (cur_l || cur_v || cur_s))
        || ((prev_v || prev_lv) && (cur_v || cur_t))
        || ((prev_t || prev_lvt) && cur_t)
    {
        return true;
    }
    matches!(
        u,
        // Join controls, variation selectors, keycap combining mark, skin tones.
        0x200C..=0x200D
            | 0x20E3
            | 0xFE00..=0xFE0F
            | 0x1F3FB..=0x1F3FF
            | 0xE0100..=0xE01EF
            // Combining Diacritical Marks (General, Extended, Supplement, Symbols, Half).
            | 0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
            // Cyrillic combining marks.
            | 0x0483..=0x0489
            // Hebrew niqqud and cantillation.
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            // Arabic harakat and Quranic annotation marks.
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x08D3..=0x08E1
            | 0x08E3..=0x08FF
            // Syriac, Thaana, N'Ko combining marks.
            | 0x0711
            | 0x0730..=0x074A
            | 0x07A6..=0x07B0
            | 0x07EB..=0x07F3
            // Devanagari and Indic vowel/diacritic/virama marks.
            | 0x0900..=0x0903
            | 0x093A..=0x094F
            | 0x0951..=0x0957
            | 0x0962..=0x0963
            | 0x0981..=0x0983
            | 0x09BC
            | 0x09BE..=0x09C4
            | 0x09C7..=0x09C8
            | 0x09CB..=0x09CD
            | 0x09D7
            | 0x09E2..=0x09E3
            | 0x0A01..=0x0A03
            | 0x0A3C
            | 0x0A3E..=0x0A4D
            | 0x0A51
            | 0x0A70..=0x0A71
            | 0x0A75
            | 0x0A81..=0x0A83
            | 0x0ABC
            | 0x0ABE..=0x0ACD
            | 0x0AE2..=0x0AE3
            | 0x0B01..=0x0B03
            | 0x0B3C
            | 0x0B3E..=0x0B4D
            | 0x0B55..=0x0B57
            | 0x0B62..=0x0B63
            | 0x0B82
            | 0x0BBE..=0x0BCD
            | 0x0BD7
            | 0x0C00..=0x0C04
            | 0x0C3C
            | 0x0C3E..=0x0C4D
            | 0x0C55..=0x0C56
            | 0x0C62..=0x0C63
            | 0x0C81..=0x0C83
            | 0x0CBC
            | 0x0CBE..=0x0CCD
            | 0x0CD5..=0x0CD6
            | 0x0CE2..=0x0CE3
            | 0x0D00..=0x0D03
            | 0x0D3B..=0x0D3C
            | 0x0D3E..=0x0D4D
            | 0x0D57
            | 0x0D62..=0x0D63
            | 0x0D81..=0x0D83
            | 0x0DCA
            | 0x0DCF..=0x0DDF
            | 0x0DF2..=0x0DF3
            // Thai and Lao combining vowel and tone marks.
            | 0x0E31
            | 0x0E33..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x0EB1
            | 0x0EB3..=0x0EBC
            | 0x0EC8..=0x0ECD
            // Tibetan marks.
            | 0x0F18..=0x0F19
            | 0x0F35
            | 0x0F37
            | 0x0F39
            | 0x0F3E..=0x0F3F
            | 0x0F71..=0x0F84
            | 0x0F86..=0x0F87
            | 0x0F8D..=0x0FBC
            // Myanmar marks.
            | 0x102B..=0x103E
            | 0x1056..=0x1059
            | 0x105E..=0x1060
            | 0x1062..=0x1064
            | 0x1067..=0x106D
            | 0x1071..=0x1074
            | 0x1082..=0x108D
            | 0x108F
            | 0x109A..=0x109D
            // Khmer marks.
            | 0x17B4..=0x17D3
            | 0x17DD
            // Kana voicing marks.
            | 0x3099..=0x309A
    )
}

/// Splits `text` into grapheme-safe slices so forced line breaks never detach
/// combining marks or joiners from their base character.
pub(super) fn grapheme_clusters(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut chars = text.char_indices();
    let Some((mut start, mut prev)) = chars.next() else {
        return out;
    };
    for (idx, c) in chars {
        if !continues_grapheme_cluster(prev, c) {
            if let Some(slice) = text.get(start..idx) {
                out.push(slice);
            }
            start = idx;
        }
        prev = c;
    }
    if let Some(tail) = text.get(start..) {
        out.push(tail);
    }
    out
}

/// Appends a 16-bit glyph ID as 4 uppercase hex characters without format overhead.
fn push_hex_gid(out: &mut String, gid: u16) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push(char::from(HEX[usize::from((gid >> 12) & 0xF)]));
    out.push(char::from(HEX[usize::from((gid >> 8) & 0xF)]));
    out.push(char::from(HEX[usize::from((gid >> 4) & 0xF)]));
    out.push(char::from(HEX[usize::from(gid & 0xF)]));
}

/// Appends a PDF `Tc` character-spacing number rounded to 4 decimal places,
/// trimming trailing zeros so streams stay compact and deterministic.
fn push_tc_num(out: &mut String, value: f64) {
    let scaled = (value * 10_000.0).round() as i64;
    if scaled == 0 {
        out.push('0');
        return;
    }
    if scaled < 0 {
        out.push('-');
    }
    let abs = scaled.unsigned_abs();
    let int_part = abs / 10_000;
    let frac = abs % 10_000;
    push_i64(out, int_part as i64);
    if frac == 0 {
        return;
    }
    out.push('.');
    let digits = [
        (frac / 1000) as u8,
        ((frac / 100) % 10) as u8,
        ((frac / 10) % 10) as u8,
        (frac % 10) as u8,
    ];
    let mut len = 4usize;
    while len > 0 && digits[len - 1] == 0 {
        len -= 1;
    }
    for &d in &digits[..len] {
        out.push(char::from(b'0' + d));
    }
}

fn is_numeric_token(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 32 {
        return false;
    }
    let mut has_digit = false;
    for c in trimmed.chars() {
        if c.is_ascii_digit() {
            has_digit = true;
        } else if !matches!(
            c,
            '+' | '-' | '−' | '±' | '.' | ',' | '%' | '‰' | '$' | '€' | '£' | '¥' | '₩' | '°'
        ) {
            return false;
        }
    }
    has_digit
}

fn push_char_broken_segs(
    segs: Vec<Seg>,
    line: &mut Line,
    lines: &mut Vec<Line>,
    width: f64,
    ts: &mut Typeset,
) {
    for mut seg in segs {
        if seg.boxed.is_some() {
            seg.width = seg.width.min(width.max(0.01));
            if !line.segs.is_empty() && line.width + seg.width > width + 0.01 {
                line.join_without_space = true;
                lines.push(std::mem::take(line));
            }
            line.push(seg);
            continue;
        }
        // Never break inside a numeric value (e.g. `0.871`, `+0.055`, `12,320`).
        if is_numeric_token(&seg.text) {
            if !line.segs.is_empty() && line.width + seg.width > width + 0.01 {
                line.join_without_space = true;
                lines.push(std::mem::take(line));
            }
            line.push(seg);
            continue;
        }
        let mut chunk = String::new();
        let mut chunk_width = 0.0f64;
        let mut chunk_clusters = 0usize;
        for cluster in grapheme_clusters(&seg.text) {
            let cluster_width = if cluster.len() <= 64 {
                ts.measure(cluster, seg.style)
            } else {
                ts.measure_uncached(cluster, seg.style)
            };
            if (!line.segs.is_empty() || !chunk.is_empty())
                && line.width + chunk_width + cluster_width > width + 0.01
            {
                if !chunk.is_empty() {
                    let exact_width = if chunk_clusters > 1 {
                        ts.measure_uncached(&chunk, seg.style)
                    } else {
                        chunk_width
                    };
                    line.push(Seg {
                        text: std::mem::take(&mut chunk),
                        style: seg.style,
                        width: exact_width,
                        raw_width: exact_width,
                        lead_shift: 0.0,
                        extra_advance: 0.0,
                        expandable: seg.expandable,
                        boxed: None,
                        discretionary_hyphen: false,
                        prefer_cjk_font: seg.prefer_cjk_font,
                    });
                }
                line.join_without_space = true;
                lines.push(std::mem::take(line));
                chunk.push_str(cluster);
                chunk_width = cluster_width;
                chunk_clusters = 1;
            } else {
                chunk.push_str(cluster);
                chunk_width += cluster_width;
                chunk_clusters += 1;
            }
        }
        if !chunk.is_empty() {
            let exact_width = if chunk_clusters > 1 {
                ts.measure_uncached(&chunk, seg.style)
            } else {
                chunk_width
            };
            line.push(Seg {
                text: chunk,
                style: seg.style,
                width: exact_width,
                raw_width: exact_width,
                lead_shift: 0.0,
                extra_advance: 0.0,
                expandable: seg.expandable,
                boxed: None,
                discretionary_hyphen: false,
                prefer_cjk_font: seg.prefer_cjk_font,
            });
        }
    }
}

fn place_word(
    word: &mut Vec<GreedySyllable>,
    space: &mut Option<Seg>,
    line: &mut Line,
    lines: &mut Vec<Line>,
    width: f64,
    ts: &mut Typeset,
) {
    while word.last().is_some_and(|s| s.segs.is_empty()) {
        word.pop();
    }
    if let Some(last) = word.last_mut() {
        last.soft_hyphen_style = None;
    }
    if word.is_empty() {
        return;
    }
    let word_width: f64 = word.iter().map(|s| s.width).sum();
    let space_width = if line.segs.is_empty() {
        0.0
    } else {
        space.as_ref().map_or(0.0, |seg| seg.width)
    };
    if word.len() == 1 || line.width + space_width + word_width <= width + 0.01 {
        if !line.segs.is_empty() && line.width + space_width + word_width > width + 0.01 {
            line.join_without_space = space.is_none();
            lines.push(std::mem::take(line));
            *space = None;
        }
        if let Some(seg) = space.take()
            && !line.segs.is_empty()
        {
            line.push(seg);
        }
        if line.segs.is_empty() && word_width > width + 0.01 {
            for syl in word.drain(..) {
                push_char_broken_segs(syl.segs, line, lines, width, ts);
            }
            return;
        }
        for syl in word.drain(..) {
            for seg in syl.segs {
                line.push(seg);
            }
        }
        return;
    }

    // Multi-syllable word (with explicit soft hyphens) that does not fit whole
    // on the current line: greedily pack syllables + discretionary hyphen.
    let mut pending = std::mem::take(word);
    let mut suffix_w = vec![0.0f64; pending.len() + 1];
    let mut acc_suffix = 0.0f64;
    for (syl, slot) in pending.iter().zip(&mut suffix_w).rev() {
        acc_suffix += syl.width;
        *slot = acc_suffix;
    }
    let mut idx = 0usize;
    while idx < pending.len() {
        let lead_space_w = if line.segs.is_empty() {
            0.0
        } else {
            space.as_ref().map_or(0.0, |seg| seg.width)
        };
        let rem_w = suffix_w.get(idx).copied().unwrap_or(0.0);
        if line.width + lead_space_w + rem_w <= width + 0.01 {
            if let Some(seg) = space.take()
                && !line.segs.is_empty()
            {
                line.push(seg);
            }
            for syl in pending.drain(idx..) {
                for seg in syl.segs {
                    line.push(seg);
                }
            }
            return;
        }

        let mut best_k: Option<(usize, StyleId)> = None;
        let mut acc_w = line.width + lead_space_w;
        for (k, syl) in pending.iter().enumerate().skip(idx) {
            if k + 1 >= pending.len() {
                break;
            }
            acc_w += syl.width;
            if let Some(hyph_style) = syl.soft_hyphen_style {
                let hyph_w = ts.measure("-", hyph_style);
                if acc_w + hyph_w <= width + 0.01 {
                    best_k = Some((k, hyph_style));
                } else {
                    break;
                }
            }
        }

        if let Some((k, hyph_style)) = best_k {
            if let Some(seg) = space.take()
                && !line.segs.is_empty()
            {
                line.push(seg);
            }
            if let Some(slice) = pending.get_mut(idx..=k) {
                for syl in slice {
                    for seg in syl.segs.drain(..) {
                        line.push(seg);
                    }
                }
            }
            line.push(Seg::discretionary_hyphen(hyph_style, ts));
            line.join_without_space = true;
            lines.push(std::mem::take(line));
            *space = None;
            idx = k + 1;
            continue;
        }

        if !line.segs.is_empty() {
            line.join_without_space = space.is_none();
            lines.push(std::mem::take(line));
            *space = None;
            continue;
        }

        // Single syllable (plus any hyphen) exceeds `width` on an empty line.
        let Some(cur_syl) = pending.get_mut(idx) else {
            break;
        };
        let hyph_style = cur_syl.soft_hyphen_style;
        let segs = std::mem::take(&mut cur_syl.segs);
        push_char_broken_segs(segs, line, lines, width, ts);
        idx += 1;
        if let Some(next_syl) = pending.get(idx)
            && let Some(hs) = hyph_style
        {
            let next_rem_w = suffix_w.get(idx).copied().unwrap_or(0.0);
            let next_fits = line.width + next_rem_w <= width + 0.01
                || next_syl.soft_hyphen_style.is_some_and(|nhs| {
                    line.width + next_syl.width + ts.measure("-", nhs) <= width + 0.01
                });
            if !next_fits {
                let hyph_w = ts.measure("-", hs);
                if line.width + hyph_w <= width + 0.01 {
                    line.push(Seg::discretionary_hyphen(hs, ts));
                }
                lines.push(std::mem::take(line));
            }
        }
    }
}

pub(super) fn widest_word(pieces: &[Piece], ts: &mut Typeset) -> f64 {
    let mut widest = 0.0f64;
    let mut current = 0.0;
    for piece in pieces {
        match piece {
            Piece::Text(text, style) => current += ts.measure(text, *style),
            Piece::Image(image) => {
                let scale = (image.inline_cap() / image.height.max(0.01)).min(1.0);
                current += image.width * scale;
            }
            Piece::Math(math) => current += math.width,
            Piece::Checkbox(_, style) => {
                current += Checkbox::advance(ts.style(*style).font_size());
            }
            Piece::Ruby(ruby) => current += ruby.width,
            Piece::TocPage(text, style, _) => current += ts.measure(text, *style),
            Piece::Space(_) | Piece::Break | Piece::Soft => {
                widest = widest.max(current);
                current = 0.0;
            }
            Piece::Anchor(_) => {}
        }
    }
    widest.max(current)
}

const MAX_TABLE_COLUMNS: usize = 512;

struct BuiltTableFlows {
    flows: Vec<(bool, Vec<CellFlow>, Vec<SpannedGap>)>,
    columns: usize,
    truncated_columns: bool,
    natural: Vec<f64>,
    minimum: Vec<f64>,
    spanned_metrics: Vec<(usize, usize, f64, f64)>,
}

fn collect_table_sections(table: &Table) -> Vec<Vec<(&Row, bool)>> {
    let mut sections: Vec<Vec<(&Row, bool)>> = Vec::new();
    if !table.head.rows.is_empty() {
        sections.push(table.head.rows.iter().map(|row| (row, true)).collect());
    }
    for body in &table.bodies {
        let mut sec: Vec<(&Row, bool)> = Vec::with_capacity(body.head.len() + body.body.len());
        sec.extend(body.head.iter().map(|row| (row, true)));
        sec.extend(body.body.iter().map(|row| (row, false)));
        if !sec.is_empty() {
            sections.push(sec);
        }
    }
    if !table.foot.rows.is_empty() {
        sections.push(table.foot.rows.iter().map(|row| (row, false)).collect());
    }
    sections
}

fn estimate_table_columns(table: &Table, sections: &[Vec<(&Row, bool)>]) -> usize {
    sections
        .iter()
        .flat_map(|sec| sec.iter())
        .map(|(row, _)| {
            row.cells
                .iter()
                .map(|c| usize::try_from(c.col_span.max(1)).unwrap_or(1))
                .sum::<usize>()
        })
        .chain([table.col_specs.len()])
        .max()
        .unwrap_or(0)
        .min(MAX_TABLE_COLUMNS)
}

/// Distributes `col_span > 1` cell natural and minimum widths across their
/// spanned columns (CSS Tables Level 3 §4.2), ascending by span length so
/// narrower column groups settle before wider banner spans.
fn distribute_spanned_widths(
    spanned: &[(usize, usize, f64, f64)],
    natural: &mut [f64],
    minimum: &mut [f64],
    cell_pad_2x: f64,
) {
    if spanned.is_empty() || natural.is_empty() {
        return;
    }
    let mut ordered = spanned.to_vec();
    ordered.sort_by_key(|&(_, span, _, _)| span);
    for (col, span, cell_nat, cell_min) in ordered {
        if span <= 1 || col >= natural.len() {
            continue;
        }
        let end = (col + span).min(natural.len());
        let actual_span = end - col;
        if actual_span <= 1 {
            continue;
        }
        let internal_pad = (actual_span - 1) as f64 * cell_pad_2x;
        let need_min = (cell_min - internal_pad).max(0.0);
        let cur_min: f64 = minimum.get(col..end).unwrap_or(&[]).iter().sum();
        if cur_min + 1e-4 < need_min {
            let deficit = need_min - cur_min;
            let weight_sum: f64 = natural.get(col..end).unwrap_or(&[]).iter().sum();
            for k in col..end {
                let share = if weight_sum > 1e-4 {
                    natural.get(k).copied().unwrap_or(0.0) / weight_sum
                } else {
                    1.0 / actual_span as f64
                };
                if let Some(m) = minimum.get_mut(k) {
                    *m += deficit * share;
                }
                if let Some(n) = natural.get_mut(k) {
                    let m_val = minimum.get(k).copied().unwrap_or(0.0);
                    *n = n.max(m_val);
                }
            }
        }
        let need_nat = (cell_nat - internal_pad).max(0.0);
        let cur_nat: f64 = natural.get(col..end).unwrap_or(&[]).iter().sum();
        if cur_nat + 1e-4 < need_nat {
            let deficit = need_nat - cur_nat;
            for k in col..end {
                let share = if cur_nat > 1e-4 {
                    natural.get(k).copied().unwrap_or(0.0) / cur_nat
                } else {
                    1.0 / actual_span as f64
                };
                if let Some(n) = natural.get_mut(k) {
                    *n += deficit * share;
                }
            }
        }
    }
}

/// Chooses compact horizontal padding and (when needed) a readable font size
/// floor for wide portrait tables so dense business/academic tables with merged
/// headers fit cleanly without requiring landscape orientation.
fn select_table_density(
    columns: usize,
    minimum: &[f64],
    available: f64,
    base_size: f64,
    base_pad: f64,
) -> (f64, f64) {
    if columns <= 1 || columns > 24 || available <= 0.0 || !available.is_finite() {
        return (base_size, base_pad);
    }
    let min_content: f64 = minimum.iter().sum();
    let min_total_base = min_content + 2.0 * base_pad * columns as f64;
    let per_col = available / columns as f64;
    if min_total_base <= available + 0.5 && per_col >= base_size * 2.5 {
        return (base_size, base_pad);
    }
    let compact_pad = ((available - min_content) / (2.0 * columns as f64)).clamp(1.75, base_pad);
    let min_total_pad = min_content + 2.0 * compact_pad * columns as f64;
    if min_total_pad <= available + 0.5 && per_col >= base_size * 2.5 {
        return (base_size, compact_pad);
    }
    let avail_content = (available - 2.0 * compact_pad * columns as f64).max(1.0);
    let scale_for_min = if min_content > avail_content {
        avail_content / min_content
    } else {
        1.0
    };
    let scale_for_col = per_col / (base_size * 2.5);
    let target_scale = scale_for_min.min(scale_for_col).clamp(0.70, 1.0);
    let eff_size = base_size * target_scale;
    let scaled_min_total = min_content * target_scale + 2.0 * compact_pad * columns as f64;
    if target_scale < 0.98 && scaled_min_total <= available * 1.04 && per_col >= eff_size * 2.1 {
        (eff_size, compact_pad)
    } else {
        (base_size, base_pad)
    }
}

/// Partitions an ultra-wide table into horizontal column bands, preferring
/// column-span-safe cuts so merged column groups stay intact while still
/// handling full-width banner spans cleanly.
fn plan_table_bands(
    columns: usize,
    minimum: &[f64],
    flows: &[(bool, Vec<CellFlow>, Vec<SpannedGap>)],
    available: f64,
    pad: f64,
    size: f64,
) -> Vec<Range<usize>> {
    if columns == 0 {
        return Vec::new();
    }
    // A boundary `c` in `1..columns` is span-safe when no non-banner cell crosses it.
    let mut span_safe = vec![true; columns + 1];
    for (_, cells, _) in flows {
        for cell in cells {
            if cell.col_span > 1 && !(cell.col == 0 && cell.col_span == columns) {
                let end = (cell.col + cell.col_span).min(columns);
                for slot in span_safe.get_mut(cell.col + 1..end).unwrap_or(&mut []) {
                    *slot = false;
                }
            }
        }
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < columns {
        let mut end = start;
        let mut used = 0.0f64;
        while let Some(&min_w) = minimum.get(end) {
            let col_need = (min_w + 2.0 * pad).max(size * 3.0);
            if end > start && used + col_need > available {
                break;
            }
            used += col_need;
            end += 1;
        }
        if end == start {
            end = (start + 1).min(columns);
        }
        if end < columns && !span_safe.get(end).copied().unwrap_or(true) {
            // Pull back to the nearest span-safe cut if it keeps at least 45% width.
            let mut candidate = end;
            let mut width_at_candidate = used;
            while candidate > start + 1 {
                candidate -= 1;
                let dropped = minimum
                    .get(candidate)
                    .map_or(size * 3.0, |&m| (m + 2.0 * pad).max(size * 3.0));
                width_at_candidate -= dropped;
                if span_safe.get(candidate).copied().unwrap_or(false)
                    && width_at_candidate >= available * 0.45
                {
                    end = candidate;
                    break;
                }
            }
        }
        out.push(start..end);
        start = end;
    }
    out
}

/// Gives each column a width. Relative widths from the table come first.
/// Else each column gets its longest word and shares the rest of the width
/// in proportion to its natural width. When a width is not a finite,
/// non-negative number, all columns get the same width.
fn column_widths(
    table: &Table,
    natural: &[f64],
    minimum: &[f64],
    available: f64,
    padding: f64,
) -> Vec<f64> {
    let widths = shared_widths(table, natural, minimum, available, padding);
    if widths
        .iter()
        .all(|width| width.is_finite() && *width >= 0.0)
    {
        widths
    } else {
        vec![available / natural.len().max(1) as f64; natural.len()]
    }
}

fn init_section_numbers(number_offset: &[i64]) -> Vec<i64> {
    if !number_offset.iter().any(|&v| v != 0) {
        return Vec::new();
    }
    let mut out = number_offset.to_vec();
    while out.last() == Some(&0) {
        out.pop();
    }
    out
}

fn shared_widths_slice(natural: &[f64], minimum: &[f64], available: f64, padding: f64) -> Vec<f64> {
    let columns = natural.len();
    if columns == 0 {
        return Vec::new();
    }
    let natural: Vec<f64> = natural.iter().map(|width| width + padding).collect();
    let minimum: Vec<f64> = minimum
        .iter()
        .zip(&natural)
        .map(|(width, limit)| (width + padding).min(*limit))
        .collect();
    let natural_total: f64 = natural.iter().sum();
    let minimum_total: f64 = minimum.iter().sum();
    let widths = if natural_total <= available && natural_total > 0.0 {
        let extra = available - natural_total;
        natural
            .iter()
            .map(|width| width + extra * width / natural_total)
            .collect()
    } else if minimum_total <= available && minimum_total > 0.0 {
        let extra = available - minimum_total;
        let spread: f64 = natural.iter().zip(&minimum).map(|(n, m)| n - m).sum();
        natural
            .iter()
            .zip(&minimum)
            .map(|(n, m)| {
                if spread > 0.0 {
                    m + extra * (n - m) / spread
                } else {
                    m + extra / columns as f64
                }
            })
            .collect()
    } else if minimum_total > 0.0 {
        minimum
            .iter()
            .map(|width| available * width / minimum_total)
            .collect()
    } else {
        vec![available / columns as f64; columns]
    };
    if widths
        .iter()
        .all(|width| width.is_finite() && *width >= 0.0)
    {
        widths
    } else {
        vec![available / columns as f64; columns]
    }
}

fn shared_widths(
    table: &Table,
    natural: &[f64],
    minimum: &[f64],
    available: f64,
    padding: f64,
) -> Vec<f64> {
    let columns = natural.len();
    // Relative widths apply only when each column has a valid one, so a
    // missing or invalid spec never moves a width to another column.
    let relative: Option<Vec<f64>> = (table.col_specs.len() == columns)
        .then(|| {
            table
                .col_specs
                .iter()
                .map(|spec| match spec.width {
                    ColWidth::ColWidth(fraction) if fraction.is_finite() && fraction > 0.0 => {
                        Some(fraction)
                    }
                    _ => None,
                })
                .collect()
        })
        .flatten();
    if let Some(relative) = relative {
        let total: f64 = relative.iter().sum();
        let scale = if total > 1.0 {
            available / total
        } else {
            available
        };
        let mut out: Vec<f64> = relative.iter().map(|fraction| fraction * scale).collect();
        let alloc_total: f64 = out.iter().sum();
        let min_req: Vec<f64> = minimum.iter().map(|m| m + padding).collect();
        let min_req_total: f64 = min_req.iter().sum();
        if min_req_total <= alloc_total + 0.5 {
            let deficit: f64 = out
                .iter()
                .zip(&min_req)
                .map(|(w, m)| (m - w).max(0.0))
                .sum();
            let surplus: f64 = out
                .iter()
                .zip(&min_req)
                .map(|(w, m)| (w - m).max(0.0))
                .sum();
            if deficit > 0.5 && surplus >= deficit {
                let take_ratio = deficit / surplus;
                for (w, &m) in out.iter_mut().zip(&min_req) {
                    if *w < m {
                        *w = m;
                    } else if *w > m {
                        *w -= (*w - m) * take_ratio;
                    }
                }
            }
        } else if min_req_total <= available + 0.5 {
            // Explicit relative widths summing below 1.0 (e.g. Pandoc grid
            // tables inside a narrow two-column layout) can leave columns
            // narrower than their unbreakable numeric tokens even when the
            // available width fits every column's minimum comfortably.
            for (w, &m) in out.iter_mut().zip(&min_req) {
                if *w < m {
                    *w = m;
                }
            }
            let new_total: f64 = out.iter().sum();
            if new_total > available + 0.5 {
                let excess = new_total - available;
                let surplus: f64 = out
                    .iter()
                    .zip(&min_req)
                    .map(|(w, m)| (w - m).max(0.0))
                    .sum();
                if surplus > 0.5 {
                    let take_ratio = (excess / surplus).min(1.0);
                    for (w, &m) in out.iter_mut().zip(&min_req) {
                        if *w > m {
                            *w -= (*w - m) * take_ratio;
                        }
                    }
                }
            }
        }
        return out;
    }
    let natural: Vec<f64> = natural.iter().map(|width| width + padding).collect();
    let minimum: Vec<f64> = minimum
        .iter()
        .zip(&natural)
        .map(|(width, limit)| (width + padding).min(*limit))
        .collect();
    let natural_total: f64 = natural.iter().sum();
    let minimum_total: f64 = minimum.iter().sum();
    if natural_total <= available {
        let extra = available - natural_total;
        return natural
            .iter()
            .map(|width| width + extra * width / natural_total)
            .collect();
    }
    if minimum_total <= available {
        let extra = available - minimum_total;
        let spread: f64 = natural.iter().zip(&minimum).map(|(n, m)| n - m).sum();
        return natural
            .iter()
            .zip(&minimum)
            .map(|(n, m)| {
                if spread > 0.0 {
                    m + extra * (n - m) / spread
                } else {
                    m + extra / columns as f64
                }
            })
            .collect();
    }
    minimum
        .iter()
        .map(|width| available * width / minimum_total)
        .collect()
}

fn indent(x: f64, w: f64, by: f64) -> (f64, f64) {
    if w - by < MIN_WIDTH {
        (x, w)
    } else {
        (x + by, w - by)
    }
}

fn ordered_markers(attributes: &ListAttributes, count: usize) -> Vec<String> {
    (0..count)
        .map(|index| {
            let number = attributes.start.saturating_add(index as i64);
            let label = match attributes.style {
                ListNumberStyle::LowerAlpha => alpha(number).to_lowercase(),
                ListNumberStyle::UpperAlpha => alpha(number),
                ListNumberStyle::LowerRoman => roman(number).to_lowercase(),
                ListNumberStyle::UpperRoman => roman(number),
                ListNumberStyle::DefaultStyle
                | ListNumberStyle::Example
                | ListNumberStyle::Decimal => number.to_string(),
            };
            match attributes.delim {
                ListNumberDelim::OneParen => cat2(&label, ")"),
                ListNumberDelim::TwoParens => cat3("(", &label, ")"),
                ListNumberDelim::Period | ListNumberDelim::DefaultDelim => cat2(&label, "."),
            }
        })
        .collect()
}

fn alpha(number: i64) -> String {
    if number < 1 {
        return number.to_string();
    }
    let mut number = number;
    let mut letters = Vec::new();
    while number > 0 {
        number -= 1;
        letters.push(b'A' + (number % 26) as u8);
        number /= 26;
    }
    letters.reverse();
    String::from_utf8(letters).unwrap_or_default()
}

fn roman(number: i64) -> String {
    if !(1..4000).contains(&number) {
        return number.to_string();
    }
    const VALS: [u16; 13] = [1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1];
    const SYMS: &str = "M CM D CD C XC L XL X IX V IV I";
    let mut number = number;
    let mut out = String::new();
    for (&value, letters) in VALS.iter().zip(SYMS.split(' ')) {
        let value = i64::from(value);
        while number >= value {
            out.push_str(letters);
            number -= value;
        }
    }
    out
}

fn callout_colors(kind: &CalloutKind) -> (Rgb, Rgb) {
    const BLUE: (Rgb, Rgb) = ([0.16, 0.45, 0.85], [0.93, 0.96, 1.0]);
    const GREEN: (Rgb, Rgb) = ([0.15, 0.58, 0.33], [0.93, 0.98, 0.94]);
    const AMBER: (Rgb, Rgb) = ([0.86, 0.58, 0.08], [1.0, 0.97, 0.9]);
    const RED: (Rgb, Rgb) = ([0.8, 0.2, 0.2], [1.0, 0.94, 0.94]);
    const PURPLE: (Rgb, Rgb) = ([0.5, 0.3, 0.8], [0.96, 0.94, 1.0]);
    const GRAY: (Rgb, Rgb) = ([0.5, 0.53, 0.58], [0.96, 0.96, 0.97]);
    match kind {
        CalloutKind::Note | CalloutKind::Info | CalloutKind::Todo | CalloutKind::Custom(_) => BLUE,
        CalloutKind::Tip | CalloutKind::Success => GREEN,
        CalloutKind::Warning | CalloutKind::Question => AMBER,
        CalloutKind::Danger | CalloutKind::Caution | CalloutKind::Failure | CalloutKind::Bug => RED,
        CalloutKind::Abstract | CalloutKind::Example | CalloutKind::Important => PURPLE,
        CalloutKind::Quote => GRAY,
    }
}

/// Checks whether a bullet-list item starts with a task checkbox
/// (`☐`, `☑`, or `☒`) followed by end-of-text or a space.
///
/// Returns the checkbox kind, any remaining text of the first `Str` after
/// trimming one leading space, the remaining inlines of the first block, and
/// whether that block is `Block::Plain`.
fn split_task_item(item: &[Block]) -> Option<(Checkbox, &str, &[Inline], bool)> {
    let (inlines, is_plain) = match item.first()? {
        Block::Plain(inlines) => (inlines.as_slice(), true),
        Block::Para(inlines) => (inlines.as_slice(), false),
        _ => return None,
    };
    let Inline::Str(first) = inlines.first()? else {
        return None;
    };
    let mut chars = first.chars();
    let checkbox = Checkbox::from_char(chars.next()?)?;
    let rest_str = chars.as_str();
    if rest_str.is_empty() {
        let rest_inlines = match inlines.get(1) {
            None => inlines.get(1..).unwrap_or(&[]),
            Some(Inline::Space | Inline::SoftBreak) => inlines.get(2..).unwrap_or(&[]),
            Some(_) => return None,
        };
        Some((checkbox, "", rest_inlines, is_plain))
    } else if let Some(after_space) = rest_str.strip_prefix(' ') {
        Some((
            checkbox,
            after_space,
            inlines.get(1..).unwrap_or(&[]),
            is_plain,
        ))
    } else {
        None
    }
}

/// Returns `true` when `block` is a `Div` with the `column` class.
fn is_column_div(block: &Block) -> bool {
    matches!(block, Block::Div(b) if b.0.classes.iter().any(|class| class == "column"))
}

fn parse_non_negative_points(value: &str) -> Option<f64> {
    parse_points(value).filter(|pts| pts.is_finite() && *pts >= 0.0)
}

/// Parses box and text styling from a `Div`'s `style` and direct attributes.
#[cfg(test)]
fn div_style(attr: &Attr) -> DivStyle {
    div_style_with_base(BoxRule::default(), attr, 11.0)
}

/// Resolves box, flexbox, pagination, and text styling for a `Div` by
/// starting from a stylesheet [`BoxRule`] and overlaying direct attributes
/// and inline `style="..."` declarations.
fn div_style_with_base(mut rule: BoxRule, attr: &Attr, body_size: f64) -> DivStyle {
    let mut decls: Vec<(String, String)> = Vec::new();
    for (key, value) in &attr.attributes {
        let lower = key.to_ascii_lowercase();
        match lower.as_str() {
            "style" => decls.extend(css::declarations(value)),
            "dir" => decls.push(("direction".to_owned(), value.to_string())),
            "color" | "background" | "background-color" | "border" | "border-color"
            | "border-width" | "padding" | "border-radius" | "width" | "gap" | "column-gap"
            | "row-gap" => {
                decls.push((lower.into_string(), value.to_string()));
            }
            _ => {}
        }
    }
    if !decls.is_empty() {
        css::parse_box_declarations(&decls, &mut rule);
    }
    DivStyle {
        fill: rule.fill.flatten(),
        border: rule.resolved_border(CODE_BORDER),
        border_radius: rule.border_radius.unwrap_or(0.0).clamp(0.0, 36.0),
        pad_y: rule.pad_y,
        pad_x: rule.pad_x,
        margin_top: rule.margin_top.map(|sz| sz.resolve(body_size)),
        margin_bottom: rule.margin_bottom.map(|sz| sz.resolve(body_size)),
        text: DivTextStyle {
            color: rule.color,
            bold: rule.bold,
            italic: rule.italic,
            family: rule.family,
            underline: rule.underline,
            strike: rule.strike,
        },
        display: rule.display,
        flex_direction: rule.flex_direction.unwrap_or_default(),
        flex_wrap: rule.flex_wrap.unwrap_or_default(),
        column_gap: rule.column_gap,
        row_gap: rule.row_gap,
        justify_content: rule.justify_content.unwrap_or_default(),
        align_items: rule.align_items.unwrap_or_default(),
        flex_grow: rule.flex_grow.unwrap_or(0.0),
        flex_shrink: rule.flex_shrink.unwrap_or(1.0),
        flex_basis: rule.flex_basis,
        width: rule.width,
        min_width: rule.min_width,
        string_set: rule.string_set,
        direction: rule.direction,
        page: rule.page,
    }
}

/// Reads the optional `gap` or `column-gap` attribute (or inline CSS) on a
/// `.columns` div, defaulting to [`DEFAULT_COLUMN_GAP`].
fn column_gap(attr: &Attr) -> f64 {
    let mut found: Option<f64> = None;
    for (key, value) in &attr.attributes {
        match key.to_ascii_lowercase().as_str() {
            "gap" | "column-gap" => {
                if let Some(pts) = parse_non_negative_points(value) {
                    found = Some(pts);
                }
            }
            "style" => {
                for decl in value.split(';') {
                    let Some((name, val)) = decl.split_once(':') else {
                        continue;
                    };
                    let val = val.trim().trim_end_matches("!important").trim();
                    if matches!(
                        name.trim().to_ascii_lowercase().as_str(),
                        "gap" | "column-gap"
                    ) && let Some(pts) = parse_non_negative_points(val)
                    {
                        found = Some(pts);
                    }
                }
            }
            _ => {}
        }
    }
    found.unwrap_or(DEFAULT_COLUMN_GAP)
}

/// Parses a `.column` div's `width` attribute (or inline `style="width: ..."`).
/// Returns a positive finite fraction of `available`, or `None` when omitted
/// or invalid (`0%`, negative, NaN, infinite, non-numeric).
fn column_width_spec(attr: &Attr, available: f64) -> Option<f64> {
    let mut raw: Option<&str> = None;
    for (key, value) in &attr.attributes {
        if key.eq_ignore_ascii_case("width") {
            raw = Some(value.as_str());
        } else if raw.is_none() && key.eq_ignore_ascii_case("style") {
            for decl in value.split(';') {
                let Some((name, val)) = decl.split_once(':') else {
                    continue;
                };
                if name.trim().eq_ignore_ascii_case("width") {
                    raw = Some(val.trim().trim_end_matches("!important").trim());
                }
            }
        }
    }
    let raw = raw?.trim();
    if let Some(percent) = raw.strip_suffix('%') {
        let value: f64 = percent.trim().parse().ok()?;
        return (value.is_finite() && value > 0.0).then_some(value / 100.0);
    }
    if let Ok(value) = raw.parse::<f64>() {
        if value.is_finite() && value > 0.0 && value <= 1.0 {
            return Some(value);
        }
        return None;
    }
    let pts = parse_points(raw).filter(|pts| pts.is_finite() && *pts > 0.0)?;
    (available.is_finite() && available > 0.0).then_some(pts / available)
}

/// Normalizes non-negative finite weights to fractions summing to `1.0`
/// without overflowing intermediate sums or products even for `1e308`-scale
/// weights.
fn normalize_weights(weights: &[f64]) -> Option<Vec<f64>> {
    let max_w = weights
        .iter()
        .copied()
        .filter(|w| w.is_finite() && *w > 0.0)
        .fold(0.0f64, f64::max);
    if !(max_w.is_finite() && max_w > 0.0) {
        return None;
    }
    let scaled: Vec<f64> = weights
        .iter()
        .map(|&w| {
            if w.is_finite() && w > 0.0 {
                w / max_w
            } else {
                0.0
            }
        })
        .collect();
    let sum: f64 = scaled.iter().sum();
    if !(sum.is_finite() && sum > 0.0) {
        return None;
    }
    Some(scaled.into_iter().map(|w| w / sum).collect())
}

/// Resolves column width specifications into positive finite widths summing
/// to `available`, with each column clamped to at least `min_w`.
fn resolve_column_widths(specs: &[Option<f64>], available: f64, min_w: f64) -> Vec<f64> {
    let n = specs.len();
    if n == 0 {
        return Vec::new();
    }
    let equal = || vec![available / n as f64; n];
    if !available.is_finite() || available <= 0.0 {
        return equal();
    }
    let specified_sum: f64 = specs.iter().flatten().sum();
    let missing = specs.iter().filter(|s| s.is_none()).count();
    let fallback_weight = if missing == 0 {
        0.0
    } else if specified_sum.is_finite() && specified_sum < 1.0 - 1e-9 {
        (1.0 - specified_sum) / missing as f64
    } else {
        1.0 / n as f64
    };
    let weights: Vec<f64> = specs
        .iter()
        .map(|spec| spec.unwrap_or(fallback_weight))
        .collect();
    let Some(norm) = normalize_weights(&weights) else {
        return equal();
    };
    let floor = min_w.min(available / n as f64);
    let mut locked = vec![false; n];
    let mut widths: Vec<f64> = norm.iter().map(|&frac| available * frac).collect();
    for _ in 0..n {
        let mut changed = false;
        for (width, is_locked) in widths.iter_mut().zip(&mut locked) {
            if !*is_locked && (!width.is_finite() || *width < floor) {
                *width = floor;
                *is_locked = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
        let locked_total: f64 = widths
            .iter()
            .zip(&locked)
            .filter_map(|(&w, &is_locked)| is_locked.then_some(w))
            .sum();
        let remaining = (available - locked_total).max(0.0);
        let unlocked_indices: Vec<usize> = locked
            .iter()
            .enumerate()
            .filter_map(|(idx, &is_locked)| (!is_locked).then_some(idx))
            .collect();
        if unlocked_indices.is_empty() {
            break;
        }
        let free_weights: Vec<f64> = unlocked_indices
            .iter()
            .filter_map(|&idx| weights.get(idx).copied())
            .collect();
        if let Some(free_norm) = normalize_weights(&free_weights) {
            for (idx, frac) in unlocked_indices.into_iter().zip(free_norm) {
                if let Some(slot) = widths.get_mut(idx) {
                    *slot = remaining * frac;
                }
            }
        } else {
            let share = remaining / unlocked_indices.len() as f64;
            for idx in unlocked_indices {
                if let Some(slot) = widths.get_mut(idx) {
                    *slot = share;
                }
            }
        }
    }
    let width_sum: f64 = widths.iter().sum();
    if widths
        .iter()
        .all(|width| width.is_finite() && *width >= floor - 0.01)
        && (width_sum - available).abs() <= 0.1
    {
        widths
    } else {
        equal()
    }
}

/// Computes the crisp vector stroke width for a checkbox square of side `side`
/// at font size `size`, capped as a fraction of `side` so tiny superscripts
/// remain hollow and distinct.
fn checkbox_stroke_width(size: f64, side: f64) -> f64 {
    (size * 0.08).max(0.45).min(side * 0.14)
}

/// Emits crisp vector PDF operators for one ballot-box checkbox (`☐`, `☑`, `☒`).
///
/// The entire drawing stays on one content-stream line inside `q ... Q` and,
/// when not inside artifact content, wraps the vector strokes AND an invisible
/// (`3 Tr`) space glyph in `/Span << /ActualText <FEFF261X> >> BDC ... EMC`
/// for PDF/UA accessibility, Poppler `pdftotext` extraction, and copy-paste.
#[expect(
    clippy::too_many_arguments,
    reason = "checkbox drawing requires geometry, font table, color, and artifact state"
)]
fn write_checkbox_ops(
    out: &mut String,
    fonts: &mut Fonts,
    kind: Checkbox,
    size: f64,
    advance: f64,
    [r, g, b]: Rgb,
    (x, y): (f64, f64),
    artifact: bool,
) {
    let advance = advance.max(0.01);
    let side = Checkbox::box_size(size).min(advance * 0.84).max(0.01);
    let pad = (advance - side) / 2.0;
    let bx = x + pad;
    let by = y + size * 0.04 + (Checkbox::box_size(size) - side) * 0.5;
    let stroke = checkbox_stroke_width(size, side);
    let invisible = if !artifact {
        let runs = fonts.runs(" ", Font::REGULAR, Direction::Ltr);
        let fallback;
        let active = if runs.is_empty() {
            fallback = fonts.runs(".", Font::REGULAR, Direction::Ltr);
            &fallback
        } else {
            &runs
        };
        active.first().and_then(|run| {
            run.glyphs.first().map(|&(gid, _)| {
                let name = fonts
                    .variants
                    .get(run.variant)
                    .map_or_else(String::new, |v| v.name.clone());
                let glyph_em = if !runs.is_empty() {
                    fonts.measure(" ", Font::REGULAR)
                } else {
                    fonts.measure(".", Font::REGULAR)
                };
                let sx = if glyph_em > 0.0 && size > 0.0 {
                    (advance / (glyph_em * size)).clamp(0.1, 10.0)
                } else {
                    1.0
                };
                (name, gid, sx)
            })
        })
    } else {
        None
    };
    out.push_str("q ");
    if !artifact {
        let hex = text_string(kind.as_str());
        super::pdf::push_parts(out, &["/Span << /ActualText ", &hex, " >> BDC "]);
    }
    super::pdf::push_pdf_op_sp(out, &[r, g, b], "RG");
    super::pdf::push_pdf_op_sp(out, &[stroke], "w 0 J 0 j");
    super::pdf::push_pdf_op_with(out, &[bx, by, side, side], "re S", ' ');
    out.pop();
    match kind {
        Checkbox::Unchecked => {}
        Checkbox::Checked => {
            let x1 = bx + side * 0.20;
            let y1 = by + side * 0.50;
            let x2 = bx + side * 0.42;
            let y2 = by + side * 0.24;
            let x3 = bx + side * 0.80;
            let y3 = by + side * 0.74;
            out.push_str(" 1 J 1 j ");
            super::pdf::push_pdf_op_sp(out, &[x1, y1], "m");
            super::pdf::push_pdf_op_sp(out, &[x2, y2], "l");
            super::pdf::push_pdf_op_sp(out, &[x3, y3], "l S");
            out.pop();
        }
        Checkbox::Crossed => {
            let lo = side * 0.22;
            let hi = side * 0.78;
            out.push_str(" 1 J ");
            super::pdf::push_pdf_op_sp(out, &[bx + lo, by + lo], "m");
            super::pdf::push_pdf_op_sp(out, &[bx + hi, by + hi], "l");
            super::pdf::push_pdf_op_sp(out, &[bx + lo, by + hi], "m");
            super::pdf::push_pdf_op_sp(out, &[bx + hi, by + lo], "l S");
            out.pop();
        }
    }
    if let Some((font_name, gid, sx)) = invisible {
        super::pdf::push_parts(out, &[" BT 3 Tr /", &font_name, " "]);
        super::pdf::push_num(out, size);
        out.push_str(" Tf ");
        super::pdf::push_num(out, sx);
        out.push_str(" 0 0 1 ");
        super::pdf::push_pdf_op_sp(out, &[x, y], "Tm <");
        out.pop();
        super::pdf::push_hex_u16(out, gid);
        out.push_str("> Tj ET");
    }
    if !artifact {
        out.push_str(" EMC");
    }
    out.push_str(" Q\n");
}

#[inline(never)]
fn fill(out: &mut String, [r, g, b]: Rgb, x: f64, y: f64, w: f64, h: f64) {
    super::pdf::push_pdf_op_sp(out, &[r, g, b], "rg");
    super::pdf::push_pdf_op(out, &[x, y, w, h], "re f");
}

fn stroke_rect(out: &mut String, color: Rgb, x: f64, y: f64, w: f64, h: f64) {
    stroke_rect_width(out, color, 0.5, x, y, w, h);
}

#[inline(never)]
fn stroke_rect_width(out: &mut String, [r, g, b]: Rgb, width: f64, x: f64, y: f64, w: f64, h: f64) {
    super::pdf::push_pdf_op_sp(out, &[r, g, b], "RG");
    super::pdf::push_pdf_op_sp(out, &[width], "w");
    super::pdf::push_pdf_op(out, &[x, y, w, h], "re S");
}

#[expect(
    clippy::too_many_arguments,
    reason = "cell border helper takes box geometry and top/bottom flags"
)]
#[inline(never)]
fn stroke_cell_edges(
    out: &mut String,
    [r, g, b]: Rgb,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    top: bool,
    bottom: bool,
) {
    let x2 = x + w;
    let y2 = y + h;
    super::pdf::push_pdf_op_sp(out, &[r, g, b], "RG 0.5 w");
    super::pdf::push_pdf_op_sp(out, &[x, y], "m");
    super::pdf::push_pdf_op_sp(out, &[x, y2], "l");
    super::pdf::push_pdf_op_sp(out, &[x2, y], "m");
    super::pdf::push_pdf_op_sp(out, &[x2, y2], "l");
    if top {
        super::pdf::push_pdf_op_sp(out, &[x, y2], "m");
        super::pdf::push_pdf_op_sp(out, &[x2, y2], "l");
    }
    if bottom {
        super::pdf::push_pdf_op_sp(out, &[x, y], "m");
        super::pdf::push_pdf_op_sp(out, &[x2, y], "l");
    }
    out.push_str("S\n");
}

#[inline(never)]
fn rounded_rect_path(out: &mut String, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = 0.552_284_749_8 * r;
    let x1 = x + w;
    let y1 = y + h;
    super::pdf::push_pdf_op_sp(out, &[x + r, y], "m");
    super::pdf::push_pdf_op_sp(out, &[x1 - r, y], "l");
    super::pdf::push_pdf_op_sp(out, &[x1 - r + k, y, x1, y + r - k, x1, y + r], "c");
    super::pdf::push_pdf_op_sp(out, &[x1, y1 - r], "l");
    super::pdf::push_pdf_op_sp(out, &[x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1], "c");
    super::pdf::push_pdf_op_sp(out, &[x + r, y1], "l");
    super::pdf::push_pdf_op_sp(out, &[x + r - k, y1, x, y1 - r + k, x, y1 - r], "c");
    super::pdf::push_pdf_op_sp(out, &[x, y + r], "l");
    super::pdf::push_pdf_op_sp(out, &[x, y + r - k, x + r - k, y, x + r, y], "c");
    out.push('h');
}

fn fill_rounded_rect(
    out: &mut String,
    [r, g, b]: Rgb,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
) {
    super::pdf::push_pdf_op_sp(out, &[r, g, b], "rg");
    rounded_rect_path(out, x, y, w, h, radius);
    out.push_str(" f\n");
}

#[expect(
    clippy::too_many_arguments,
    reason = "rounded rect stroke needs color, width, box and radius"
)]
fn stroke_rounded_rect(
    out: &mut String,
    [r, g, b]: Rgb,
    width: f64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
) {
    super::pdf::push_pdf_op_sp(out, &[r, g, b], "RG");
    super::pdf::push_pdf_op_sp(out, &[width], "w");
    rounded_rect_path(out, x, y, w, h, radius);
    out.push_str(" S\n");
}

#[inline(never)]
fn line_to(out: &mut String, [r, g, b]: Rgb, width: f64, x1: f64, y: f64, x2: f64) {
    super::pdf::push_pdf_op_sp(out, &[r, g, b], "RG");
    super::pdf::push_pdf_op_sp(out, &[width], "w");
    super::pdf::push_pdf_op_sp(out, &[x1, y], "m");
    super::pdf::push_pdf_op(out, &[x2, y], "l S");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_task_item_requires_explicit_space_or_end() {
        let followed_by_strong = vec![Block::Plain(vec![
            Inline::Str("\u{2610}".into()),
            Inline::Strong(vec![Inline::Str("bold".into())]),
        ])];
        assert!(split_task_item(&followed_by_strong).is_none());

        let followed_by_space = vec![Block::Plain(vec![
            Inline::Str("\u{2610}".into()),
            Inline::Space,
            Inline::Strong(vec![Inline::Str("bold".into())]),
        ])];
        let (cb, rest_str, rest_inlines, is_plain) =
            split_task_item(&followed_by_space).expect("task with space");
        assert_eq!(cb, Checkbox::Unchecked);
        assert_eq!(rest_str, "");
        assert_eq!(rest_inlines.len(), 1);
        assert!(is_plain);

        let standalone = vec![Block::Plain(vec![Inline::Str("\u{2611}".into())])];
        let (cb, rest_str, rest_inlines, _) =
            split_task_item(&standalone).expect("standalone checkbox task");
        assert_eq!(cb, Checkbox::Checked);
        assert_eq!(rest_str, "");
        assert!(rest_inlines.is_empty());

        let soft_break = vec![Block::Para(vec![
            Inline::Str("\u{2612}".into()),
            Inline::SoftBreak,
            Inline::Str("next".into()),
        ])];
        let (cb, rest_str, rest_inlines, is_plain) =
            split_task_item(&soft_break).expect("task with soft break");
        assert_eq!(cb, Checkbox::Crossed);
        assert_eq!(rest_str, "");
        assert_eq!(rest_inlines.len(), 1);
        assert!(!is_plain);
    }

    #[test]
    fn resolve_column_widths_handles_extreme_weights_without_overflow() {
        let attr_huge = Attr::new(
            "",
            vec!["column".into()],
            vec![("width".into(), "1e308%".into())],
        );
        let attr_small = Attr::new(
            "",
            vec!["column".into()],
            vec![("width".into(), "1%".into())],
        );
        let avail = 454.0;
        let specs = [
            column_width_spec(&attr_huge, avail),
            column_width_spec(&attr_small, avail),
        ];
        let widths = resolve_column_widths(&specs, avail, MIN_COLUMN_WIDTH);
        assert_eq!(widths.len(), 2);
        assert!(
            widths
                .iter()
                .all(|w| w.is_finite() && *w >= MIN_COLUMN_WIDTH - 0.01)
        );
        assert!(
            (widths.iter().sum::<f64>() - avail).abs() < 0.01,
            "{widths:?}"
        );
        assert!((widths[1] - MIN_COLUMN_WIDTH).abs() < 0.01, "{widths:?}");
        assert!(
            (widths[0] - (avail - MIN_COLUMN_WIDTH)).abs() < 0.01,
            "{widths:?}"
        );

        let equal_huge =
            resolve_column_widths(&[Some(1e308), Some(1e308)], avail, MIN_COLUMN_WIDTH);
        assert!((equal_huge[0] - avail / 2.0).abs() < 0.01, "{equal_huge:?}");
        assert!((equal_huge[1] - avail / 2.0).abs() < 0.01, "{equal_huge:?}");
    }

    #[test]
    fn rejects_malformed_padding_and_non_finite_rgb() {
        assert_eq!(css::parse_padding_value("10pt junk"), None);
        assert_eq!(css::parse_padding_value("10pt 20pt junk"), None);
        assert_eq!(css::parse_padding_value("10pt -5pt"), None);
        assert_eq!(css::parse_padding_value("1pt 2pt 3pt 4pt 5pt"), None);
        assert_eq!(css::parse_padding_value("10pt 20pt"), Some((10.0, 20.0)));

        assert_eq!(css::parse_color("rgb(NaN, 0, 0)"), None);
        assert_eq!(css::parse_color("rgb(inf, 0, 0)"), None);
        assert_eq!(css::parse_color("rgb(-inf, 0, 0)"), None);
        assert_eq!(css::parse_color("rgba(NaN%, 50%, 0%, 1)"), None);
        assert_eq!(
            css::parse_color("rgb(255, 0, 128)"),
            Some([1.0, 0.0, 128.0 / 255.0])
        );

        let bad_attr = Attr::new(
            "",
            vec![],
            vec![
                ("padding".into(), "10pt junk".into()),
                ("color".into(), "rgb(NaN, 0, 0)".into()),
                ("background".into(), "rgb(inf, 0, 0)".into()),
                (
                    "style".into(),
                    "padding: 8pt bad; color: rgb(NaN, 10, 20); background-color: rgb(-inf, 0, 0); border-color: rgb(NaN, 0, 0)".into(),
                ),
            ],
        );
        let style = div_style(&bad_attr);
        assert_eq!(style.pad_y, None);
        assert_eq!(style.pad_x, None);
        assert_eq!(style.fill, None);
        assert_eq!(style.text.color, None);
        assert_eq!(style.border, None);
    }

    #[test]
    fn div_border_shorthand_uses_default_stroke_and_overrides_prior_longhands() {
        let solid = div_style(&Attr::new(
            "",
            vec![],
            vec![("style".into(), "border: solid".into())],
        ));
        assert_eq!(solid.border, Some((CODE_BORDER, 0.75)));

        let bool_attr = div_style(&Attr::new(
            "",
            vec![],
            vec![("border".into(), "true".into())],
        ));
        assert_eq!(bool_attr.border, Some((CODE_BORDER, 0.75)));

        let override_zero = div_style(&Attr::new(
            "",
            vec![],
            vec![(
                "style".into(),
                "border-width: 0; border: 1pt solid red".into(),
            )],
        ));
        assert_eq!(override_zero.border, Some(([1.0, 0.0, 0.0], 1.0)));

        let override_color_and_width = div_style(&Attr::new(
            "",
            vec![],
            vec![(
                "style".into(),
                "border-color: blue; border-width: 4pt; border: solid".into(),
            )],
        ));
        assert_eq!(override_color_and_width.border, Some((CODE_BORDER, 0.75)));

        let longhand_after_shorthand = div_style(&Attr::new(
            "",
            vec![],
            vec![(
                "style".into(),
                "border: 1pt solid red; border-width: 2pt; border-color: #0000ff".into(),
            )],
        ));
        assert_eq!(
            longhand_after_shorthand.border,
            Some(([0.0, 0.0, 1.0], 2.0))
        );
    }

    #[test]
    fn checkbox_stroke_caps_proportionally_for_tiny_sizes() {
        for size in [0.5, 1.0, 2.0, 3.0, 5.0, 11.0, 24.0] {
            let side = Checkbox::box_size(size);
            let stroke = checkbox_stroke_width(size, side);
            assert!(stroke.is_finite() && stroke > 0.0);
            assert!(
                stroke <= side * 0.14 + 1e-9,
                "size={size}, side={side}, stroke={stroke}"
            );
        }
        assert!(checkbox_stroke_width(0.5, Checkbox::box_size(0.5)) < 0.1);
        assert!((checkbox_stroke_width(11.0, Checkbox::box_size(11.0)) - 0.88).abs() < 1e-6);
    }

    #[test]
    fn grapheme_clusters_preserve_cyrillic_combining_marks() {
        assert_eq!(grapheme_clusters("а\u{0483}б"), vec!["а\u{0483}", "б"]);
        assert_eq!(
            grapheme_clusters("в\u{0483}\u{0489}г"),
            vec!["в\u{0483}\u{0489}", "г"]
        );
    }

    #[test]
    fn push_char_broken_segs_handles_thousands_of_zero_width_chars_linearly() {
        let mut ctx = weavon_core::Context::pure();
        let fonts = Fonts::load(&mut ctx, &[], None).expect("load bundled fonts");
        let mut ts = Typeset::new(fonts);
        let style = ts
            .intern(&RunStyle {
                cjk: 0,
                size: 11.0,
                bold: false,
                italic: false,
                mono: false,
                family: None,
                caps: false,
                color: TEXT,
                underline: false,
                strike: false,
                bg: None,
                scale: 1.0,
                rise: 0.0,
                link: None,
                emphasis: None,
            })
            .expect("intern style");
        let zws: String = std::iter::repeat_n('\u{2060}', 8_000).collect();
        let text = format!("AAAA{zws}BBBBCCCCDDDD");
        let seg = Seg::text(text.clone(), style, &mut ts);
        let mut line = Line::default();
        let mut lines = Vec::new();
        push_char_broken_segs(vec![seg], &mut line, &mut lines, 40.0, &mut ts);
        if !line.segs.is_empty() {
            lines.push(line);
        }
        assert!(lines.len() >= 2, "expected wrapped lines: {}", lines.len());
        let rebuilt: String = lines
            .iter()
            .flat_map(|l| l.segs.iter())
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(rebuilt, text);
    }
}
