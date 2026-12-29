//! Document structure from positioned pages. The crate is the arrow from
//! P3 to P1 of ADR 0005.
//!
//! [`understand_page`] reads one [`Page`] of `weavon-pages` and gives its
//! blocks as [`weavon_ast::Block`] values in reading order, each with the
//! page, the kind and the display-space box of its source. The analysis
//! uses only the geometry and the fonts of the page:
//!
//! - It reads a page in its [`weavon_pages::ReadingFrame`], so a `/Rotate`
//!   entry does not hide the text. The boxes are always those of the shown
//!   page.
//! - It takes running headers, running footers and page numbers out of the
//!   margin bands.
//! - It finds ruled tables from the vector rules of the page, and
//!   borderless tables from cells that align in columns.
//! - It reads vertical text top to bottom in each line, and its lines
//!   right to left or left to right as their writing direction tells.
//! - It puts the page in reading order with a recursive XY cut, so a page
//!   with one, two or three columns and full-width elements above or below
//!   them reads column by column.
//! - It groups lines into paragraphs, equations, headings, nested lists
//!   and code blocks, rejoins words that a line end hyphenates, and pairs each
//!   figure and table with its caption.
//!
//! # Document facts
//!
//! A page alone does not show the size of body text or which margin lines
//! repeat. A [`DocumentSummary`] gives these facts in memory of a fixed size.
//! With a summary, a heading is a line that is larger than the body text of
//! the document, so a page with large text everywhere keeps its headings.
//! Without a summary, the analysis uses the most frequent font size of the
//! page and removes only page numbers from the margins.
//! [`PageUnderstanding::mode`] tells which facts guided the analysis.
//!
//! # Streaming
//!
//! [`understand_page`] keeps no state between pages, so a caller can read
//! a document of any length one page at a time. [`understand_pages`] reads
//! an iterator of pages and assembles one [`Pandoc`] document. Both check
//! the cancel token and the deadline of the [`Context`] at each page and in
//! each heavy loop. [`NdjsonWriter`] writes each analysed page as records
//! with the source of each block on the page, one record at a time.
//!
//! ```
//! use weavon_ast::{Block, Inline};
//! use weavon_core::{Context, PureHost};
//! use weavon_pages::{GlyphRun, Page, PageBoxes, PageItem, PageNumber, Rect};
//! use weavon_understand::{BlockKind, UnderstandOptions, understand_page};
//!
//! let media = Rect::new(0.0, 0.0, 612.0, 792.0).ok_or("bad media box")?;
//! let mut page = Page::new(PageNumber::FIRST, PageBoxes::new(media));
//! let title = Rect::new(72.0, 120.0, 252.0, 140.0).ok_or("bad box")?;
//! page.items.push(PageItem::GlyphRun(GlyphRun::new("Body", 20.0, "Results", title)));
//! let body = Rect::new(72.0, 160.0, 300.0, 170.0).ok_or("bad box")?;
//! page.items.push(PageItem::GlyphRun(GlyphRun::new("Body", 10.0, "All tests pass.", body)));
//!
//! let context = Context::new(Box::new(PureHost::default()));
//! let understood = understand_page(&page, None, &UnderstandOptions::default(), &context)?;
//! assert_eq!(understood.blocks[0].source.kind, BlockKind::Heading { level: 1 });
//! assert_eq!(understood.blocks[0].source.bbox, title);
//! assert!(matches!(&understood.blocks[1].block, Block::Para(inlines) if inlines[0] == Inline::Str("All".into())));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod equations;
mod figures;
mod flow;
mod inlines;
mod layout;
mod lists;
mod margins;
mod ndjson;
mod overlay;
mod runs;
mod segments;
mod sums;
mod tables;
#[cfg(test)]
mod tests;

use weavon_ast::{Attr, Block, Pandoc};
use weavon_core::Context;
use weavon_core::revision::{AnalysisId, Sha256Digest};
use weavon_pages::{DocumentSummary, Page, PageNumber, Rect, SummaryLimits, WritingDirection};

