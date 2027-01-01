use crate::Result;
use weavon_ast::{
    Alignment, Attr, Block, Cell, ColSpec, ColWidth, Row, SortColdFn as _, Table, TableBody,
    TableHead,
};
use weavon_core::Context;
use weavon_pages::{Color, Page, PageItem, PathOp, Point, ReadingFrame, Rect, VectorPath};

use crate::TableReport;
use crate::flow::line_text;
use crate::inlines::{Bold, Lexicon, paragraph_inlines};
use crate::layout::{Element, Strip};
use crate::lists::is_bare_marker;
use crate::runs::{TextRun, too_large, union, union_all};
use crate::segments::{TextLine, cluster_lines};
use crate::sums::sum_checks;

const THIN: f32 = 2.0;
const ALIGN: f32 = 1.5;
const JOIN: f32 = 1.5;
const CROSS: f32 = 2.0;
const MAX_RULES: usize = 4096;
const ROW_GAP_EM: f32 = 2.5;
const PROSE_WORDS: usize = 5;
const EDGE_TOLERANCE: f32 = 1.0;

type Gap = (f32, f32);

pub(crate) struct TableCell<'p> {
    column: usize,
    span: usize,
    lines: Vec<TextLine<'p>>,
    frame: Gap,
}

impl TableCell<'_> {
    fn sides(&self) -> Option<Gap> {
        let mut sides: Option<Gap> = None;
        for line in &self.lines {
            let (left, right) = sides.unwrap_or((f32::INFINITY, f32::NEG_INFINITY));
            sides = Some((left.min(line.bbox.x0()), right.max(line.bbox.x1())));
        }
        sides
    }
}

pub(crate) struct TableModel<'p> {
    pub(crate) bbox: Rect,
    frames: Vec<Gap>,
    rows: Vec<Vec<TableCell<'p>>>,
}

pub(crate) enum Piece<'p> {
    Table(TableModel<'p>),
    Strips(Vec<Strip<'p>>),
}

pub(crate) struct CellBudget(usize);

impl CellBudget {
    pub(crate) fn new(cells: usize) -> Self {
        Self(cells)
    }

    fn fits(&self, rows: usize, columns: usize) -> bool {
        rows.checked_mul(columns)
            .is_some_and(|cells| cells <= self.0)
    }

    fn take(&mut self, rows: usize, columns: usize) -> bool {
        let fits = self.fits(rows, columns);
        if fits {
            self.0 -= rows * columns;
        }
        fits
    }
}

impl TableModel<'_> {
    pub(crate) fn into_block(
        self,
        lexicon: &Lexicon,
        check_sums: bool,
    ) -> Result<(Block, TableReport)> {
        let columns = self.frames.len();
        let header = header_rows(&self.rows, columns);
        let columns_in_order = columns_in_order(&self.rows);
        let sums = if check_sums && columns_in_order {
            sum_checks(&text_grid(&self.rows, columns), header)
        } else {
            Vec::new()
        };
        let mut boxes = Vec::with_capacity(columns);
        for &(x0, x1) in &self.frames {
            let column = Rect::new(x0, self.bbox.y0(), x1, self.bbox.y1());
            boxes.push(column.ok_or_else(too_large)?);
        }
        let report = TableReport {
            columns: boxes,
            rows: self.rows.len(),
            header_rows: header,
            columns_in_order,
            sums,
        };
        let body_start = if header < self.rows.len() { header } else { 0 };
        let col_specs = column_specs(&self.rows[body_start..], columns);
        let mut rows: Vec<Row> = Vec::with_capacity(self.rows.len());
        for cells in self.rows {
            rows.push(table_row(cells, columns, lexicon));
        }
        let body = rows.split_off(header);
        let block = Block::Table(Box::new(Table {
            col_specs: col_specs.into(),
            head: TableHead {
                attr: Attr::default(),
                rows,
            },
            bodies: vec![TableBody {
                body,
                ..TableBody::default()
            }],
            ..Table::default()
        }));
        Ok((block, report))
    }
}

