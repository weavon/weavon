mod borders;
mod cells;
mod contents;
mod fills;
mod icon;
mod pane;
mod side;
mod strips;
mod style;
mod table;
#[cfg(test)]
mod tests;
mod track;
mod work;

use std::ops::Range;

use weavon_ast::{Block, Inline, Pandoc, SortCold as _};
use weavon_scene::tree::{self, NodeKind, NodeRef, PandocCell};
use weavon_scene::{
    Attach, Bands as SizeBands, CellPos, CellRange, ColIx, ColumnWidth, GridIndex, HeaderSet,
    Length, Orientation, PageOrder, RowHeight, RowIx, SectionId, SheetHeaders, SheetScaling,
    SheetSection, Span, StoryId,
};

use crate::PdfResult as Result;
use crate::display::{Artifact, DisplayList};
use crate::font::office::Metrics;
use crate::layout::{Align, accepts_link};
use crate::slides::stage::{Area, Stage, points, signed_points};
use crate::slides::text::{self, Fit, Para, Piece, Tagging, story_paras};
use contents::{Contents, indexes_of};
use pane::Tags;
use style::Styles;
use table::{Axis, Table};
use track::{Band, Bands, Track};
use work::{TEXT, Work};

const POINTS_PER_PIXEL: f64 = 0.75;
const HEADING_SIZE: (f64, f64) = (27.0, 13.5);
const FIT_PERCENT: std::ops::RangeInclusive<u32> = 10..=100;
const MIN_BODY: f64 = 18.0;
const LAST_COLUMN: u32 = 16_383;

pub(crate) struct SheetPlan<'a> {
    contents: Contents<'a>,
    styles: Styles,
    links: Vec<(CellPos, usize)>,
    ranges: Vec<RangePlan>,
    body: Area,
    page: (f64, f64),
}

struct RangePlan {
    cols: Track,
    rows: Track,
    title_cols: Option<Track>,
    title_rows: Option<Track>,
    scale: f64,
    header_row: Option<u32>,
    pages: Vec<SheetPage>,
    tables: Vec<Table>,
}

struct SheetPage {
    rows: Band,
    cols: Band,
    table: usize,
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
) -> Vec<(SectionId, Vec<(CellPos, usize)>)> {
    let scene = stage.scene;
    let mut out: Vec<(SectionId, Vec<(CellPos, usize)>)> = Vec::new();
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
                    let idx = match out.iter().position(|(s, _)| s == section) {
                        Some(idx) => idx,
                        None => {
                            out.push((*section, Vec::new()));
                            out.len() - 1
                        }
                    };
                    let map = &mut out[idx].1;
                    let link_id = stage.links.len();
                    if let Some((_, existing)) = map.iter_mut().find(|(p, _)| *p == source.pos) {
                        *existing = link_id;
                    } else {
                        map.push((source.pos, link_id));
                    }
                    stage.links.push(url.to_owned());
                }
            }
        }
    }
    for (_, map) in &mut out {
        map.sort_cold_by_key(|&(p, _)| (p.row.get(), p.col.get()));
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

pub(crate) fn plan<'a>(
    stage: &mut Stage,
    sheet: &'a SheetSection,
    links: Vec<(CellPos, usize)>,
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
    let contents = Contents::new(sheet);
    let (areas, shown) = if sheet.print_areas.is_empty() {
        let shown = shown_ranges(stage, sheet, &styles)?;
        (around(&shown).into_iter().collect(), Some(shown))
    } else {
        (sheet.print_areas.clone(), None)
    };
    let rows = areas.iter().map(|area| area.rows).chain(sheet.title_rows);
    let rows = rows.reduce(|a, b| Span::new(a.first().min(b.first()), a.last().max(b.last())));
    let text_heights = match rows {
        Some(rows) => cells::row_heights(stage, sheet, &styles, rows)?,
        None => Vec::new(),
    };
    let mut planner = Planner {
        contents: &contents,
        styles: &styles,
        text_heights,
        body,
        work: Work::of_plan(&sheet.name, contents.work(), stage.scene.sections().len()),
    };
    let mut ranges = Vec::with_capacity(areas.len());
    let mut pages = 0;
    for area in areas {
        let shown = shown.as_deref().unwrap_or(std::slice::from_ref(&area));
        let range = planner.plan_range(stage, area, shown)?;
        pages += range.pages.len();
        stage.check_pages(pages)?;
        ranges.push(range);
    }
    Ok(SheetPlan {
        contents,
        styles,
        links,
        ranges,
        body,
        page,
    })
}