use crate::flow::{Draft, PageFacts};
use crate::inlines::{Bold, Lexicon, paragraph_inlines};
use crate::layout::Element;
use crate::margins::{Band, MarginLine};
use crate::runs::TextRun;
use crate::tables::CellBudget;

pub use crate::ndjson::NdjsonWriter;
pub use crate::sums::{Amount, SumAxis, SumCheck};

type Result<T> = std::result::Result<T, weavon_core::error::BoxError>;

const FALLBACK_BODY_SIZE: f32 = 10.0;
const SEGMENTATION_VERSION: &str = "understand-3";
const MAX_LIST_DEPTH: usize = 16;

/// The settings of an analysis.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnderstandOptions {
    /// Whether the running headers, the running footers and the page
    /// numbers stay in the output, as [`Block::Div`] blocks with the class
    /// `running-header` or `running-footer`.
    pub keep_headers_footers: bool,
    /// The top part of the page where a running header is, as a fraction
    /// of the page height from 0 to 0.5. Use the value that the
    /// [`weavon_pages::DocumentSummaryBuilder`] of the summary used.
    pub header_band_ratio: f32,
    /// The bottom part of the page where a running footer is, as for
    /// [`Self::header_band_ratio`].
    pub footer_band_ratio: f32,
    /// Whether the analysis checks the totals of each table whose columns
    /// are in order, into [`TableReport::sums`]. A total is a cell of a
    /// row whose label starts with a word such as `Total` or `合计`, or a
    /// cell of a column whose header is such a word.
    pub check_table_sums: bool,
}

impl Default for UnderstandOptions {
    /// No running text in the output, the bands of
    /// [`SummaryLimits::default`], and no check of table sums.
    fn default() -> Self {
        let limits = SummaryLimits::default();
        Self {
            keep_headers_footers: false,
            header_band_ratio: limits.header_band_ratio,
            footer_band_ratio: limits.footer_band_ratio,
            check_table_sums: false,
        }
    }
}

/// Which facts of the document guided an analysis.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnalysisMode {
    /// A summary of each page of the document, from a first pass.
    DocumentWide,
    /// A summary of the pages up to the current page, from
    /// [`weavon_pages::DocumentSummaryBuilder::snapshot`]. A running header
    /// counts as repeated only after it is on three pages.
    PriorPages,
    /// No summary. The size of body text is the most frequent size of the
    /// page, and only page numbers leave the margin bands.
    PageLocal,
}

impl AnalysisMode {
    fn of(summary: Option<&DocumentSummary>) -> Self {
        match summary.map(DocumentSummary::mode) {
            None => Self::PageLocal,
            Some(weavon_pages::AnalysisMode::PageLocalStream) => Self::PriorPages,
            Some(_) => Self::DocumentWide,
        }
    }
}

/// The kind of a block, as the analysis found it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockKind {
    /// A [`Block::Header`] of this level.
    Heading {
        /// The level, from 1.
        level: u8,
    },
    /// A [`Block::Para`].
    Paragraph,
    /// A [`Block::Para`] that holds only mathematics. It has the characters
    /// of the equation with their superscripts and subscripts.
    Equation,
    /// A [`Block::BulletList`].
    BulletList,
    /// A [`Block::OrderedList`].
    OrderedList,
    /// A [`Block::Table`].
    Table,
    /// A [`Block::CodeBlock`].
    CodeBlock,
    /// A [`Block::Figure`] with one image.
    Figure,
    /// A running header or a page number in the header band, kept by
    /// [`UnderstandOptions::keep_headers_footers`].
    RunningHeader,
    /// A running footer or a page number in the footer band, kept by
    /// [`UnderstandOptions::keep_headers_footers`].
    RunningFooter,
}

