use super::super::css::parse_bool_flag;
use super::*;

/// The page limit of a layout that does not set one.
pub const DEFAULT_MAX_PAGES: usize = 1000;

/// The largest page limit that a caller can ask for. The error of a document
/// with too many pages names it.
pub const MAX_PAGE_LIMIT: usize = 10_000;

/// The document data for the title block and the PDF metadata.
#[derive(Clone, Debug, Default)]
pub struct DocInfo {
    /// The title.
    pub title: Option<String>,
    /// The subtitle.
    pub subtitle: Option<String>,
    /// The authors.
    pub authors: Vec<String>,
    /// The date, as text.
    pub date: Option<String>,
    /// The BCP-47 language tag.
    pub lang: String,
    /// An abstract that replaces the abstract of the metadata.
    pub abstract_override: Option<String>,
    /// The heading of the abstract. `None` uses the default heading.
    pub abstract_title: Option<String>,
    /// The heading of the table of contents. `None` uses the default heading.
    pub toc_title: Option<String>,
}

/// Heading sizes for an 11 pt body. Other body sizes scale them.
const HEADING_SIZES: [f64; 6] = [22.0, 17.0, 14.0, 12.5, 11.5, 11.0];

/// The style of one heading level.
#[derive(Clone, Debug, PartialEq)]
pub struct HeadingStyle {
    pub(crate) size: f64,
    /// The line height as a multiple of the size.
    pub(crate) line_height: f64,
    /// The space before and after, in points.
    pub(crate) before: f64,
    pub(crate) after: f64,
    pub(crate) color: Rgb,
    pub(crate) family: Option<FontFamily>,
    pub(crate) align: Align,
    pub(crate) bold: Option<bool>,
    pub(crate) italic: Option<bool>,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    pub(crate) fill: Option<Rgb>,
    pub(crate) break_before: Option<BreakBefore>,
    pub(crate) break_after: Option<BreakAfter>,
    pub(crate) string_set: Option<Vec<StringSet>>,
}

impl HeadingStyle {
    /// The default style of each heading level for a body font size.
    pub fn defaults(font_size: f64) -> [Self; 6] {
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
                bold: None,
                italic: None,
                underline: false,
                strike: false,
                fill: None,
                break_before: None,
                break_after: None,
                string_set: None,
            }
        })
    }
}

/// The page geometry and the text settings of one layout.
pub struct Settings {
    /// The page width, in points.
    pub width: f64,
    /// The page height, in points.
    pub height: f64,
    /// The margin of each side that no `@page` rule sets, in points.
    pub margin: f64,
    /// The font size of the body text, in points.
    pub font_size: f64,
    /// The line height, as a multiple of the font size.
    pub line_height: f64,
    /// Show the page number at the foot of each page.
    pub page_numbers: bool,
    /// The largest number of pages. A longer document gives an error.
    pub max_pages: usize,
    /// The number of body columns, from 1 to 6.
    pub columns: usize,
    /// The left and right header texts.
    pub header: [Option<String>; 2],
    /// The left and right footer texts.
    pub footer: [Option<String>; 2],
    /// The style of each heading level.
    pub headings: [HeadingStyle; 6],
    /// The body text color.
    pub color: Rgb,
    /// The deepest heading level that starts a new page, or 0.
    pub heading_break: usize,
    /// `true` when raw LaTeX that the layout cannot typeset goes to
    /// [`Graphics::fragment`].
    pub compile_fragments: bool,
    /// The `\newcommand` macros for math.
    pub macros: Macros,
    /// Horizontal alignment of body paragraphs.
    pub text_align: Align,
    /// `true` for lines from top to bottom and pages from right to left
    /// (`writing-mode: vertical-rl`). The header and the footer stay
    /// horizontal.
    pub vertical: bool,
    /// Explicit document base direction (`dir: rtl` / `dir: ltr` or CSS `direction`).
    pub dir: Option<Direction>,
    /// Hyphenation policy (`none`, `manual`, `auto`).
    pub hyphens: Hyphens,
    /// Document hyphenation language resolved from BCP-47 `lang`.
    pub lang: Option<HyphenLang>,
    /// Localized heading for the endnotes section (`None` defaults to `"Notes"`).
    pub notes_title: Option<String>,
    /// Where the notes go: at the foot of each page or in the end section.
    pub notes: NotePlacement,
    /// Optical margin alignment (hanging punctuation).
    pub protrusion: bool,
    /// Bounded subtle horizontal glyph expansion (`Tz` in 98..=102).
    pub expansion: bool,
    /// Automatic CJK–Latin and CJK–digit spacing policy (`text-autospace`).
    pub text_autospace: TextAutospace,
    /// Fullwidth CJK punctuation compression and line-edge trimming (`text-spacing-trim`).
    pub text_spacing_trim: TextSpacingTrim,
    /// CJK kinsoku strictness (`line-break`).
    pub line_break: LineBreakStrictness,
    /// CJK / Hangul word-breaking mode (`word-break`).
    pub word_break: WordBreak,
    /// First-line paragraph indentation in points (`text-indent`).
    pub text_indent: f64,
    /// Optional document/paragraph default CJK emphasis marks (`text-emphasis`).
    pub text_emphasis: Option<EmphasisStyle>,
    /// Parsed CSS style sheet (including `@page`, margin boxes, breaks, flexbox).
    pub sheet: Sheet,
    /// Render a Table of Contents block.
    pub table_of_contents: bool,
    /// Maximum heading level included in the Table of Contents (1..=6).
    pub toc_depth: usize,
    /// Prefix headings with section numbers.
    pub number_sections: bool,
    /// Section numbering offsets per heading level.
    pub number_offset: Vec<i64>,
    /// Position of table captions (`CaptionAbove` or `CaptionBelow`).
    pub table_caption_position: CaptionPosition,
    /// Position of figure captions (`CaptionAbove` or `CaptionBelow`).
    pub figure_caption_position: CaptionPosition,
    /// Render a List of Figures when figures exist.
    pub list_of_figures: bool,
    /// Render a List of Tables when captioned tables exist.
    pub list_of_tables: bool,
    /// Number of external pages prepended before the generated body pages.
    pub prepend_pages: usize,
    /// Number of external pages appended after the generated body pages.
    pub append_pages: usize,
    /// `true` when Bates numbering stamps are overlaid on every page.
    pub has_bates: bool,
    /// Resolved syntax highlighting theme (`None` disables syntax highlighting).
    pub highlight_style: Option<HighlightStyle>,
    /// Custom syntax registry when `--syntax-definition` files are provided;
    /// `None` uses [`HighlightRegistry::embedded`] lazily.
    pub highlight_registry: Option<HighlightRegistry>,
    /// The page and paragraph formats of the source file.
    pub source: SourceLayout,
    /// The side tables of the raw HTML that the engine made native nodes of.
    pub html: HtmlTables,
    /// The largest number of threads that break paragraphs. The number does not
    /// change the pages.
    pub threads: usize,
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
            vertical: false,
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
            threads: 1,
        }
    }
}

