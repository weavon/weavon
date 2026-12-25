mod pixels;

use std::iter::FusedIterator;

use weavon_ast::Block;
use weavon_core::byte_source::ByteSource;
use weavon_core::{Context, Diagnostic, Error, Password, Result};
use weavon_pages::{
    DocumentSummary, DocumentSummaryBuilder, Page, PageBoxes, PageNumber, Rect, Rotation,
    Transform2D,
};

use super::budget::Budget;
use super::content::{self, ResourceCache};
use super::document::{self, Document, PageNode};
use crate::{PdfResult, pdf_err};

/// Opens a PDF file to read its positioned pages, one page at a time.
///
/// Each [`Page`] is in display space. Its unit is the point, its origin is
/// the top left of the visible crop box after the `/Rotate` turn, and y goes
/// down. A page with a `/UserUnit` of `u` has `u` points for each unit of
/// user space, so its boxes and its items are `u` times larger. The page
/// has its glyph runs, paths and images in paint order. The reader resolves
/// the `/MediaBox`, `/CropBox` and `/Rotate` that a page takes from the
/// nodes above it in the page tree.
///
/// The reader has the limits of [`crate::read_pdf`]. The items of one page,
/// with their dash arrays, glyphs and text, use at most the output size
/// limit of `context`. A page that reaches a limit keeps the items before
/// the limit, and [`PdfPages::diagnostics`] then has a warning
/// [`crate::PAGE_TRUNCATED_DIAGNOSTIC_CODE`].
///
/// ```
/// # fn run(bytes: &[u8]) -> weavon_core::Result<()> {
/// let context = weavon_core::Context::pure();
/// let mut pages = weavon_pdf::extract_pdf_pages(bytes, &context)?;
/// for page in pages.by_ref() {
///     let page = page?;
///     println!("page {} has {} items", page.number.get(), page.items.len());
/// }
/// let summary = pages.finish()?;
/// println!("body text is {:?} pt", summary.dominant_body_font_size());
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// [`weavon_core::Error::Parse`] for input that is not PDF, for an
/// encrypted file that the empty password does not open, and for input
/// above the reader limits.
/// [`weavon_core::Error::Cancelled`] or [`weavon_core::Error::Timeout`] when
/// the cancel token or the deadline of `context` stops the reader.
pub fn extract_pdf_pages<'a>(bytes: &'a [u8], context: &'a Context) -> Result<PdfPages<'a>> {
    PdfPages::new(
        Document::open(bytes, context, &Password::default())?,
        context,
    )
}

/// Opens a PDF file in `source` to read its positioned pages, one page at a
/// time, as [`extract_pdf_pages`] reads a file in memory. An encrypted file
/// opens with `password`, as the user password or as the owner password.
///
/// The reader reads `source` one window at a time and keeps one page at a
/// time, so it does not hold the file or all of its pages in memory. When
/// the cross-reference data of the file is broken, the reader holds all of
/// the file in memory one time to find its objects.
///
/// ```
/// use weavon_core::byte_source::SliceSource;
/// use weavon_pages::PageNumber;
///
/// # fn run(bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
/// let context = weavon_core::Context::pure();
/// let source = SliceSource(bytes);
/// let mut pages = weavon_pdf::stream_pdf_pages(&source, &Default::default(), &context)?;
/// let last = PageNumber::new(pages.page_count() as u32).ok_or("no page")?;
/// pages.select(&[last])?;
/// for page in pages {
///     assert_eq!(page?.number, last);
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// The errors of [`extract_pdf_pages`], with `password` in place of the
/// empty password, and [`weavon_core::Error::Parse`] when `source` does not
/// read.
pub fn stream_pdf_pages<'a>(
    source: &'a dyn ByteSource,
    password: &Password,
    context: &'a Context,
) -> Result<PdfPages<'a>> {
    PdfPages::new(Document::open_source(source, context, password)?, context)
}