fn columns_in_order(rows: &[Vec<TableCell<'_>>]) -> bool {
    for row in rows {
        let mut before = None;
        for cell in row {
            let Some((left, _)) = cell.sides() else {
                continue;
            };
            if before.is_some_and(|before| before >= left) {
                return false;
            }
            before = Some(left);
        }
    }
    true
}

fn text_grid(rows: &[Vec<TableCell<'_>>], columns: usize) -> Vec<Vec<String>> {
    let mut grid = Vec::with_capacity(rows.len());
    for row in rows {
        let mut texts = vec![String::new(); columns];
        for cell in row {
            if let Some(slot) = texts.get_mut(cell.column) {
                *slot = line_text(&cell.lines);
            }
        }
        grid.push(texts);
    }
    grid
}

fn table_row(cells: Vec<TableCell<'_>>, columns: usize, lexicon: &Lexicon) -> Row {
    let mut out: Vec<Cell> = Vec::new();
    let mut next = 0;
    for cell in cells {
        add_empty(&mut out, next, cell.column);
        let content = if cell.lines.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(paragraph_inlines(
                &cell.lines,
                lexicon,
                Bold::Keep,
            ))]
        };
        out.push(Cell {
            col_span: i64::try_from(cell.span).unwrap_or(1),
            content,
            ..Cell::default()
        });
        next = cell.column + cell.span;
    }
    add_empty(&mut out, next, columns);
    Row {
        attr: Attr::default(),
        cells: out,
    }
}

fn add_empty(cells: &mut Vec<Cell>, from: usize, to: usize) {
    cells.resize_with(cells.len() + to.saturating_sub(from), Cell::default);
}

fn is_numeric(text: &str) -> bool {
    let text = text.trim();
    text.chars().any(|c| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || ".,%+-\u{2212}()$\u{20ac}\u{a3} ".contains(c))
}