impl Settings {
    /// Applies the paragraph and body rules of the style sheet, and the
    /// typography fields that `flag` gives.
    pub fn apply_typography(&mut self, sheet: &Sheet, flag: &dyn Fn(&str) -> Option<String>) {
        fn parse_flag<T>(
            flag: &dyn Fn(&str) -> Option<String>,
            names: &[&str],
            parse: fn(&str) -> Option<T>,
        ) -> Option<T> {
            names
                .iter()
                .find_map(|name| flag(name))
                .and_then(|v| parse(&v))
        }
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
        if let Some(align) = parse_flag(flag, &["text-align", "pdf-align"], Align::parse) {
            self.text_align = align;
        }
        if let Some(hyphens) = parse_flag(flag, &["hyphens", "hyphenate"], Hyphens::parse) {
            self.hyphens = hyphens;
        }
        if let Some(microtype) = parse_flag(flag, &["microtype", "pdf-microtype"], parse_bool_flag)
        {
            self.protrusion = microtype;
            self.expansion = microtype;
        }
        if let Some(protrusion) = parse_flag(
            flag,
            &["hanging-punctuation", "protrusion"],
            parse_bool_flag,
        ) {
            self.protrusion = protrusion;
        }
        if let Some(expansion) = parse_flag(flag, &["font-expansion", "expansion"], parse_bool_flag)
        {
            self.expansion = expansion;
        }
        if let Some(autospace) = sheet.para.text_autospace.or(sheet.body.text_autospace) {
            self.text_autospace = autospace;
        }
        if let Some(autospace) = parse_flag(flag, &["text-autospace"], TextAutospace::parse) {
            self.text_autospace = autospace;
        }
        if let Some(trim) = sheet
            .para
            .text_spacing_trim
            .or(sheet.body.text_spacing_trim)
        {
            self.text_spacing_trim = trim;
        }
        if let Some(trim) = parse_flag(flag, &["text-spacing-trim"], TextSpacingTrim::parse) {
            self.text_spacing_trim = trim;
        }
        if let Some(lb) = sheet.para.line_break.or(sheet.body.line_break) {
            self.line_break = lb;
        }
        if let Some(lb) = parse_flag(flag, &["line-break"], cjk::parse_line_break) {
            self.line_break = lb;
        }
        if let Some(wb) = sheet.para.word_break.or(sheet.body.word_break) {
            self.word_break = wb;
        }
        if let Some(wb) = parse_flag(flag, &["word-break"], cjk::parse_word_break) {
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
        let vertical = parse_flag(flag, &["writing-mode"], cjk::parse_vertical);
        self.vertical = vertical.or(sheet.body.vertical).unwrap_or(self.vertical);
        if self.vertical {
            // The width scale of a PDF text makes an upright glyph narrow, and
            // the line keeps its length.
            self.expansion = false;
        }
    }

    /// Applies the heading rules of the style sheet. A size and a line height
    /// that are out of range get the nearest value in range.
    pub fn apply_heading_rules(&mut self, sheet: &Sheet) {
        for (style, rule) in self.headings.iter_mut().zip(&sheet.headings) {
            if let Some(size) = rule.font_size {
                style.size = size.resolve(self.font_size).clamp(4.0, 96.0);
                style.before = style.size * 0.9;
                style.after = style.size * 0.45;
            }
            if let Some(height) = rule.line_height {
                style.line_height = height.clamp(0.5, 3.0);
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