/// Where a block comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockSource {
    /// The page that holds the block.
    pub page: PageNumber,
    /// The kind of the block.
    pub kind: BlockKind,
    /// The box of all the text, images and rules of the block, in display
    /// space.
    pub bbox: Rect,
}

/// A block with its source.
#[derive(Clone, Debug, PartialEq)]
pub struct PositionedBlock {
    /// The block.
    pub block: Block,
    /// Where it comes from.
    pub source: BlockSource,
    /// The columns and rows of a [`BlockKind::Table`]. It is `None` for
    /// each other kind.
    pub table: Option<TableReport>,
}

/// The geometry of a table, as the analysis found it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct TableReport {
    /// The box of each column from left to right, in display space. Each
    /// box goes from the top to the bottom of the table rows. On a page
    /// whose rotation turns the table, left and top are those of the table.
    pub columns: Vec<Rect>,
    /// The number of rows, header rows included.
    pub rows: usize,
    /// The number of header rows.
    pub header_rows: usize,
    /// Whether, in each row, the text of each cell starts to the right of
    /// the text of the cells before it. It is false when the text of a cell
    /// reaches past the left edge of the text of an earlier column, so the
    /// order of the cells does not follow the page.
    pub columns_in_order: bool,
    /// The check of each total cell, when
    /// [`UnderstandOptions::check_table_sums`] is set and the columns are
    /// in order.
    pub sums: Vec<SumCheck>,
}

/// The blocks of one page, in reading order.
#[derive(Clone, Debug, PartialEq)]
pub struct PageUnderstanding {
    /// The page.
    pub page: PageNumber,
    /// The width and the height of the shown page, the space of each
    /// [`BlockSource::bbox`].
    pub display_size: (f32, f32),
    /// Which facts guided the analysis.
    pub mode: AnalysisMode,
    /// The analysis that numbered the blocks. Its `segmentation_version`
    /// names the version of this crate's block division, and its
    /// fingerprint covers the summary, the options and the limits of the
    /// context. Two analyses of the same page with the same identity give
    /// the same blocks.
    pub analysis: AnalysisId,
    /// The size of body text that the analysis compared headings with. It
    /// is the size of the summary, or else the most frequent size of the
    /// page. It is `None` when neither has text.
    pub body_font_size: Option<f32>,
    /// The blocks.
    pub blocks: Vec<PositionedBlock>,
}

/// A document from pages, with the source of each top-level block.
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentUnderstanding {
    document: Pandoc,
    sources: Vec<BlockSource>,
    mode: AnalysisMode,
}

impl DocumentUnderstanding {
    /// The document.
    pub fn document(&self) -> &Pandoc {
        &self.document
    }

    /// The source of each block of [`Pandoc::blocks`], at the same index.
    pub fn sources(&self) -> &[BlockSource] {
        &self.sources
    }

    /// Which facts guided the analysis of each page.
    pub fn mode(&self) -> AnalysisMode {
        self.mode
    }

    /// The document and the source of each of its blocks.
    pub fn into_parts(self) -> (Pandoc, Vec<BlockSource>) {
        (self.document, self.sources)
    }
}

/// Finds the blocks of one page.
///
/// The analysis reads only this page and `summary`, and keeps nothing after
/// it returns. The tables of the page together have at most
/// [`weavon_core::Limits::max_table_cells`] cells. A table that does not fit
/// in the cells that remain stays text.
///
/// # Errors
///
/// [`weavon_core::Error::Cancelled`] when the cancel token of `context` is
/// set, [`weavon_core::Error::Timeout`] when its deadline passed, and
/// [`weavon_core::Error::Parse`] when the box of a block is too large for
/// an `f32`.
pub fn understand_page(
    page: &Page,
    summary: Option<&DocumentSummary>,
    options: &UnderstandOptions,
    context: &Context,
) -> weavon_core::Result<PageUnderstanding> {
    let mut budget = CellBudget::new(context.limits.max_table_cells);
    Ok(analyse_page(page, summary, options, context, &mut budget)?)
}