fn header_rows(rows: &[Vec<TableCell<'_>>], columns: usize) -> usize {
    let Some((first, body)) = rows.split_first().filter(|(_, body)| !body.is_empty()) else {
        return 0;
    };
    let filled = |row: &[TableCell<'_>]| row.iter().any(|cell| !cell.lines.is_empty());
    let bold = |row: &[TableCell<'_>]| {
        filled(row)
            && row
                .iter()
                .all(|cell| cell.lines.iter().all(|line| line.style.bold))
    };
    if bold(first) && !body.iter().all(|row| bold(row)) {
        return 1;
    }
    let first_has_number = first
        .iter()
        .any(|cell| !cell.lines.is_empty() && is_numeric(&line_text(&cell.lines)));
    let mut numeric: Vec<Option<bool>> = vec![None; columns];
    for cell in body.iter().flatten().filter(|cell| !cell.lines.is_empty()) {
        if let Some(state) = numeric.get_mut(cell.column) {
            *state = Some(state.unwrap_or(true) && is_numeric(&line_text(&cell.lines)));
        }
    }
    let numeric_column = first
        .iter()
        .any(|head| numeric.get(head.column) == Some(&Some(true)));
    usize::from(filled(first) && !first_has_number && numeric_column)
}

fn column_specs(rows: &[Vec<TableCell<'_>>], columns: usize) -> Vec<ColSpec> {
    let mut sides: Vec<Vec<Gap>> = vec![Vec::new(); columns];
    for cell in rows.iter().flatten().filter(|cell| cell.span == 1) {
        if let (Some((x0, x1)), Some(column)) = (cell.sides(), sides.get_mut(cell.column)) {
            column.push((x0 - cell.frame.0, cell.frame.1 - x1));
        }
    }
    let mut specs = Vec::with_capacity(columns);
    for sides in &sides {
        specs.push(ColSpec {
            align: alignment(sides),
            width: ColWidth::ColWidthDefault,
        });
    }
    specs
}

fn alignment(sides: &[Gap]) -> Alignment {
    if sides.len() < 2 {
        return Alignment::AlignDefault;
    }
    let (mut low, mut high) = (sides[0], sides[0]);
    for side in sides {
        low = (low.0.min(side.0), low.1.min(side.1));
        high = (high.0.max(side.0), high.1.max(side.1));
    }
    let left_fixed = high.0 - low.0 <= EDGE_TOLERANCE;
    let right_fixed = high.1 - low.1 <= EDGE_TOLERANCE;
    let centered = sides
        .iter()
        .all(|(left, right)| (left - right).abs() <= 2.0 * EDGE_TOLERANCE);
    match (left_fixed, right_fixed) {
        (true, false) => Alignment::AlignLeft,
        (false, true) => Alignment::AlignRight,
        (false, false) if centered => Alignment::AlignCenter,
        _ => Alignment::AlignDefault,
    }
}

struct Rule {
    at: f32,
    from: f32,
    to: f32,
}

pub(crate) struct Grid {
    xs: Vec<f32>,
    ys: Vec<f32>,
    verticals: Vec<Rule>,
}

impl Grid {
    fn bbox(&self) -> Option<Rect> {
        Rect::new(
            *self.xs.first()?,
            *self.ys.first()?,
            *self.xs.last()?,
            *self.ys.last()?,
        )
    }

    fn cell_of(&self, point: Point) -> Option<(usize, usize)> {
        let index = |edges: &[f32], value: f32| {
            let after = edges.partition_point(|&edge| edge <= value);
            (after > 0 && after < edges.len()).then(|| after - 1)
        };
        Some((index(&self.ys, point.y())?, index(&self.xs, point.x())?))
    }

    fn has_boundary(&self, row: usize, column: usize) -> bool {
        let middle = (self.ys[row] + self.ys[row + 1]) / 2.0;
        let x = self.xs[column];
        self.verticals.iter().any(|rule| {
            (rule.at - x).abs() <= ALIGN && rule.from - CROSS <= middle && middle <= rule.to + CROSS
        })
    }
}

pub(crate) fn ruled<'p>(
    page: &Page,
    frame: &ReadingFrame,
    runs: Vec<TextRun<'p>>,
    budget: &mut CellBudget,
    context: &Context,
) -> Result<(Vec<TableModel<'p>>, Vec<TextRun<'p>>)> {
    let mut found: Vec<(Grid, Rect, Vec<Placed<'p>>)> = Vec::new();
    for grid in grids(page, frame, context)? {
        if let Some(bbox) = grid.bbox() {
            found.push((grid, bbox, Vec::new()));
        }
    }
    let mut rest = Vec::new();
    'runs: for run in runs {
        context.check_deadline()?;
        let center = run.bbox.center();
        for (grid, bbox, placed) in &mut found {
            if bbox.contains_point(center)
                && let Some((row, column)) = grid.cell_of(center)
            {
                placed.push(Placed { row, column, run });
                continue 'runs;
            }
        }
        rest.push(run);
    }
    let mut tables = Vec::new();
    for (grid, bbox, placed) in found {
        if placed.is_empty() {
            continue;
        }
        if budget.take(grid.ys.len() - 1, grid.xs.len() - 1) {
            tables.push(grid_table(&grid, bbox, placed, context)?);
        } else {
            for placed in placed {
                rest.push(placed.run);
            }
        }
    }
    Ok((tables, rest))
}

struct Placed<'p> {
    row: usize,
    column: usize,
    run: TextRun<'p>,
}

fn grid_table<'p>(
    grid: &Grid,
    mut bbox: Rect,
    runs: Vec<Placed<'p>>,
    context: &Context,
) -> Result<TableModel<'p>> {
    let columns = grid.xs.len() - 1;
    let mut cells: Vec<Vec<TextRun<'p>>> = Vec::new();
    cells.resize_with((grid.ys.len() - 1) * columns, Vec::new);
    for Placed { row, column, run } in runs {
        bbox = union(bbox, run.bbox)?;
        cells[row * columns + column].push(run);
    }
    let mut rows = Vec::with_capacity(grid.ys.len() - 1);
    for (row, cells) in cells.chunks_mut(columns).enumerate() {
        context.check_deadline()?;
        let mut out = Vec::new();
        let mut column = 0;
        while column < columns {
            let mut runs = std::mem::take(&mut cells[column]);
            let mut span = 1;
            while column + span < columns && !grid.has_boundary(row, column + span) {
                runs.append(&mut cells[column + span]);
                span += 1;
            }
            let mut lines = Vec::new();
            for line in cluster_lines(runs) {
                if let Some(line) = TextLine::new(line)? {
                    lines.push(line);
                }
            }
            out.push(TableCell {
                column,
                span,
                lines,
                frame: (grid.xs[column], grid.xs[column + span]),
            });
            column += span;
        }
        rows.push(out);
    }
    let mut frames = Vec::with_capacity(columns);
    for pair in grid.xs.windows(2) {
        frames.push((pair[0], pair[1]));
    }
    Ok(TableModel { bbox, frames, rows })
}

