use super::super::css::parse_bool_flag;
use super::*;

/// The page limit of a layout that does not set one.
pub(in super::super) const DEFAULT_MAX_PAGES: usize = 1000;

/// The largest page limit that a caller can ask for. The error of a document
/// with too many pages names it.
pub(in super::super) const MAX_PAGE_LIMIT: usize = 10_000;

/// The document data for the title block and the PDF metadata.
#[derive(Clone, Debug, Default)]
pub(in super::super) struct DocInfo {
    pub(in super::super) title: Option<String>,
    pub(in super::super) subtitle: Option<String>,
    pub(in super::super) authors: Vec<String>,
    pub(in super::super) date: Option<String>,
    pub(in super::super) lang: String,
    pub(in super::super) abstract_override: Option<String>,
    pub(in super::super) abstract_title: Option<String>,
    pub(in super::super) toc_title: Option<String>,
}

/// Heading sizes for an 11 pt body. Other body sizes scale them.
const HEADING_SIZES: [f64; 6] = [22.0, 17.0, 14.0, 12.5, 11.5, 11.0];

/// The style of one heading level.
#[derive(Clone, Debug, PartialEq)]
pub(in super::super) struct HeadingStyle {
    pub(in super::super) size: f64,
    /// The line height as a multiple of the size.
    pub(in super::super) line_height: f64,
    /// The space before and after, in points.
    pub(in super::super) before: f64,
    pub(in super::super) after: f64,
    pub(in super::super) color: Rgb,
    pub(in super::super) family: Option<FontFamily>,
    pub(in super::super) align: Align,
    pub(in super::super) break_before: Option<BreakBefore>,
    pub(in super::super) break_after: Option<BreakAfter>,
    pub(in super::super) string_set: Option<StringSet>,
}

impl HeadingStyle {
    /// The default style of each heading level for a body font size.
    pub(in super::super) fn defaults(font_size: f64) -> [Self; 6] {
        HEADING_SIZES.map(|size| {
            let size = size * font_size / 11.0;
            Self {
                size,
                line_height: 1.25,
                before: size * 0.9,
                after: size * 0.45,
                color: HEADING,
                family: None,
                align: Align::Start,
                break_before: None,
                break_after: None,
                string_set: None,
            }
        })
    }
}