fn shown_ranges(
    stage: &mut Stage,
    sheet: &SheetSection,
    styles: &Styles,
) -> Result<Vec<CellRange>> {
    let mut out = Vec::new();
    let last_column = ColIx::new(LAST_COLUMN).unwrap_or_default();
    let all_columns = col_track(sheet, styles, Span::new(ColIx::default(), last_column));
    let mut cells = sheet.grid.cells().iter().peekable();
    while let Some(cell) = cells.next() {
        stage.context.check_deadline()?;
        let mut last = cell.pos;
        if cells::has_text(cell) {
            let next = cells.peek().map(|next| next.pos);
            let next = next.filter(|next| next.row == cell.pos.row);
            if next.is_none_or(|next| next.col.get() > last.col.get() + 1) {
                let end = cells::end_of_text(stage, sheet, styles, cell, &all_columns)?;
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

fn around(ranges: &[CellRange]) -> Option<CellRange> {
    let row = ranges.iter().map(|range| range.rows.last()).max()?;
    let col = ranges.iter().map(|range| range.cols.last()).max()?;
    Some(CellRange::new(CellPos::default(), CellPos::new(row, col)))
}

fn page_places(
    stage: &Stage,
    (rows, row_bands): (&Track, &Bands),
    (cols, col_bands): (&Track, &Bands),
    shown: &[CellRange],
) -> Result<Vec<((u64, u64), CellRange)>> {
    let mut out: Vec<((u64, u64), CellRange)> = Vec::new();
    for range in shown {
        stage.context.check_deadline()?;
        let row_bands = rows.bands_of(row_bands, range.rows);
        let col_bands = cols.bands_of(col_bands, range.cols);
        let count = |bands: &Range<u64>| bands.end.saturating_sub(bands.start);
        let pages = count(&row_bands).saturating_mul(count(&col_bands));
        stage.check_pages(usize::try_from(pages).unwrap_or(usize::MAX))?;
        for place in row_bands.flat_map(|row| col_bands.clone().map(move |col| (row, col))) {
            match out.binary_search_by_key(&place, |&(known, _)| known) {
                Ok(idx) => out[idx].1 = table::joined(out[idx].1, *range),
                Err(idx) => out.insert(idx, (place, *range)),
            }
        }
        stage.check_pages(out.len())?;
    }
    Ok(out)
}

struct Planner<'a> {
    contents: &'a Contents<'a>,
    styles: &'a Styles,
    text_heights: Vec<(u32, f64)>,
    body: Area,
    work: Work<'a>,
}

impl Planner<'_> {
    fn row_track(&self, span: Span<RowIx>) -> Track {
        let sheet = self.contents.sheet;
        let rows = indexes_of(span);
        let from = |row: u32| self.text_heights.partition_point(|(known, _)| *known < row);
        let mut cuts = Vec::new();
        for (row, _) in self
            .text_heights
            .get(from(rows.start)..from(rows.end))
            .unwrap_or_default()
        {
            cuts.push(*row);
            cuts.push(*row + 1);
        }
        push_size_cuts(&sheet.rows, span, &mut cuts);
        Track::new_raw(span.first().get(), span.last().get(), cuts, &|row| {
            let own = row_height(sheet, self.styles, row);
            match self.text_heights.get(from(row)) {
                Some((known, height)) if *known == row => own.max(*height),
                _ => own,
            }
        })
    }

    fn plan_range(
        &mut self,
        stage: &mut Stage,
        area: CellRange,
        shown: &[CellRange],
    ) -> Result<RangePlan> {
        let Self { styles, body, .. } = *self;
        let sheet = self.contents.sheet;
        let cols = col_track(sheet, styles, area.cols);
        let title_cols = sheet.title_cols.map(|span| col_track(sheet, styles, span));
        let rows = self.row_track(area.rows);
        let title_rows = sheet.title_rows.map(|span| self.row_track(span));
        let titles = title_cols.iter().chain(&title_rows);
        let sizes = [&cols, &rows]
            .into_iter()
            .chain(titles)
            .map(Track::run_count);
        self.work.charge(stage.context, 4 * sizes.sum::<usize>())?;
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
                    pages.map_or(u64::MAX, |pages| u64::from(pages.get()))
                };
                let context = &*stage.context;
                let fits = |percent: u32| -> Result<bool> {
                    let (w, h) = room(f64::from(percent) / 100.0);
                    let across = cols.bands::<ColIx>(context, w, title_cols.as_ref(), None)?;
                    let down = rows.bands::<RowIx>(context, h, title_rows.as_ref(), None)?;
                    Ok(across.len() <= limit(width) && down.len() <= limit(height))
                };
                let (mut low, mut high) = (*FIT_PERCENT.start(), *FIT_PERCENT.end());
                while low < high {
                    let middle = (low + high).div_ceil(2);
                    if fits(middle)? {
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
        let col_breaks = manual.then_some(&sheet.col_breaks);
        let row_breaks = manual.then_some(&sheet.row_breaks);
        let col_bands = cols.bands(stage.context, w, title_cols.as_ref(), col_breaks)?;
        let row_bands = rows.bands(stage.context, h, title_rows.as_ref(), row_breaks)?;
        let places = page_places(stage, (&rows, &row_bands), (&cols, &col_bands), shown)?;
        let (tables, table_of) = table::tables_of_equal_columns(
            stage.context,
            &places,
            &Axis {
                track: &rows,
                titles: title_rows.as_ref(),
                pages: &row_bands,
            },
            &Axis {
                track: &cols,
                titles: title_cols.as_ref(),
                pages: &col_bands,
            },
            self.contents,
            &mut self.work,
        )?;
        let mut places: Vec<(u64, u64)> = places.into_iter().map(|(place, _)| place).collect();
        if sheet.page.order != PageOrder::OverThenDown {
            places.sort_cold_by_key(|(row, col)| (*col, *row));
        }
        let mut pages = Vec::with_capacity(places.len());
        for (row, col) in places {
            if let Ok(idx) = table_of.binary_search_by_key(&row, |&(known, _)| known)
                && let Some(rows) = row_bands.get(row)
                && let Some(cols) = col_bands.get(col)
            {
                pages.push(SheetPage {
                    rows,
                    cols,
                    table: table_of[idx].1,
                });
            }
        }
        let has_titles = title_rows.is_some() || title_cols.is_some();
        let header_row = pane::header_row(self.contents, &rows).filter(|_| !has_titles);
        Ok(RangePlan {
            header_row,
            pages,
            tables,
            cols,
            rows,
            title_cols,
            title_rows,
            scale,
        })
    }
}

fn push_size_cuts<I: GridIndex, S>(bands: &SizeBands<I, S>, span: Span<I>, out: &mut Vec<u32>) {
    let bands = bands.get();
    let from = bands.partition_point(|band| band.span.last() < span.first());
    for band in bands.get(from..).unwrap_or_default() {
        if band.span.first() > span.last() {
            break;
        }
        out.push(band.span.first().get());
        out.push(band.span.last().get() + 1);
    }
}

fn col_track(sheet: &SheetSection, styles: &Styles, span: Span<ColIx>) -> Track {
    let mut cuts = Vec::new();
    push_size_cuts(&sheet.columns, span, &mut cuts);
    Track::new_raw(span.first().get(), span.last().get(), cuts, &|col| {
        column_width(sheet, styles, col)
    })
}

fn column_width(sheet: &SheetSection, styles: &Styles, col: u32) -> f64 {
    let band = ColIx::new(col).and_then(|col| sheet.columns.at(col));
    if band.is_some_and(|band| band.hidden) {
        return 0.0;
    }
    let digit = styles.digit_pixels;
    let pixels = |width: ColumnWidth| match width {
        ColumnWidth::Chars { width } => {
            Some((f64::from(width.get()) / 256.0 * digit + 0.5).floor() * POINTS_PER_PIXEL)
        }
        ColumnWidth::Abs { length } => Some(points(length)),
        _ => None,
    };
    band.and_then(|band| pixels(band.size))
        .or_else(|| pixels(sheet.default_width))
        // The default is 8 digits and the padding, as a multiple of 8 pixels.
        .unwrap_or_else(|| ((8.0 * digit + 5.0) / 8.0).ceil() * 8.0 * POINTS_PER_PIXEL)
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

fn digit_pixels(name: &str, size: Length) -> f64 {
    (Metrics::of(name).widest_digit() * points(size) / POINTS_PER_PIXEL)
        .round()
        .max(1.0)
}

pub(crate) fn draw(stage: &mut Stage, plan: &SheetPlan) -> Result<()> {
    let page = &plan.contents.sheet.page;
    if let Some(first) = page.first_page {
        stage.page_number = u64::from(first);
    }
    let sheet = plan.contents.sheet;
    let sheet_work = plan.contents.work();
    let mut work = Work::of_pages(&sheet.name, sheet_work, plan.pages(), stage.page_count);
    let mut kept = KeptHeaders::new();
    let mut first_of_sheet = true;
    for range in &plan.ranges {
        let mut tags = Tags::default();
        for sheet_page in &range.pages {
            stage.open_page(plan.page.0, plan.page.1)?;
            if first_of_sheet {
                stage.outline(&sheet.name);
            }
            pane::draw_page(stage, plan, range, sheet_page, &mut tags, &mut work)?;
            draw_headers(stage, plan, first_of_sheet, &mut kept, &mut work)?;
            stage.close_page()?;
            stage.page_number += 1;
            first_of_sheet = false;
        }
    }
    Ok(())
}

type KeptHeaders = Vec<((StoryId, Align), DisplayList)>;

fn draw_headers(
    stage: &mut Stage,
    plan: &SheetPlan,
    first: bool,
    kept: &mut KeptHeaders,
    work: &mut Work,
) -> Result<()> {
    let page = &plan.contents.sheet.page;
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
                if let Some((_, list)) = kept.iter().find(|(k, _)| *k == (story, align)) {
                    let drawn = list.drawn();
                    let units = TEXT * drawn.runs.len() + drawn.glyphs.len();
                    work.draw(stage.context, units)?;
                    stage.place(list.clone());
                    continue;
                }
                let mut paras = story_paras(stage, story, Fit::NONE)?;
                for para in &mut paras {
                    para.align = align;
                    work.draw(stage.context, header_work(para))?;
                }
                let mut laid = text::lay_out(stage, &paras, plan.body.w, true);
                let y = match artifact {
                    Artifact::Footer => plan.page.1 - points(margins.footer) - laid.height,
                    _ => points(margins.header),
                };
                laid.drop_lines_outside(-y..plan.page.1 - y);
                let area = Area::new(plan.body.x, y, plan.body.w, laid.height);
                let drawn = stage.record(|stage| text::draw(stage, &laid, area, Tagging::Inside));
                if !text::shows_page_number(stage.scene, story) {
                    kept.push(((story, align), drawn.clone()));
                }
                stage.place(drawn);
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn header_work(para: &Para) -> usize {
    let pieces = para.pieces.iter().map(|piece| match piece {
        Piece::Text(text, _) => TEXT + text.len(),
        Piece::Break => 0,
    });
    pieces.sum()
}