pub(crate) fn grids(page: &Page, frame: &ReadingFrame, context: &Context) -> Result<Vec<Grid>> {
    let mut horizontal = Vec::new();
    let mut vertical = Vec::new();
    for item in &page.items {
        if let PageItem::Path(path) = item {
            path_rules(path, frame, &mut horizontal, &mut vertical);
        }
    }
    let horizontal = merge_collinear(horizontal);
    let vertical = merge_collinear(vertical);
    if horizontal.len() > MAX_RULES || vertical.len() > MAX_RULES {
        return Ok(Vec::new());
    }
    let mut parent: Vec<usize> = (0..horizontal.len() + vertical.len()).collect();
    for (h, across) in horizontal.iter().enumerate() {
        context.check_deadline()?;
        for (v, down) in vertical.iter().enumerate() {
            let crosses = across.from - CROSS <= down.at
                && down.at <= across.to + CROSS
                && down.from - CROSS <= across.at
                && across.at <= down.to + CROSS;
            if crosses {
                let (a, b) = (
                    find(&mut parent, h),
                    find(&mut parent, horizontal.len() + v),
                );
                parent[a] = b;
            }
        }
    }
    let mut components: Vec<(Vec<&Rule>, Vec<Rule>)> = Vec::new();
    let mut slot = vec![usize::MAX; parent.len()];
    let offset = horizontal.len();
    let mut place = |index: usize, parent: &mut Vec<usize>| {
        let root = find(parent, index);
        if slot[root] == usize::MAX {
            slot[root] = components.len();
            components.push((Vec::new(), Vec::new()));
        }
        slot[root]
    };
    let mut owners = Vec::new();
    for index in 0..parent.len() {
        owners.push(place(index, &mut parent));
    }
    for (index, rule) in horizontal.iter().enumerate() {
        components[owners[index]].0.push(rule);
    }
    for (index, rule) in vertical.into_iter().enumerate() {
        components[owners[offset + index]].1.push(rule);
    }
    let mut grids = Vec::new();
    for (across, down) in components {
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        for rule in &down {
            xs.push(rule.at);
            ys.extend_from_slice(&[rule.from, rule.to]);
        }
        for rule in &across {
            ys.push(rule.at);
            xs.extend_from_slice(&[rule.from, rule.to]);
        }
        let (xs, ys) = (distinct(xs), distinct(ys));
        if xs.len() < 3 || ys.len() < 3 || down.len() < 2 {
            continue;
        }
        let border = |y: f32| {
            across.iter().any(|r| {
                (r.at - y).abs() <= CROSS
                    && r.from <= xs[0] + CROSS
                    && r.to >= xs[xs.len() - 1] - CROSS
            })
        };
        if border(ys[0]) && border(ys[ys.len() - 1]) {
            grids.push(Grid {
                xs,
                ys,
                verticals: down,
            });
        }
    }
    Ok(grids)
}