/// The page geometry and the text settings of one layout.
pub(in super::super) struct Settings {
    pub(in super::super) width: f64,
    pub(in super::super) height: f64,
    pub(in super::super) margin: f64,
    pub(in super::super) font_size: f64,
    pub(in super::super) line_height: f64,
    pub(in super::super) page_numbers: bool,
    pub(in super::super) max_pages: usize,
    /// The body columns: 1 or 2.
    pub(in super::super) columns: usize,
    /// The left and right header texts.
    pub(in super::super) header: [Option<String>; 2],
    /// The left and right footer texts.
    pub(in super::super) footer: [Option<String>; 2],
    pub(in super::super) headings: [HeadingStyle; 6],
    /// The body text color.
    pub(in super::super) color: Rgb,
    /// The deepest heading level that starts a new page, or 0.
    pub(in super::super) heading_break: usize,
    /// Compile raw LaTeX that the layout cannot typeset with
    /// [`Graphics::fragment`].
    pub(in super::super) compile_fragments: bool,
    /// The `\newcommand` macros for math.
    pub(in super::super) macros: Macros,
    /// Horizontal alignment of body paragraphs.
    pub(in super::super) text_align: Align,
    /// Explicit document base direction (`dir: rtl` / `dir: ltr` or CSS `direction`).
    pub(in super::super) dir: Option<Direction>,
    /// Hyphenation policy (`none`, `manual`, `auto`).
    pub(in super::super) hyphens: Hyphens,
    /// Document hyphenation language resolved from BCP-47 `lang`.
    pub(in super::super) lang: Option<HyphenLang>,
    /// Localized heading for the endnotes section (`None` defaults to `"Notes"`).
    pub(in super::super) notes_title: Option<String>,
    /// Where the notes go: at the foot of each page or in the end section.
    pub(in super::super) notes: NotePlacement,
    /// Optical margin alignment (hanging punctuation).
    pub(in super::super) protrusion: bool,
    /// Bounded subtle horizontal glyph expansion (`Tz` in 98..=102).
    pub(in super::super) expansion: bool,
    /// Automatic CJK–Latin and CJK–digit spacing policy (`text-autospace`).
    pub(in super::super) text_autospace: TextAutospace,
    /// Fullwidth CJK punctuation compression and line-edge trimming (`text-spacing-trim`).
    pub(in super::super) text_spacing_trim: TextSpacingTrim,
    /// CJK kinsoku strictness (`line-break`).
    pub(in super::super) line_break: LineBreakStrictness,
    /// CJK / Hangul word-breaking mode (`word-break`).
    pub(in super::super) word_break: WordBreak,
    /// First-line paragraph indentation in points (`text-indent`).
    pub(in super::super) text_indent: f64,
    /// Optional document/paragraph default CJK emphasis marks (`text-emphasis`).
    pub(in super::super) text_emphasis: Option<EmphasisStyle>,
    /// Parsed CSS style sheet (including `@page`, margin boxes, breaks, flexbox).
    pub(in super::super) sheet: Sheet,
    /// Render a Table of Contents block.
    pub(in super::super) table_of_contents: bool,
    /// Maximum heading level included in the Table of Contents (1..=6).
    pub(in super::super) toc_depth: usize,
    /// Prefix headings with section numbers.
    pub(in super::super) number_sections: bool,
    /// Section numbering offsets per heading level.
    pub(in super::super) number_offset: Vec<i64>,
    /// Position of table captions (`CaptionAbove` or `CaptionBelow`).
    pub(in super::super) table_caption_position: CaptionPosition,
    /// Position of figure captions (`CaptionAbove` or `CaptionBelow`).
    pub(in super::super) figure_caption_position: CaptionPosition,
    /// Render a List of Figures when figures exist.
    pub(in super::super) list_of_figures: bool,
    /// Render a List of Tables when captioned tables exist.
    pub(in super::super) list_of_tables: bool,
    /// Number of external pages prepended before the generated body pages.
    pub(in super::super) prepend_pages: usize,
    /// Number of external pages appended after the generated body pages.
    pub(in super::super) append_pages: usize,
    /// `true` when Bates numbering stamps are overlaid on every page.
    pub(in super::super) has_bates: bool,
    /// Resolved syntax highlighting theme (`None` disables syntax highlighting).
    pub(in super::super) highlight_style: Option<HighlightStyle>,
    /// Custom syntax registry when `--syntax-definition` files are provided;
    /// `None` uses [`HighlightRegistry::embedded`] lazily.
    pub(in super::super) highlight_registry: Option<HighlightRegistry>,
    pub(in super::super) source: SourceLayout,
    /// The side tables of the raw HTML that the engine made native nodes of.
    pub(in super::super) html: HtmlTables,
}

impl Default for Settings {
    fn default() -> Self {
        let (width, height) = PageSize::default().dimensions();
        let font_size = 11.0;
        Self {
            width,
            height,
            margin: 72.0,
            font_size,
            line_height: 1.4,
            page_numbers: true,
            max_pages: DEFAULT_MAX_PAGES,
            columns: 1,
            header: [None, None],
            footer: [None, None],
            headings: HeadingStyle::defaults(font_size),
            color: TEXT,
            heading_break: 0,
            compile_fragments: false,
            macros: Macros::default(),
            text_align: Align::Justify,
            dir: None,
            hyphens: Hyphens::Auto,
            lang: Some(HyphenLang::EnUs),
            notes_title: None,
            notes: NotePlacement::Endnotes,
            protrusion: true,
            expansion: true,
            text_autospace: TextAutospace::Normal,
            text_spacing_trim: TextSpacingTrim::Normal,
            line_break: LineBreakStrictness::Normal,
            word_break: WordBreak::Normal,
            text_indent: 0.0,
            text_emphasis: None,
            sheet: Sheet::default(),
            table_of_contents: false,
            toc_depth: 3,
            number_sections: false,
            number_offset: Vec::new(),
            table_caption_position: CaptionPosition::CaptionAbove,
            figure_caption_position: CaptionPosition::CaptionBelow,
            list_of_figures: false,
            list_of_tables: false,
            prepend_pages: 0,
            append_pages: 0,
            has_bates: false,
            highlight_style: None,
            highlight_registry: None,
            source: SourceLayout::default(),
            html: HtmlTables::default(),
        }
    }
}

