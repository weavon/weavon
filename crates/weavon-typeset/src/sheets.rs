//! The printed pages of workbooks.
//!
//! A sheet has its own page setup: the paper, the margins, the print areas,
//! the scale, the manual breaks and the titles that repeat. The layout divides
//! the cells of each print area into pages, as a spreadsheet program does when
//! it prints.

mod cells;
mod icon;
mod pane;
mod style;
mod track;

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use weavon_ast::{Block, Inline, Pandoc, SortCold as _};
use weavon_scene::tree::{self, NodeKind, NodeRef, PandocCell};
use weavon_scene::{
    Attach, CellPos, CellRange, ColIx, ColumnWidth, GridIndex, HeaderSet, Length, Orientation,
    PageOrder, RowHeight, RowIx, SectionId, SheetHeaders, SheetScaling, SheetSection, Span,
    StoryId,
};

use crate::PdfResult as Result;
use crate::display::Artifact;
use crate::layout::{Align, accepts_link};
use crate::slides::stage::{Area, Metrics, Stage, points, signed_points};
use crate::slides::text::{self, Fit, Tagging, story_paras};
use pane::TableTags;
use style::Styles;
use track::{Band, Track};

/// The width of a pixel at 96 pixels for each inch, in points.
const PIXEL: f64 = 0.75;
/// The width and the height of the row and column headings, in points.
const HEADING_SIZE: (f64, f64) = (27.0, 13.5);
/// The smallest and the largest scale of a sheet, in percent.
const FIT_SCALE: std::ops::RangeInclusive<u32> = 10..=100;
/// The smallest side of the part of a page for the cells, in points.
const MIN_BODY: f64 = 18.0;

/// The pages of one sheet.
pub(crate) struct SheetPlan<'a> {
    sheet: &'a SheetSection,
    styles: Styles,
    /// The links of the cells, by [`Stage::links`].
    links: HashMap<CellPos, usize>,
    ranges: Vec<RangePlan>,
    body: Area,
    page: (f64, f64),
}

/// The pages of one print area.
struct RangePlan {
    cols: Track,
    rows: Track,
    title_cols: Option<Track>,
    title_rows: Option<Track>,
    scale: f64,
    /// The bands of the rows and of the columns of each page, in print order.
    pages: Vec<(Band, Band)>,
}

impl SheetPlan<'_> {
    pub(crate) fn pages(&self) -> usize {
        self.ranges.iter().map(|range| range.pages.len()).sum()
    }
}

/// The links of the cells of each sheet. The scene has no links, so they come
/// from the tables of `doc`, which has the blocks of the reader document.
pub(crate) fn cell_links(
    stage: &mut Stage,
    doc: &Pandoc,
) -> HashMap<SectionId, HashMap<CellPos, usize>> {
    let scene = stage.scene;
    let mut out: HashMap<SectionId, HashMap<CellPos, usize>> = HashMap::new();
    let sources = (0..scene.mirror().len()).filter_map(|index| scene.node_ix(index));
    let sources = sources.filter(|ix| scene.node(*ix).kind != NodeKind::Meta);
    let nodes = tree::nodes(doc);
    let nodes = nodes.iter().filter(|node| node.kind() != NodeKind::Meta);
    for (source, node) in sources.zip(nodes) {
        let (NodeRef::Block(Block::Table(table)), Some(Attach::Sheet { section })) =
            (node.node, &scene.node(source).attach)
        else {
            continue;
        };
        let Some(sheet) = scene.sheet(*section) else {
            continue;
        };
        for (row, cells) in tree::table_rows(table).enumerate() {
            for (col, cell) in cells.cells.iter().enumerate() {
                let Some(url) = first_link(&cell.content) else {
                    continue;
                };
                let source = scene.cell_source(source, PandocCell::new(row as u32, col as u32));
                let source = source.and_then(|index| sheet.grid.cells().get(index as usize));
                if let Some(source) = source {
                    let links = out.entry(*section).or_default();
                    links.insert(source.pos, stage.links.len());
                    stage.links.push(url.to_owned());
                }
            }
        }
    }
    out
}

