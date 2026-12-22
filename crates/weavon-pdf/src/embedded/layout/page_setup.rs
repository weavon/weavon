use super::*;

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

/// Resolved dimensions and four-sided margins of one page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in super::super) struct PageGeom {
    pub(in super::super) width: f64,
    pub(in super::super) height: f64,
    pub(in super::super) top: f64,
    pub(in super::super) right: f64,
    pub(in super::super) bottom: f64,
    pub(in super::super) left: f64,
}

/// The page names of each page of a document, sorted by page index.
///
/// A page takes the name of the first box on it. `None` is the page without
/// a name that follows a named box. A page without an entry keeps the name
/// of the page before it, so the name carries on until another box sets a
/// new one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in super::super) struct PageNames(pub(super) Vec<(usize, Option<String>)>);

impl PageNames {
    /// The page name of 0-based `page_index`.
    pub(in super::super) fn name(&self, page_index: usize) -> Option<&str> {
        let at = self.0.partition_point(|(p, _)| *p <= page_index);
        self.0.get(at.checked_sub(1)?)?.1.as_deref()
    }

    /// Names the page `page_index` and the pages after it. The layout starts
    /// a name only at the top of a page, so the name replaces the name of an
    /// outer box that starts on the same page.
    pub(super) fn start(&mut self, page_index: usize, name: Option<&str>) {
        let mut at = self.0.partition_point(|(p, _)| *p <= page_index);
        if let Some(last) = at.checked_sub(1)
            && self.0.get(last).is_some_and(|(p, _)| *p == page_index)
        {
            self.0.remove(last);
            at = last;
        }
        if self.name(page_index) != name {
            self.0.insert(at, (page_index, name.map(str::to_owned)));
        }
    }

    /// The page of the earliest entry in the run of entries that share the
    /// name of `page_index`.
    pub(super) fn group_start(&self, page_index: usize) -> usize {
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
    pub(in super::super) fn group_position(&self, page_index: usize) -> usize {
        match self.name(page_index) {
            Some(_) => page_index - self.group_start(page_index) + 1,
            None => 1,
        }
    }

    /// The pages of the named group of `page_index`, up to the next name or
    /// the last page.
    pub(in super::super) fn group_len(&self, page_index: usize, count: usize) -> Option<usize> {
        let name = self.name(page_index)?;
        let after = self.0.partition_point(|(p, _)| *p <= page_index);
        let end = self
            .0
            .get(after..)
            .and_then(|rest| rest.iter().find(|(_, n)| n.as_deref() != Some(name)))
            .map_or(count, |(p, _)| (*p).min(count));
        Some(end.saturating_sub(self.group_start(page_index)))
    }

    pub(super) fn group(&self, page_index: usize) -> PageGroup<'_> {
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
pub(super) struct PageCounter(pub(super) Vec<u64>);

impl PageCounter {
    pub(super) fn compute(rules: &PageRules, names: &PageNames, count: usize) -> Self {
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

    pub(super) fn get(&self, page_index: usize) -> u64 {
        self.0.get(page_index).copied().unwrap_or(1)
    }
}

impl Settings {
    /// Resolves the geometry for 0-based `page_index`, applying `@page`,
    /// `@page :left` / `@page :right`, `@page :first`, and named page rules
    /// while preserving at least a 72 pt content box.
    pub(in super::super) fn page_geom(&self, page_index: usize, names: &PageNames) -> PageGeom {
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