impl Settings {
    /// Applies the paragraph and body rules of the style sheet, and the
    /// typography fields that `flag` gives.
    pub(in super::super) fn apply_typography(
        &mut self,
        sheet: &Sheet,
        flag: &dyn Fn(&str) -> Option<String>,
    ) {
        if let Some(align) = sheet.para.text_align.or(sheet.body.text_align) {
            self.text_align = align;
        }
        if let Some(hyphens) = sheet.para.hyphens.or(sheet.body.hyphens) {
            self.hyphens = hyphens;
        }
        if let Some(protrusion) = sheet.para.protrusion.or(sheet.body.protrusion) {
            self.protrusion = protrusion;
        }
        if let Some(expansion) = sheet.para.expansion.or(sheet.body.expansion) {
            self.expansion = expansion;
        }
        if let Some(align) = flag("text-align")
            .or_else(|| flag("pdf-align"))
            .and_then(|v| Align::parse(&v))
        {
            self.text_align = align;
        }
        if let Some(hyphens) = flag("hyphens")
            .or_else(|| flag("hyphenate"))
            .and_then(|v| Hyphens::parse(&v))
        {
            self.hyphens = hyphens;
        }
        if let Some(microtype) = flag("microtype")
            .or_else(|| flag("pdf-microtype"))
            .and_then(|v| parse_bool_flag(&v))
        {
            self.protrusion = microtype;
            self.expansion = microtype;
        }
        if let Some(protrusion) = flag("hanging-punctuation")
            .or_else(|| flag("protrusion"))
            .and_then(|v| parse_bool_flag(&v))
        {
            self.protrusion = protrusion;
        }
        if let Some(expansion) = flag("font-expansion")
            .or_else(|| flag("expansion"))
            .and_then(|v| parse_bool_flag(&v))
        {
            self.expansion = expansion;
        }
        if let Some(autospace) = sheet.para.text_autospace.or(sheet.body.text_autospace) {
            self.text_autospace = autospace;
        }
        if let Some(autospace) = flag("text-autospace").and_then(|v| TextAutospace::parse(&v)) {
            self.text_autospace = autospace;
        }
        if let Some(trim) = sheet
            .para
            .text_spacing_trim
            .or(sheet.body.text_spacing_trim)
        {
            self.text_spacing_trim = trim;
        }
        if let Some(trim) = flag("text-spacing-trim").and_then(|v| TextSpacingTrim::parse(&v)) {
            self.text_spacing_trim = trim;
        }
        if let Some(lb) = sheet.para.line_break.or(sheet.body.line_break) {
            self.line_break = lb;
        }
        if let Some(lb) = flag("line-break").and_then(|v| cjk::parse_line_break(&v)) {
            self.line_break = lb;
        }
        if let Some(wb) = sheet.para.word_break.or(sheet.body.word_break) {
            self.word_break = wb;
        }
        if let Some(wb) = flag("word-break").and_then(|v| cjk::parse_word_break(&v)) {
            self.word_break = wb;
        }
        if let Some(indent) = sheet.para.text_indent.or(sheet.body.text_indent) {
            self.text_indent = indent.resolve(self.font_size);
        }
        if let Some(em) = sheet.para.text_emphasis.or(sheet.body.text_emphasis) {
            self.text_emphasis = em;
        }
        if let Some(color) = sheet.body.color {
            self.color = color;
        }
    }

    /// Applies the heading rules of the style sheet.
    pub(in super::super) fn apply_heading_rules(&mut self, sheet: &Sheet) {
        for (style, rule) in self.headings.iter_mut().zip(&sheet.headings) {
            if let Some(size) = rule.font_size {
                style.size = size.resolve(self.font_size);
                style.before = style.size * 0.9;
                style.after = style.size * 0.45;
            }
            if let Some(height) = rule.line_height {
                style.line_height = height;
            }
            if let Some(top) = rule.margin_top {
                style.before = top.resolve(style.size);
            }
            if let Some(bottom) = rule.margin_bottom {
                style.after = bottom.resolve(style.size);
            }
            if let Some(color) = rule.color {
                style.color = color;
            }
            if let Some(family) = &rule.family {
                style.family = Some(family.clone());
            }
            if let Some(align) = rule.text_align {
                style.align = match align {
                    Align::Justify => Align::Start,
                    other => other,
                };
            }
            style.break_before = rule.break_before;
            style.break_after = rule.break_after;
            style.string_set = rule.string_set.clone();
        }
    }
}