fn analyse_page(
    page: &Page,
    summary: Option<&DocumentSummary>,
    options: &UnderstandOptions,
    context: &Context,
    budget: &mut CellBudget,
) -> Result<PageUnderstanding> {
    context.check_deadline()?;
    let display_size = page.boxes.display_size();
    let frame = page.reading_frame();
    let (_, height) = frame.size();
    let runs = runs::text_runs(page, &frame);
    let split = margins::split(runs, height, summary, options, context)?;
    let mut upright = split.body;
    upright.retain(|run| run.upright);
    let body_font_size = summary
        .and_then(DocumentSummary::dominant_body_font_size)
        .or_else(|| runs::modal_size(&upright));
    let em = body_font_size.unwrap_or(FALLBACK_BODY_SIZE);
    let lexicon = Lexicon::new(&upright);
    let (mut vertical, mut body) = (Vec::new(), Vec::new());
    for run in upright {
        if run.is_vertical() {
            vertical.push(run);
        } else {
            body.push(run);
        }
    }
    let (grid_tables, free) = tables::ruled(page, &frame, body, budget, context)?;
    context.check_deadline()?;
    let mut elements = text_elements(free)?;
    for item in &page.items {
        if let weavon_pages::PageItem::Image(image) = item
            && let Some(bbox) = frame.from_display().transform_rect(image.bbox)
        {
            elements.push(Element::Image { image, bbox });
        }
    }
    for table in grid_tables {
        elements.push(Element::Table(table));
    }
    let facts = PageFacts {
        body: em,
        summary,
        lexicon: &lexicon,
        max_list_depth: MAX_LIST_DEPTH
            .min(context.limits.max_nesting_depth / 2)
            .max(1),
        check_table_sums: options.check_table_sums,
        context,
    };
    let mut drafts = flow_drafts(elements, &facts, budget)?;
    for direction in [WritingDirection::VerticalRl, WritingDirection::VerticalLr] {
        let lines = vertical_drafts(&vertical, direction, &facts, budget)?;
        let mut top = f32::INFINITY;
        for draft in &lines {
            top = top.min(draft.bbox.y0());
        }
        let at = drafts
            .iter()
            .position(|draft| draft.bbox.y0() >= top)
            .unwrap_or(drafts.len());
        let below = drafts.split_off(at);
        drafts.extend(lines);
        drafts.extend(below);
    }
    let drafts = figures::attach_captions(equations::join_parts(drafts, em)?, em)?;
    let (mut ordered, mut footers) = (Vec::new(), Vec::new());
    if options.keep_headers_footers {
        for line in split.running {
            let draft = running_draft(line, &lexicon);
            if draft.kind == BlockKind::RunningHeader {
                ordered.push(draft);
            } else {
                footers.push(draft);
            }
        }
    }
    ordered.extend(drafts);
    ordered.extend(footers);
    let mut blocks = Vec::with_capacity(ordered.len());
    for mut draft in ordered {
        draft.map_boxes(&|bbox| {
            let shown = frame.to_display().transform_rect(bbox);
            shown.ok_or_else(runs::too_large)
        })?;
        blocks.push(PositionedBlock {
            block: draft.block,
            source: BlockSource {
                page: page.number,
                kind: draft.kind,
                bbox: draft.bbox,
            },
            table: draft.table,
        });
    }
    context.check_deadline()?;
    Ok(PageUnderstanding {
        page: page.number,
        display_size,
        mode: AnalysisMode::of(summary),
        analysis: analysis_id(summary, options, context),
        body_font_size,
        blocks,
    })
}

