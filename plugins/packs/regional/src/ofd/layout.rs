//! The reading order of a page. A page has only positions, so the reader
//! finds the lines, the paragraphs, the headings, and the tables from them.

use std::collections::{BTreeMap, HashMap};

use weavon_archive::xml::XmlElement;
use weavon_ast::{Attr, Block, Inline};
use weavon_plugin_kit::doc::push_long_text;
use weavon_plugin_kit::work::{check_fuel, collect};
use weavon_plugin_kit::xml::attr;
use weavon_plugin_sdk::Failure;

use super::page::{Page, Piece, is_wide};
use crate::grid::{self, Placed, Size};
use crate::rules::{Ruled, Rules};
use crate::{Budget, Kept};

#[derive(Debug, Default)]
pub(crate) struct Outline(HashMap<String, u8>);

impl Outline {
    pub(crate) fn read(outlines: &XmlElement) -> Self {
        let mut outline = Outline::default();
        outline.elements(outlines, 1);
        outline
    }

    fn elements(&mut self, parent: &XmlElement, level: u8) {
        for element in parent.children_local("OutlineElem") {
            let title = plain(attr(element, "Title").unwrap_or_default());
            if !title.is_empty() {
                self.0.entry(title).or_insert(level);
            }
            self.elements(element, (level + 1).min(6));
        }
    }

    fn level(&self, text: &str) -> Option<u8> {
        if self.0.is_empty() {
            return None;
        }
        self.0.get(&plain(text)).copied()
    }
}

fn plain(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

#[derive(Debug, Clone)]
struct Line {
    text: String,
    left: f32,
    right: f32,
    baseline: f32,
    size: f32,
    has_gap: bool,
}

#[derive(Debug)]
struct Paragraph {
    text: String,
    top: f32,
    size: f32,
    lines: usize,
}

pub(crate) fn blocks(
    page: Page<'_>,
    outline: &Outline,
    budget: &mut Budget,
) -> Result<Vec<Block>, Failure> {
    const TOLERANCE: f32 = 0.6;
    /// The measured fuel to put a short piece of text in its paragraph.
    const UNITS_PER_PIECE: u64 = 3_500;
    let drawings = page.drawings.iter();
    let pieces: usize = drawings.map(|drawing| drawing.pieces.len()).sum();
    check_fuel(pieces as u64 * UNITS_PER_PIECE)?;
    let mut rules = Rules::default();
    let mut pieces = Vec::new();
    for drawing in page.drawings {
        let drawing = drawing.into_owned();
        rules.horizontal.extend(drawing.horizontal);
        rules.vertical.extend(drawing.vertical);
        pieces.extend(drawing.pieces);
    }
    let mut tables = rules.tables(TOLERANCE, &budget.work)?;
    tables.retain(|table| table.places.len() > 1);
    let body = body_size(&pieces);
    let mut cells: Vec<Vec<Vec<Piece>>> = tables
        .iter()
        .map(|table| vec![Vec::new(); table.places.len()])
        .collect();
    let mut text = Vec::new();
    for piece in pieces {
        let (x, y) = (
            (piece.left + piece.right) / 2.0,
            (piece.top + piece.bottom) / 2.0,
        );
        let place = tables
            .iter()
            .zip(&mut cells)
            .find_map(|(table, cells)| cells.get_mut(table.locate(x, y)?));
        match place {
            Some(cell) => cell.push(piece),
            None => text.push(piece),
        }
    }
    let mut placed: Kept<Vec<(f32, Block)>> = Kept::new(Vec::new());
    for (table, cells) in tables.iter().zip(cells) {
        if let Some(block) = ruled_table(table, cells, budget)? {
            placed.push((table.rows.first().copied().unwrap_or_default(), block));
        }
    }
    let columns = columns(lines(text)).into_iter();
    let blocks = columns.flat_map(|column| paragraphs(column, None));
    let blocks = blocks.map(|paragraph| Ok((paragraph.top, block(paragraph, body, outline)?)));
    placed.extend(collect(blocks)?);
    Ok(in_order(Kept::into_inner(placed)))
}

fn in_order(placed: Vec<(f32, Block)>) -> Vec<Block> {
    let (mut tables, text): (Vec<_>, Vec<_>) = placed
        .into_iter()
        .partition(|(_, block)| matches!(block, Block::Table(_)));
    tables.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut tables = tables.into_iter().peekable();
    let mut blocks = Vec::with_capacity(tables.len() + text.len());
    for (top, block) in text {
        while let Some((_, table)) = tables.next_if(|(edge, _)| *edge <= top) {
            blocks.push(table);
        }
        blocks.push(block);
    }
    blocks.extend(tables.map(|(_, table)| table));
    blocks
}

fn block(paragraph: Paragraph, body: f32, outline: &Outline) -> Result<Block, Failure> {
    const MAX_HEADING_CHARS: usize = 80;
    let level = outline.level(&paragraph.text).or_else(|| {
        let is_short = paragraph.lines <= 2 && paragraph.text.chars().count() <= MAX_HEADING_CHARS;
        match paragraph.size / body {
            ratio if is_short && ratio >= 1.6 => Some(1),
            ratio if is_short && ratio >= 1.25 => Some(2),
            _ => None,
        }
    });
    let mut inlines = Vec::new();
    push_long_text(&mut inlines, &paragraph.text)?;
    Ok(match level {
        Some(level) => Block::header(level.into(), Attr::default(), inlines),
        None => Block::Para(inlines),
    })
}

fn body_size(pieces: &[Piece]) -> f32 {
    let mut sizes: Vec<(f32, usize)> = pieces
        .iter()
        .map(|piece| (piece.size, piece.text.chars().count()))
        .collect();
    sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
    sizes.dedup_by(|next, size| {
        let is_same = next.0 - size.0 < 0.1;
        size.1 += if is_same { next.1 } else { 0 };
        is_same
    });
    let body = sizes.into_iter().rev().max_by_key(|&(_, chars)| chars);
    body.map_or(1.0, |(size, _)| size)
}

fn ruled_table(
    table: &Ruled,
    cells: Vec<Vec<Piece>>,
    budget: &mut Budget,
) -> Result<Option<Block>, Failure> {
    if cells.iter().all(Vec::is_empty) {
        return Ok(None);
    }
    let cells = cells.into_iter().zip(&table.places).map(|(pieces, place)| {
        let mut inlines = Vec::new();
        let edge = |column: usize| table.columns.get(column).copied();
        let cell = edge(place.column).zip(edge(place.column + place.col_span));
        for paragraph in paragraphs(joined(lines(pieces)), cell) {
            if !inlines.is_empty() {
                inlines.push(Inline::LineBreak);
            }
            push_long_text(&mut inlines, &paragraph.text)?;
        }
        let content = if inlines.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(inlines)]
        };
        Ok(Placed::new(*place, content))
    });
    grid::table(Size::of(table), 0, Vec::new(), collect(cells)?, budget).map(Some)
}