fn first_link(blocks: &[Block]) -> Option<&str> {
    let inlines = blocks.iter().filter_map(|block| match block {
        Block::Plain(inlines) | Block::Para(inlines) => Some(inlines),
        _ => None,
    });
    inlines.flatten().find_map(|inline| match inline {
        Inline::Link(link) if accepts_link(&link.2.url) => Some(link.2.url.as_str()),
        _ => None,
    })
}

/// Divides a sheet into pages.
pub(crate) fn plan<'a>(
    stage: &mut Stage,
    sheet: &'a SheetSection,
    links: HashMap<CellPos, usize>,
) -> Result<SheetPlan<'a>> {
    let setup = &sheet.page.setup;
    let mut page = (
        points(setup.size().width.get()),
        points(setup.size().height.get()),
    );
    if setup.orientation() == Orientation::Landscape && page.0 < page.1 {
        page = (page.1, page.0);
    }
    let margins = setup.margins();
    let (left, top) = (points(margins.left), signed_points(margins.top).abs());
    let body = Area::new(
        left,
        top,
        (page.0 - left - points(margins.right)).max(MIN_BODY),
        (page.1 - top - signed_points(margins.bottom).abs()).max(MIN_BODY),
    );
    let styles = Styles::new(stage)?;
    let mut ranges = Vec::new();
    if sheet.print_areas.is_empty() {
        let shown = shown_ranges(stage, sheet, &styles)?;
        if let Some(area) = around(&shown) {
            ranges.push(plan_range(stage, sheet, &styles, area, body, Some(&shown))?);
        }
    }
    for area in &sheet.print_areas {
        stage.context.check_deadline()?;
        ranges.push(plan_range(stage, sheet, &styles, *area, body, None)?);
    }
    Ok(SheetPlan {
        sheet,
        styles,
        links,
        ranges,
        body,
        page,
    })
}

/// The ranges that show something, one for each cell and each merged range.
/// A text can continue over the empty cells after it.
fn shown_ranges(
    stage: &mut Stage,
    sheet: &SheetSection,
    styles: &Styles,
) -> Result<Vec<CellRange>> {
    let mut out = Vec::new();
    let mut cells = sheet.grid.cells().iter().peekable();
    while let Some(cell) = cells.next() {
        let mut last = cell.pos;
        if cells::has_text(cell) {
            let next = cells.peek().map(|next| next.pos);
            let next = next.filter(|next| next.row == cell.pos.row);
            if next.is_none_or(|next| next.col.get() > last.col.get() + 1) {
                let end = cells::end_of_text(stage, sheet, styles, cell)?;
                last.col = next.map_or(end, |next| end.min(next.col));
            }
        } else if !style::is_visible(stage.scene, cell) {
            continue;
        }
        out.push(CellRange::new(cell.pos, last));
    }
    let merges = sheet.grid.merges().iter();
    out.extend(merges.filter(|merge| sheet.grid.cell(merge.first()).is_some_and(cells::has_text)));
    Ok(out)
}

/// The range from the first cell of the sheet to the last cell of `ranges`.
fn around(ranges: &[CellRange]) -> Option<CellRange> {
    let row = ranges.iter().map(|range| range.rows.last()).max()?;
    let col = ranges.iter().map(|range| range.cols.last()).max()?;
    Some(CellRange::new(CellPos::default(), CellPos::new(row, col)))
}