#[inline(never)]
fn analysis_id(
    summary: Option<&DocumentSummary>,
    options: &UnderstandOptions,
    context: &Context,
) -> AnalysisId {
    let mut settings = b"weavon-understand settings 1".to_vec();
    settings.push(match AnalysisMode::of(summary) {
        AnalysisMode::DocumentWide => 0,
        AnalysisMode::PriorPages => 1,
        AnalysisMode::PageLocal => 2,
    });
    let numbers = [
        summary.map_or(0, DocumentSummary::fingerprint),
        u64::from(options.keep_headers_footers),
        u64::from(options.check_table_sums),
        u64::from(margins::band_ratio(options.header_band_ratio).to_bits()),
        u64::from(margins::band_ratio(options.footer_band_ratio).to_bits()),
        context.limits.max_table_cells as u64,
        context.limits.max_nesting_depth as u64,
    ];
    for number in numbers {
        settings.extend_from_slice(&number.to_le_bytes());
    }
    AnalysisId::new(SEGMENTATION_VERSION).with_fingerprint(Sha256Digest::of(&settings))
}

#[inline(never)]
fn flow_drafts(
    elements: Vec<Element<'_>>,
    facts: &PageFacts<'_>,
    budget: &mut CellBudget,
) -> Result<Vec<Draft>> {
    let mut drafts = Vec::new();
    for flow in layout::reading_order(elements, facts.body, facts.context, budget)? {
        facts.context.check_deadline()?;
        drafts.extend(flow::blocks(flow, facts)?);
    }
    Ok(drafts)
}

fn text_elements(runs: Vec<TextRun<'_>>) -> Result<Vec<Element<'_>>> {
    let mut elements = Vec::new();
    for line in segments::segments(runs)? {
        elements.push(Element::Text(line));
    }
    Ok(elements)
}

#[inline(never)]
fn vertical_drafts(
    vertical: &[TextRun<'_>],
    direction: WritingDirection,
    facts: &PageFacts<'_>,
    budget: &mut CellBudget,
) -> Result<Vec<Draft>> {
    let mut turned = Vec::new();
    for run in vertical {
        if run.direction == direction {
            turned.push(run.into_line_frame()?);
        }
    }
    let elements = text_elements(turned)?;
    let mut drafts = flow_drafts(elements, facts, budget)?;
    for draft in &mut drafts {
        draft.map_boxes(&|bbox| runs::from_line_frame(direction, bbox))?;
    }
    Ok(drafts)
}

#[inline(never)]
fn running_draft(margin: MarginLine<'_>, lexicon: &Lexicon) -> Draft {
    let (kind, class) = match margin.band {
        Band::Header => (BlockKind::RunningHeader, "running-header"),
        Band::Footer => (BlockKind::RunningFooter, "running-footer"),
    };
    let bbox = margin.line.bbox;
    let inlines = paragraph_inlines(std::slice::from_ref(&margin.line), lexicon, Bold::Keep);
    Draft::new(
        Block::div(
            Attr::new("", vec![class.into()], Vec::new()),
            vec![Block::Plain(inlines)],
        ),
        kind,
        bbox,
    )
}

/// Finds the blocks of each page and joins them into one document.
///
/// Each page goes through [`understand_page`] with the same summary, one at
/// a time. The iterator gives the next page only after the analysis of the
/// page before it. The limit [`weavon_core::Limits::max_table_cells`] is for
/// the tables of all the pages together.
///
/// # Errors
///
/// The first error of [`understand_page`]. The analysis reads no page after
/// the page of the error.
pub fn understand_pages<'a>(
    pages: impl IntoIterator<Item = &'a Page>,
    summary: Option<&DocumentSummary>,
    options: &UnderstandOptions,
    context: &Context,
) -> weavon_core::Result<DocumentUnderstanding> {
    let mut document = Pandoc::default();
    let mut sources = Vec::new();
    let mut budget = CellBudget::new(context.limits.max_table_cells);
    for page in pages {
        for positioned in analyse_page(page, summary, options, context, &mut budget)?.blocks {
            document.blocks.push(positioned.block);
            sources.push(positioned.source);
        }
    }
    context.check_deadline()?;
    Ok(DocumentUnderstanding {
        document,
        sources,
        mode: AnalysisMode::of(summary),
    })
}