impl Line {
    fn is_vertical(&self) -> bool {
        let mut chars = self.text.chars();
        chars.next().is_some_and(is_wide) && chars.next().is_none()
    }

    fn append(&mut self, next: &Line) {
        let gap = next.left - self.right;
        let is_dense = gap < self.size && touches_wide(&self.text, &next.text, |a, b| a && b);
        if gap > 0.15 * self.size && !is_dense {
            self.text.push(' ');
        }
        self.text.push_str(&next.text);
        self.right = self.right.max(next.right);
    }
}

fn touches_wide(before: &str, after: &str, join: fn(bool, bool) -> bool) -> bool {
    join(
        before.chars().next_back().is_some_and(is_wide),
        after.chars().next().is_some_and(is_wide),
    )
}

fn lines(mut pieces: Vec<Piece>) -> Vec<Vec<Line>> {
    const GAP: f32 = 2.0;
    pieces.sort_by(|a, b| a.baseline.total_cmp(&b.baseline));
    let mut rows: Vec<Vec<Line>> = Vec::new();
    for piece in pieces {
        let line = Line {
            text: piece.text,
            left: piece.left,
            right: piece.right,
            baseline: piece.baseline,
            size: piece.size,
            has_gap: false,
        };
        match rows.last_mut() {
            Some(row)
                if row.first().is_some_and(|first| {
                    line.baseline - first.baseline <= 0.4 * first.size.min(line.size)
                }) =>
            {
                row.push(line);
            }
            _ => rows.push(vec![line]),
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
        row.dedup_by(|next, line| {
            let is_near = next.left - line.right <= GAP * next.size;
            if is_near {
                line.append(next);
            }
            is_near
        });
    }
    rows
}

fn joined(rows: Vec<Vec<Line>>) -> Vec<Line> {
    let rows = rows.into_iter().filter_map(|row| {
        row.into_iter().reduce(|mut line, next| {
            line.append(&next);
            line.has_gap = true;
            line
        })
    });
    rows.collect()
}

/// The columns of a newspaper have long lines on the two sides of one gap. The
/// names and the values of a form also have a gap, but they have short lines.
fn columns(rows: Vec<Vec<Line>>) -> Vec<Vec<Line>> {
    let Some(gap) = column_gap(&rows) else {
        return vec![joined(rows)];
    };
    let mut columns = Vec::new();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for row in rows {
        if row.iter().any(|line| line.left < gap && line.right > gap) {
            columns.push(std::mem::take(&mut left));
            columns.push(std::mem::take(&mut right));
            columns.push(joined(vec![row]));
            continue;
        }
        let (before, after) = row.into_iter().partition(|line| line.left < gap);
        left.extend(joined(vec![before]));
        right.extend(joined(vec![after]));
    }
    columns.extend([left, right]);
    columns.retain(|column| !column.is_empty());
    columns
}

fn column_gap(rows: &[Vec<Line>]) -> Option<f32> {
    const MAX_GAPS: usize = 64;
    const MIN_LINES: usize = 6;
    const MIN_CHARS: f32 = 12.0;
    let lines = || rows.iter().flatten();
    let mut gaps: Vec<f32> = lines().map(|line| line.left - line.size / 2.0).collect();
    gaps.sort_by(f32::total_cmp);
    gaps.dedup_by(|next, gap| *next - *gap < 1.0);
    if gaps.len() > MAX_GAPS {
        return None;
    }
    let is_long = |lines: &[&Line]| {
        let widths = lines
            .iter()
            .map(|line| (line.right - line.left) / line.size);
        lines.len() >= MIN_LINES && widths.sum::<f32>() >= MIN_CHARS * lines.len() as f32
    };
    let crossing = |gap: f32| {
        let (across, aside): (Vec<&Line>, Vec<&Line>) =
            lines().partition(|line| line.left < gap && line.right > gap);
        let (left, right): (Vec<&Line>, Vec<&Line>) =
            aside.into_iter().partition(|line| line.left < gap);
        let is_gap = is_long(&left) && is_long(&right) && across.len() * 4 <= left.len();
        is_gap.then_some((across.len(), gap))
    };
    let best = gaps.into_iter().filter_map(crossing);
    best.min_by_key(|&(across, _)| across).map(|(_, gap)| gap)
}

/// A full line of a cell goes to the right edge of the cell and covers most of
/// its width. A full line of other text is as long as the longest line of its
/// size.
fn paragraphs(lines: Vec<Line>, cell: Option<(f32, f32)>) -> Vec<Paragraph> {
    let left = lines.iter().map(|line| line.left).fold(f32::MAX, f32::min);
    let is_vertical = lines.iter().all(Line::is_vertical);
    let size_key = |line: &Line| (line.size * 10.0).round() as i32;
    let mut rights: BTreeMap<i32, f32> = BTreeMap::new();
    for line in &lines {
        let right = rights.entry(size_key(line)).or_insert(line.right);
        *right = right.max(line.right);
    }
    let mut paragraphs: Vec<Paragraph> = Vec::new();
    let mut last: Option<Line> = None;
    for line in lines {
        let continues = last.as_ref().is_some_and(|last| {
            let right =
                cell.map_or_else(|| rights.get(&size_key(last)).copied(), |cell| Some(cell.1));
            let is_wide_enough =
                cell.is_none_or(|(left, right)| last.right - last.left >= 0.6 * (right - left));
            (is_wide_enough || is_vertical)
                && !(line.has_gap || last.has_gap)
                && (line.size - last.size).abs() <= 0.1 * last.size
                && line.baseline - last.baseline <= 2.2 * last.size
                && right.is_some_and(|right| last.right >= right - 2.0 * last.size)
                && line.left <= left + 0.5 * last.size
        });
        match paragraphs.last_mut() {
            Some(paragraph) if continues => {
                if !touches_wide(&paragraph.text, &line.text, |a, b| a || b) {
                    paragraph.text.push(' ');
                }
                paragraph.text.push_str(&line.text);
                paragraph.lines += 1;
            }
            _ => paragraphs.push(Paragraph {
                text: line.text.clone(),
                top: line.baseline - line.size,
                size: line.size,
                lines: 1,
            }),
        }
        last = Some(line);
    }
    paragraphs
}