/// The places of the pages in the row bands and the column bands. With
/// `shown`, a page without a part of one of these ranges is not printed.
fn page_places(
    stage: &Stage,
    (rows, row_bands): (&Track, &[Band]),
    (cols, col_bands): (&Track, &[Band]),
    shown: Option<&[CellRange]>,
) -> Result<BTreeSet<(usize, usize)>> {
    let mut out = BTreeSet::new();
    let mut add = |row_bands: Range<usize>, col_bands: Range<usize>| {
        stage.check_pages(row_bands.len().saturating_mul(col_bands.len()))?;
        out.extend(row_bands.flat_map(|row| col_bands.clone().map(move |col| (row, col))));
        stage.check_pages(out.len())
    };
    let Some(shown) = shown else {
        add(0..row_bands.len(), 0..col_bands.len())?;
        return Ok(out);
    };
    for range in shown {
        add(
            rows.bands_of(row_bands, range.rows),
            cols.bands_of(col_bands, range.cols),
        )?;
    }
    Ok(out)
}

fn plan_range(
    stage: &mut Stage,
    sheet: &SheetSection,
    styles: &Styles,
    area: CellRange,
    body: Area,
    shown: Option<&[CellRange]>,
) -> Result<RangePlan> {
    let col_track = |span: Span<ColIx>| Track::new(span, |col| column_width(sheet, styles, col));
    let cols = col_track(area.cols);
    let title_cols = sheet.title_cols.map(col_track);
    let mut row_track = |span: Span<RowIx>| -> Result<Track> {
        let grown = cells::row_heights(stage, sheet, styles, span)?;
        Ok(Track::new(span, |row| {
            let own = row_height(sheet, styles, row);
            match grown.get(&row) {
                Some(height) => own.max(*height),
                None => own,
            }
        }))
    };
    let rows = row_track(area.rows)?;
    let title_rows = sheet.title_rows.map(&mut row_track).transpose()?;
    let headings = if sheet.page.headings {
        HEADING_SIZE
    } else {
        (0.0, 0.0)
    };
    let room = |scale: f64| {
        (
            (body.w / scale - headings.0).max(MIN_BODY),
            (body.h / scale - headings.1).max(MIN_BODY),
        )
    };
    let scale = match sheet.page.scaling {
        SheetScaling::Scale { scale } => (f64::from(scale.get()) / 100_000.0).clamp(0.1, 4.0),
        SheetScaling::Fit { width, height } => {
            let limit = |pages: Option<std::num::NonZeroU16>| {
                pages.map_or(usize::MAX, |pages| usize::from(pages.get()))
            };
            let fits = |percent: u32| {
                let (w, h) = room(f64::from(percent) / 100.0);
                cols.bands::<ColIx>(w, title_cols.as_ref(), None).len() <= limit(width)
                    && rows.bands::<RowIx>(h, title_rows.as_ref(), None).len() <= limit(height)
            };
            let (mut low, mut high) = (*FIT_SCALE.start(), *FIT_SCALE.end());
            while low < high {
                let middle = (low + high).div_ceil(2);
                if fits(middle) {
                    low = middle;
                } else {
                    high = middle - 1;
                }
            }
            f64::from(low) / 100.0
        }
        _ => 1.0,
    };
    // A sheet that fits to a number of pages has no manual breaks.
    let manual = matches!(sheet.page.scaling, SheetScaling::Scale { .. });
    let (w, h) = room(scale);
    let col_bands = cols.bands(w, title_cols.as_ref(), manual.then_some(&sheet.col_breaks));
    let row_bands = rows.bands(h, title_rows.as_ref(), manual.then_some(&sheet.row_breaks));
    let places = page_places(stage, (&rows, &row_bands), (&cols, &col_bands), shown)?;
    let mut places: Vec<(usize, usize)> = places.into_iter().collect();
    if sheet.page.order != PageOrder::OverThenDown {
        places.sort_cold_by_key(|(row, col)| (*col, *row));
    }
    let pages = places
        .into_iter()
        .filter_map(|(row, col)| Some((*row_bands.get(row)?, *col_bands.get(col)?)))
        .collect();
    Ok(RangePlan {
        pages,
        cols,
        rows,
        title_cols,
        title_rows,
        scale,
    })
}