fn find(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

fn distinct(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_cold_fn(f32::total_cmp);
    values.dedup_by(|later, earlier| *later - *earlier <= ALIGN);
    values
}

fn paints(color: Color, opacity: f32) -> bool {
    !color.is_transparent() && opacity > 0.0
}

fn path_rules(
    path: &VectorPath,
    frame: &ReadingFrame,
    horizontal: &mut Vec<Rule>,
    vertical: &mut Vec<Rule>,
) {
    let turn = frame.from_display();
    let stroked = path
        .stroke
        .as_ref()
        .is_some_and(|stroke| paints(stroke.color, stroke.opacity));
    let filled = path
        .fill
        .is_some_and(|fill| paints(fill.color, fill.opacity));
    if stroked {
        let mut start: Option<Point> = None;
        let mut current: Option<Point> = None;
        for op in &path.ops {
            let (from, to) = match *op {
                PathOp::MoveTo { to } => {
                    start = Some(to);
                    current = Some(to);
                    continue;
                }
                PathOp::LineTo { to } => (current, to),
                PathOp::CubicTo { to, .. } => {
                    current = Some(to);
                    continue;
                }
                PathOp::Close => match start {
                    Some(to) => (current, to),
                    None => continue,
                },
                _ => continue,
            };
            current = Some(to);
            if let Some(from) = from.and_then(|from| turn.transform_point(from))
                && let Some(to) = turn.transform_point(to)
            {
                add_rule(from, to, horizontal, vertical);
            }
        }
    } else if filled && let Some(bbox) = turn.transform_rect(path.bbox) {
        let middle = bbox.center();
        if bbox.height() <= THIN && bbox.width() >= 2.0 * THIN {
            horizontal.push(Rule {
                at: middle.y(),
                from: bbox.x0(),
                to: bbox.x1(),
            });
        } else if bbox.width() <= THIN && bbox.height() >= 2.0 * THIN {
            vertical.push(Rule {
                at: middle.x(),
                from: bbox.y0(),
                to: bbox.y1(),
            });
        }
    }
}

fn add_rule(from: Point, to: Point, horizontal: &mut Vec<Rule>, vertical: &mut Vec<Rule>) {
    let (dx, dy) = ((to.x() - from.x()).abs(), (to.y() - from.y()).abs());
    if dy <= THIN / 4.0 && dx > THIN {
        horizontal.push(Rule {
            at: (from.y() + to.y()) / 2.0,
            from: from.x().min(to.x()),
            to: from.x().max(to.x()),
        });
    } else if dx <= THIN / 4.0 && dy > THIN {
        vertical.push(Rule {
            at: (from.x() + to.x()) / 2.0,
            from: from.y().min(to.y()),
            to: from.y().max(to.y()),
        });
    }
}

fn merge_collinear(mut rules: Vec<Rule>) -> Vec<Rule> {
    rules.sort_cold_fn(|a, b| a.at.total_cmp(&b.at));
    let mut lines: Vec<Vec<Rule>> = Vec::new();
    for rule in rules {
        match lines.last_mut() {
            Some(line) if rule.at - line[0].at <= ALIGN => line.push(rule),
            _ => lines.push(vec![rule]),
        }
    }
    let mut merged = Vec::new();
    for mut line in lines {
        let at = line[0].at;
        line.sort_cold_fn(|a, b| a.from.total_cmp(&b.from));
        let mut pieces: Vec<Rule> = Vec::new();
        for rule in line {
            match pieces.last_mut() {
                Some(last) if rule.from <= last.to + JOIN => last.to = last.to.max(rule.to),
                _ => pieces.push(Rule { at, ..rule }),
            }
        }
        merged.extend(pieces);
    }
    merged
}

pub(crate) fn split_borderless<'p>(
    strips: Vec<Strip<'p>>,
    em: f32,
    budget: &mut CellBudget,
    context: &Context,
) -> Result<Vec<Piece<'p>>> {
    let mut pieces = Vec::new();
    let mut pending: Vec<Strip<'p>> = Vec::new();
    let mut candidate: Vec<Strip<'p>> = Vec::new();
    let mut bands: Option<Vec<Gap>> = None;
    for strip in strips {
        context.check_deadline()?;
        let row = row_spans(&strip, em);
        if let Some(spans) = &row {
            let near = candidate
                .last()
                .is_some_and(|last| strip.bbox.y0() - last.bbox.y1() <= ROW_GAP_EM * em);
            if near && bands.is_none() {
                candidate.push(strip);
                continue;
            }
            if near && let Some(joined) = bands.as_deref().and_then(|bands| fit(bands, spans)) {
                bands = budget
                    .fits(candidate.len() + 1, joined.len())
                    .then_some(joined);
                candidate.push(strip);
                continue;
            }
        }
        finish(
            &mut candidate,
            bands.as_deref(),
            budget,
            &mut pending,
            &mut pieces,
        )?;
        match row {
            Some(spans) => {
                bands = Some(spans);
                candidate.push(strip);
            }
            None => pending.push(strip),
        }
    }
    finish(
        &mut candidate,
        bands.as_deref(),
        budget,
        &mut pending,
        &mut pieces,
    )?;
    if !pending.is_empty() {
        pieces.push(Piece::Strips(pending));
    }
    Ok(pieces)
}

fn row_spans(strip: &Strip<'_>, em: f32) -> Option<Vec<Gap>> {
    let mut words = 0;
    let mut spans = Vec::new();
    let mut tallest: f32 = 0.0;
    for element in &strip.elements {
        let Element::Text(line) = element else {
            return None;
        };
        if spans
            .last()
            .is_some_and(|&(_, x1): &Gap| line.bbox.x0() < x1)
        {
            return None;
        }
        let count = line.words();
        if count > PROSE_WORDS {
            return None;
        }
        words += count;
        tallest = tallest.max(line.bbox.height());
        spans.push((line.bbox.x0(), line.bbox.x1()));
    }
    let single_line = strip.bbox.height() <= 2.0 * tallest;
    let short = words < PROSE_WORDS * spans.len();
    (spans.len() >= 2 && single_line && short && em > 0.0).then_some(spans)
}