/// The pages of a PDF file in order, from [`extract_pdf_pages`] or
/// [`stream_pdf_pages`].
///
/// Each item is one page, or the error that stopped the pages. The pages
/// stop after an error. Before each page, the iterator checks the cancel
/// token and the deadline of the [`Context`], so a cancelled conversion
/// gives [`weavon_core::Error::Cancelled`].
///
/// [`PdfPages::select`] chooses the pages to read. [`PdfPages::summary`]
/// gives the facts of the pages so far. [`PdfPages::finish`] reads the
/// remaining pages and gives the facts of all read pages.
pub struct PdfPages<'a> {
    document: Document<'a>,
    nodes: Vec<PageNode>,
    order: Vec<PageNumber>,
    next: usize,
    cache: ResourceCache,
    budget: Budget,
    context: &'a Context,
    summary: DocumentSummaryBuilder,
    diagnostics: Vec<Diagnostic>,
    cmap_warned: bool,
    done: bool,
}

impl<'a> PdfPages<'a> {
    fn new(mut document: Document<'a>, context: &'a Context) -> Result<Self> {
        let nodes = document.page_nodes()?;
        let order = (1..=nodes.len())
            .filter_map(|number| u32::try_from(number).ok().and_then(PageNumber::new))
            .collect();
        Ok(PdfPages {
            document,
            nodes,
            order,
            next: 0,
            cache: ResourceCache::default(),
            budget: Budget::new(context),
            context,
            summary: DocumentSummaryBuilder::default(),
            diagnostics: Vec::new(),
            cmap_warned: false,
            done: false,
        })
    }

    /// The number of pages of the file.
    pub fn page_count(&self) -> usize {
        self.nodes.len()
    }

    /// Makes the iterator give the pages `numbers`, in this order, in place
    /// of the pages that it did not give. Each page keeps its number in the
    /// file, so `select(&[7])` gives one page with the number 7.
    ///
    /// # Errors
    ///
    /// [`weavon_core::Error::Option`] when a number is above
    /// [`PdfPages::page_count`].
    pub fn select(&mut self, numbers: &[PageNumber]) -> Result<()> {
        let count = self.page_count();
        if let Some(number) = numbers.iter().find(|number| number.get() as usize > count) {
            return Err(Error::Option(
                say!("page {} is above the page count {}", number.get(), count).into(),
            ));
        }
        self.order = numbers.to_vec();
        self.next = 0;
        Ok(())
    }