/// The width of a column, in points at full scale.
fn column_width(sheet: &SheetSection, styles: &Styles, col: u32) -> f64 {
    let band = ColIx::new(col).and_then(|col| sheet.columns.at(col));
    if band.is_some_and(|band| band.hidden) {
        return 0.0;
    }
    let digit = styles.digit_pixels;
    let pixels = |width: ColumnWidth| match width {
        ColumnWidth::Chars { width } => {
            Some((f64::from(width.get()) / 256.0 * digit + 0.5).floor() * PIXEL)
        }
        ColumnWidth::Abs { length } => Some(points(length)),
        _ => None,
    };
    band.and_then(|band| pixels(band.size))
        .or_else(|| pixels(sheet.default_width))
        // The default is 8 digits and the padding, as a multiple of 8 pixels.
        .unwrap_or_else(|| ((8.0 * digit + 5.0) / 8.0).ceil() * 8.0 * PIXEL)
}

fn row_height(sheet: &SheetSection, styles: &Styles, row: u32) -> f64 {
    let band = RowIx::new(row).and_then(|row| sheet.rows.at(row));
    if band.is_some_and(|band| band.hidden) {
        return 0.0;
    }
    let size = |height: RowHeight| match height {
        RowHeight::AtLeast { length } | RowHeight::Exact { length } => Some(points(length)),
        _ => None,
    };
    band.and_then(|band| size(band.size))
        .or_else(|| size(sheet.default_height))
        .unwrap_or(styles.default_height)
}

/// The width of the widest digit of a font, in whole pixels.
fn digit_pixels(name: &str, size: Length) -> f64 {
    (Metrics::of(name).digit * points(size) / PIXEL)
        .round()
        .max(1.0)
}

/// Draws the pages of a sheet.
pub(crate) fn draw(stage: &mut Stage, plan: &SheetPlan) -> Result<()> {
    let page = &plan.sheet.page;
    if let Some(first) = page.first_page {
        stage.page_number = u64::from(first);
    }
    let mut first_of_sheet = true;
    for range in &plan.ranges {
        let mut tags = TableTags::default();
        for &(rows, cols) in &range.pages {
            stage.open_page(plan.page.0, plan.page.1)?;
            if first_of_sheet {
                stage.outline(&plan.sheet.name);
            }
            pane::draw_page(stage, plan, range, rows, cols, &mut tags)?;
            draw_headers(stage, plan, first_of_sheet)?;
            stage.close_page()?;
            stage.page_number += 1;
            first_of_sheet = false;
        }
    }
    Ok(())
}

fn draw_headers(stage: &mut Stage, plan: &SheetPlan, first: bool) -> Result<()> {
    let page = &plan.sheet.page;
    let margins = page.setup.margins();
    let even = stage.page_number.is_multiple_of(2);
    let story = |set: &HeaderSet| -> Option<StoryId> {
        let special = if first {
            set.first
        } else if even {
            set.even
        } else {
            None
        };
        special.or(set.default)
    };
    let sides = |headers: &SheetHeaders| {
        [
            (story(&headers.left), Align::Left),
            (story(&headers.center), Align::Center),
            (story(&headers.right), Align::Right),
        ]
    };
    let rows = [
        (Artifact::Header, sides(&page.headers)),
        (Artifact::Footer, sides(&page.footers)),
    ];
    for (artifact, sides) in rows {
        if sides.iter().all(|(story, _)| story.is_none()) {
            continue;
        }
        stage.running(artifact, |stage| {
            for (story, align) in sides {
                let Some(story) = story else { continue };
                let mut paras = story_paras(stage, story, Fit::NONE)?;
                for para in &mut paras {
                    para.align = align;
                }
                let laid = text::lay_out(stage, &paras, plan.body.w, true);
                let y = match artifact {
                    Artifact::Footer => plan.page.1 - points(margins.footer) - laid.height,
                    _ => points(margins.header),
                };
                let area = Area::new(plan.body.x, y, plan.body.w, laid.height);
                text::draw(stage, &laid, area, Tagging::Inside);
            }
            Ok(())
        })?;
    }
    Ok(())
}