fn fit(bands: &[Gap], cells: &[Gap]) -> Option<Vec<Gap>> {
    let mut joined = bands.to_vec();
    let mut used = vec![false; bands.len()];
    for &(x0, x1) in cells {
        let first = bands.partition_point(|band| band.1 <= x0);
        let end = bands.partition_point(|band| band.0 < x1);
        match end.saturating_sub(first) {
            0 => joined.push((x0, x1)),
            1 if !used[first] => {
                used[first] = true;
                let band = &mut joined[first];
                *band = (band.0.min(x0), band.1.max(x1));
            }
            _ => return None,
        }
    }
    joined.sort_cold_fn(|a, b| a.0.total_cmp(&b.0));
    joined
        .windows(2)
        .all(|pair| pair[0].1 < pair[1].0)
        .then_some(joined)
}

fn finish<'p>(
    candidate: &mut Vec<Strip<'p>>,
    bands: Option<&[Gap]>,
    budget: &mut CellBudget,
    pending: &mut Vec<Strip<'p>>,
    pieces: &mut Vec<Piece<'p>>,
) -> Result<()> {
    let rows = std::mem::take(candidate);
    let bbox = union_all(&mut rows.iter().map(|row| row.bbox))?;
    let accepted = bands.filter(|bands| {
        rows.len() >= 2
            && bands.len() >= 2
            && bands.len() < rows.iter().map(|row| row.elements.len()).sum::<usize>()
            && !marker_column(&rows, bands)
            && !two_columns_of_prose(&rows, bands)
            && budget.take(rows.len(), bands.len())
    });
    let (Some(bbox), Some(bands)) = (bbox, accepted) else {
        pending.extend(rows);
        return Ok(());
    };
    if !pending.is_empty() {
        pieces.push(Piece::Strips(std::mem::take(pending)));
    }
    pieces.push(Piece::Table(borderless_table(rows, bands, bbox)));
    Ok(())
}

fn band_of(bands: &[Gap], line: &TextLine<'_>) -> usize {
    let middle = line.bbox.center().x();
    bands
        .partition_point(|&(x0, _)| x0 <= middle)
        .saturating_sub(1)
}

fn marker_column(rows: &[Strip<'_>], bands: &[Gap]) -> bool {
    rows.iter().all(|row| {
        row.elements.iter().all(|element| match element {
            Element::Text(line) => band_of(bands, line) != 0 || is_bare_marker(&line.text()),
            _ => true,
        })
    })
}

fn two_columns_of_prose(rows: &[Strip<'_>], bands: &[Gap]) -> bool {
    bands.len() == 2
        && (0..bands.len()).all(|band| {
            let mut cells = Vec::with_capacity(rows.len());
            for row in rows {
                let Some(line) = row.elements.iter().find_map(|element| match element {
                    Element::Text(line) if band_of(bands, line) == band => Some(line),
                    _ => None,
                }) else {
                    return false;
                };
                let text = line.text();
                if line.words() < 2 || is_numeric(&text) {
                    return false;
                }
                cells.push(text);
            }
            let mut some_cell_runs_on = false;
            for pair in cells.windows(2) {
                if pair[0].trim_end().ends_with(['.', '!', '?', ':', ';']) {
                    continue;
                }
                if !pair[1].trim_start().starts_with(char::is_lowercase) {
                    return false;
                }
                some_cell_runs_on = true;
            }
            some_cell_runs_on
        })
}

fn borderless_table<'p>(strips: Vec<Strip<'p>>, bands: &[Gap], bbox: Rect) -> TableModel<'p> {
    let mut rows = Vec::with_capacity(strips.len());
    for strip in strips {
        let mut row = Vec::with_capacity(strip.elements.len());
        for element in strip.elements {
            if let Element::Text(line) = element {
                let column = band_of(bands, &line);
                row.push(TableCell {
                    column,
                    span: 1,
                    lines: vec![line],
                    frame: bands[column],
                });
            }
        }
        rows.push(row);
    }
    TableModel {
        bbox,
        frames: bands.to_vec(),
        rows,
    }
}