    /// Reads the remaining pages as independent blocks in selection order.
    /// Each page uses its own body font size and keeps repeated headers.
    /// Document metadata and structure tags do not affect the blocks.
    /// The iterator stops after the first error.
    pub fn into_page_blocks(
        mut self,
    ) -> impl Iterator<Item = Result<(PageNumber, Vec<Block>)>> + 'a {
        let mut checked = std::collections::HashSet::new();
        std::iter::from_fn(move || self.next_blocks(&mut checked))
    }

    /// Reads the remaining pages as [`PdfPages::into_page_blocks`] does, but
    /// does not consume `self`, so [`PdfPages::diagnostics`] then gives the
    /// warnings of the pages that the iterator gave.
    pub fn page_blocks(&mut self) -> impl Iterator<Item = Result<(PageNumber, Vec<Block>)>> + '_ {
        let mut checked = std::collections::HashSet::new();
        std::iter::from_fn(move || self.next_blocks(&mut checked))
    }

    fn next_blocks(
        &mut self,
        checked: &mut std::collections::HashSet<u32>,
    ) -> Option<Result<(PageNumber, Vec<Block>)>> {
        let number = self.next_number()?;
        let result = self.read_blocks(number, checked);
        self.done = result.is_err();
        Some(result.map(|blocks| (number, blocks)).map_err(Into::into))
    }

    fn read_blocks(
        &mut self,
        number: PageNumber,
        checked: &mut std::collections::HashSet<u32>,
    ) -> PdfResult<Vec<Block>> {
        self.document.check_deadline()?;
        let index = number.get() as usize - 1;
        let page = self.document.page(&self.nodes[index])?;
        if self.document.is_encrypted() {
            super::page_copy::check_streams(&mut self.document, &page, checked)?;
        }
        let content = content::interpret(
            &mut self.document,
            &mut self.cache,
            &mut Budget::new(self.context),
            &page,
        )?;
        self.document.trim_cache();
        if content.skipped_streams > 0 {
            self.diagnostics.push(super::skipped_streams_warning(
                index,
                content.skipped_streams,
            ));
        }
        if content.truncated {
            self.diagnostics.push(super::page_truncated_warning(index));
        }
        self.warn_cut_cmap();
        if super::scanned_page(index, &page, &content).is_some() {
            return Ok(Vec::new());
        }
        let body = super::layout::body_size(std::slice::from_ref(&content));
        let mut cells = self.context.limits.max_table_cells;
        super::layout::page_blocks_content(
            &content,
            page.media_box,
            None,
            body,
            &mut cells,
            self.context,
        )
    }

    /// The facts of the pages that the iterator gave so far, in
    /// [`weavon_pages::AnalysisMode::PageLocalStream`].
    pub fn summary(&self) -> DocumentSummary {
        self.summary.snapshot()
    }

    /// The warnings of the pages that the iterator gave so far.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Reads each page that the iterator did not give, and returns the
    /// facts of all read pages in
    /// [`weavon_pages::AnalysisMode::DocumentSummary`]. After the iterator
    /// gives an error, or a work limit stops the pages, the facts include
    /// only the pages before the stop.
    ///
    /// # Errors
    ///
    /// The first error of a page that the iterator did not give.
    pub fn finish(mut self) -> Result<DocumentSummary> {
        for page in self.by_ref() {
            page?;
        }
        Ok(self.summary.finish())
    }

    /// Returns the largest width and the largest height of the pages of the
    /// file, in points. This operation does not read the content of a page.
    ///
    /// # Errors
    ///
    /// Returns a page read error or a resource limit error.
    pub fn largest_size(&mut self) -> Result<(f32, f32)> {
        let mut largest = (0.0_f32, 0.0_f32);
        for index in 0..self.nodes.len() {
            let (width, height) = self.open_page(index)?.2.display_size();
            largest = (largest.0.max(width), largest.1.max(height));
        }
        Ok(largest)
    }

    fn open_page(&mut self, index: usize) -> PdfResult<(document::Page, f64, PageBoxes)> {
        self.document.check_deadline()?;
        let page = self.document.page(&self.nodes[index])?;
        let unit = user_unit(&mut self.document, &page)?;
        let boxes = page_boxes(&mut self.document, &page, unit)?;
        Ok((page, unit, boxes))
    }

    fn warn_cut_cmap(&mut self) {
        if self.document.cmap_truncated && !self.cmap_warned {
            self.cmap_warned = true;
            self.diagnostics.push(super::cmap_truncated_warning());
        }
    }

    fn next_number(&mut self) -> Option<PageNumber> {
        let Some(&number) = self.order.get(self.next).filter(|_| !self.done) else {
            self.done = true;
            return None;
        };
        self.next += 1;
        Some(number)
    }

    /// Read the next page before the crop removes off-page content.
    /// The second result lists the indices of runs that need a substitute font.
    /// A missing image has zero dimensions. This operation skips the summary.
    ///
    /// # Errors
    ///
    /// Returns a page read error or a resource limit error.
    pub fn next_for_preflight(&mut self) -> Result<Option<(Page, Vec<usize>)>> {
        let Some(number) = self.next_number() else {
            return Ok(None);
        };
        let page = self.read(number, true);
        self.done |= page.is_err();
        Ok(Some(page?))
    }

    fn read(&mut self, number: PageNumber, preflight: bool) -> PdfResult<(Page, Vec<usize>)> {
        let index = number.get() as usize - 1;
        let (page, unit, boxes) = self.open_page(index)?;
        let (width, height) = boxes.display_size();
        let no_size = || pdf_err(say!("page {}: the page has no size", number.get()));
        let visible = Rect::new(0.0, 0.0, width, height).ok_or_else(no_size)?;
        let page_to_display = Transform2D::new([unit as f32, 0.0, 0.0, unit as f32, 0.0, 0.0])
            .and_then(|scale| scale.multiply(boxes.pdf_to_display_transform()))
            .ok_or_else(no_size)?;
        let (content, geometry) = content::interpret_items(
            &mut self.document,
            &mut self.cache,
            &mut self.budget,
            &page,
            page_to_display,
            (!preflight).then_some(visible),
            usize::try_from(self.context.limits.max_output_size).unwrap_or(usize::MAX),
        )?;
        if content.skipped_streams > 0 {
            self.diagnostics.push(super::skipped_streams_warning(
                index,
                content.skipped_streams,
            ));
        }
        if self.budget.exhausted {
            let after = self.order.len() - self.next;
            self.diagnostics
                .push(super::document_truncated_warning(index, after));
            self.done = true;
        } else if content.truncated {
            self.diagnostics.push(super::page_truncated_warning(index));
        }
        self.warn_cut_cmap();
        self.document.trim_cache();
        let mut out = Page::new(number, boxes);
        out.items = geometry.items;
        out.marked_content = geometry.artifacts;
        Ok((out, geometry.substitutes))
    }
}

impl Iterator for PdfPages<'_> {
    type Item = Result<Page>;

    fn next(&mut self) -> Option<Result<Page>> {
        let number = self.next_number()?;
        let page = self
            .read(number, false)
            .map(|(page, _)| page)
            .map_err(Into::into);
        match &page {
            Ok(page) => self.summary.observe(page),
            Err(_) => self.done = true,
        }
        Some(page)
    }
}

impl FusedIterator for PdfPages<'_> {}

const MAX_COORDINATE: f64 = 1.0e6;
/// The largest `/UserUnit` (ISO 32000-1, Annex C).
const MAX_USER_UNIT: f64 = 75_000.0;

/// The `/UserUnit` of a page is the number of points in one unit of user
/// space (ISO 32000-1, Table 30).
fn user_unit(document: &mut Document<'_>, page: &document::Page) -> PdfResult<f64> {
    let unit = document.lookup(&page.dict, "UserUnit")?.as_f64();
    Ok(unit
        .filter(|unit| *unit > 0.0 && *unit <= MAX_USER_UNIT)
        .unwrap_or(1.0))
}

fn rect([x0, y0, x1, y1]: [f64; 4], unit: f64) -> Option<Rect> {
    let edge = |value: f64| (value.clamp(-MAX_COORDINATE, MAX_COORDINATE) * unit) as f32;
    Rect::new(edge(x0), edge(y0), edge(x1), edge(y1))
}

fn page_boxes(
    document: &mut Document<'_>,
    page: &document::Page,
    unit: f64,
) -> PdfResult<PageBoxes> {
    let rect = |rectangle| rect(rectangle, unit);
    let media =
        rect(page.media_box).ok_or_else(|| pdf_err(cold!("the media box is not a rectangle")))?;
    let mut boxes = PageBoxes::new(media);
    if let Some(crop) = page.crop_box.and_then(rect) {
        boxes = boxes.with_crop(crop);
    }
    let mut rect_of = |key| -> PdfResult<Option<Rect>> {
        Ok(match page.dict.get(key) {
            Some(object) => document.rectangle(object)?.and_then(rect),
            None => None,
        })
    };
    if let Some(bleed) = rect_of("BleedBox")? {
        boxes = boxes.with_bleed(bleed);
    }
    if let Some(trim) = rect_of("TrimBox")? {
        boxes = boxes.with_trim(trim);
    }
    if let Some(art) = rect_of("ArtBox")? {
        boxes = boxes.with_art(art);
    }
    let rotation = Rotation::from_degrees(page.rotate).unwrap_or_default();
    Ok(boxes.with_rotation(rotation))
}
