use std::ops::Range;

use crate::geometry::{GridLine, Interval};
use crate::grid::{Cell, Column, Row, TableGrid};
use crate::inner_split::{Token, columns, hits, runs_on};
use crate::rules::{ALIGN_PT, CROSS_PT, Region};
use crate::words::{Chunk, Line, usual_em};

mod headings;

pub(crate) const SEPARATOR_COVER: f32 = 0.8;
const LABEL_LEADING_EM: f32 = 0.6;
const LABEL_WORDS: usize = 8;
const GUTTER_SLACK_EM: f32 = 0.3;

pub(crate) struct Section {
    lines: Vec<Line>,
    frame: Interval,
    separators: Vec<f32>,
    across: Vec<GridLine>,
    walls: Vec<GridLine>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineClass {
    Data,
    Heading,
    Single,
}

pub(crate) fn class_of(chunks: &[Chunk<'_>]) -> LineClass {
    let placeholders = chunks.iter().filter(|chunk| chunk.is_placeholder()).count();
    if chunks.len() < 2 {
        LineClass::Single
    } else if chunks.iter().any(Chunk::is_quantity) || placeholders >= 2 {
        LineClass::Data
    } else {
        LineClass::Heading
    }
}

struct Band {
    lines: Range<usize>,
    data: usize,
    headings: usize,
}

impl Band {
    fn is_data(&self) -> bool {
        self.data > 0 && self.headings <= self.data
    }
}

struct Slot<'l> {
    first: usize,
    last: usize,
    chunks: Vec<(usize, Chunk<'l>)>,
}

struct Draft<'l> {
    lines: Range<usize>,
    slots: Vec<Slot<'l>>,
}

impl Section {
    pub(crate) fn open(lines: Vec<Line>, rules: Vec<GridLine>) -> Option<Self> {
        let mut frame = lines.first()?.x();
        for line in &lines {
            frame = frame.union(line.x());
        }
        let (full, across): (Vec<_>, Vec<_>) = rules
            .into_iter()
            .partition(|line| line.extent().overlap(frame) >= SEPARATOR_COVER * frame.width());
        Some(Self {
            lines,
            frame,
            separators: full.iter().map(|line| line.at).collect(),
            across,
            walls: Vec::new(),
        })
    }

    pub(crate) fn walled(lines: Vec<Line>, region: Region) -> Self {
        let mut separators: Vec<f32> = region.across.iter().map(|line| line.at).collect();
        weavon_base::sort::sort_by(&mut separators, f32::total_cmp);
        separators.dedup_by(|later, earlier| *later - *earlier <= ALIGN_PT);
        Self {
            lines,
            frame: region.x,
            separators,
            across: region.across,
            walls: region.walls,
        }
    }

    fn walls_at(&self, y: f32) -> Vec<f32> {
        let mut walls: Vec<f32> = Vec::new();
        for wall in &self.walls {
            if wall.from - CROSS_PT <= y && y <= wall.to + CROSS_PT {
                walls.push(wall.at);
            }
        }
        weavon_base::sort::sort_by(&mut walls, f32::total_cmp);
        walls
    }

    fn chunks(&self, line: usize) -> Vec<Chunk<'_>> {
        let line = &self.lines[line];
        line.chunks(&self.walls_at(line.y.center()))
    }

    fn bands(&self) -> Vec<Band> {
        let mut bands: Vec<(usize, Band)> = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            let middle = line.y.center();
            let id = self.separators.partition_point(|&at| at <= middle);
            if bands.last().is_none_or(|&(last, _)| last != id) {
                let band = Band {
                    lines: index..index,
                    data: 0,
                    headings: 0,
                };
                bands.push((id, band));
            }
            if let Some((_, band)) = bands.last_mut() {
                band.lines.end = index + 1;
                match class_of(&self.chunks(index)) {
                    LineClass::Data => band.data += 1,
                    LineClass::Heading => band.headings += 1,
                    LineClass::Single => {}
                }
            }
        }
        bands.into_iter().map(|(_, band)| band).collect()
    }

    pub(crate) fn split_at_headings(self) -> Vec<Self> {
        let mut starts = vec![0];
        let (mut has_data, mut pending) = (false, None);
        for band in self.bands() {
            if band.is_data() {
                has_data |= band.data >= 2;
                pending = None;
            } else {
                let start = *pending.get_or_insert(band.lines.start);
                if has_data && band.headings > 0 {
                    starts.push(start);
                    has_data = false;
                }
            }
        }
        let mut sections = Vec::with_capacity(starts.len());
        let mut lines = self.lines;
        for &start in starts.iter().rev() {
            sections.push(Self {
                lines: lines.split_off(start),
                frame: self.frame,
                separators: self.separators.clone(),
                across: self.across.clone(),
                walls: self.walls.clone(),
            });
        }
        sections.reverse();
        sections
    }

    pub(crate) fn build(&self, max_cells: usize) -> Option<TableGrid> {
        if self.lines.is_empty() {
            return None;
        }
        let bands = self.bands();
        let body = self.body_start(&bands)..self.lines.len();
        let lines: Vec<&Line> = self.lines.iter().collect();
        let em = usual_em(&lines);
        let columns = self.columns(body.clone(), em)?;
        if self.lines.len().checked_mul(columns.len())? > max_cells {
            return None;
        }
        let mut drafts = self.header_rows(body.start, &columns);
        let header_rows = drafts.len();
        drafts.extend(self.body_rows(&bands, body.start, &columns, em));
        let first = self.lines.get(drafts.first()?.lines.start)?;
        let mut y = first.y;
        let mut rows = Vec::with_capacity(drafts.len());
        for draft in drafts {
            let row_y = self.y_of(draft.lines);
            y = y.union(row_y);
            rows.push(Row {
                y: row_y,
                source: 0,
                cells: draft.slots.into_iter().map(Slot::into_cell).collect(),
            });
        }
        Some(TableGrid {
            x: self.frame,
            y,
            em,
            columns,
            rows,
            header_rows,
        })
    }

    pub(crate) fn is_one_line_with_no_border(&self) -> bool {
        let [line] = self.lines.as_slice() else {
            return false;
        };
        let middle = line.y.center();
        let is_enclosed = self.separators.iter().any(|&at| at < middle)
            && self.separators.iter().any(|&at| at > middle);
        self.walls.is_empty() && !is_enclosed
    }

    fn y_of(&self, lines: Range<usize>) -> Interval {
        let mut y = self.lines[lines.start].y;
        for line in &self.lines[lines] {
            y = y.union(line.y);
        }
        y
    }

    #[inline(never)]
    fn body_start(&self, bands: &[Band]) -> usize {
        let Some(band) = bands.iter().find(|band| band.is_data()) else {
            return 0;
        };
        let mut start = band.lines.start;
        for index in band.lines.clone() {
            match class_of(&self.chunks(index)) {
                LineClass::Data => break,
                LineClass::Heading => start = index + 1,
                LineClass::Single if self.lines[index].is_tight_heading() => start = index + 1,
                LineClass::Single => {}
            }
        }
        start
    }

    #[inline(never)]
    fn columns(&self, body: Range<usize>, em: f32) -> Option<Vec<Column>> {
        let mut borders = vec![self.frame.lo];
        borders.extend(self.long_walls(self.y_of(body.clone())));
        borders.push(self.frame.hi);
        let has_data = body
            .clone()
            .any(|index| class_of(&self.chunks(index)) == LineClass::Data);
        let mut frames: Vec<FrameText> = Vec::new();
        frames.resize_with(borders.len() - 1, FrameText::default);
        for index in body {
            let chunks = self.chunks(index);
            let is_row = !has_data || class_of(&chunks) == LineClass::Data;
            let mut before = usize::MAX;
            for chunk in chunks {
                let frame = borders
                    .partition_point(|&border| border <= chunk.x.center())
                    .clamp(1, frames.len())
                    - 1;
                let text = &mut frames[frame];
                text.ink = Some(text.ink.map_or(chunk.x, |ink| ink.union(chunk.x)));
                if is_row {
                    text.tokens.push(Token::new(&chunk, index));
                }
                if frame != before && chunk.words.len() >= LABEL_WORDS {
                    text.prose_lines += 1;
                }
                before = frame;
            }
        }
        let is_grid = frames.len() > 1;
        let mut out = Vec::new();
        for (pair, text) in borders.windows(2).zip(frames) {
            let frame = Interval::new(pair[0], pair[1]);
            match columns(text.tokens, em, text.prose_lines) {
                Some(inks) => push_inner_columns(frame, &inks, &mut out),
                None => out.push(Column {
                    frame,
                    ink: text.ink,
                }),
            }
        }
        (is_grid || out.len() > 1).then_some(out)
    }

    fn long_walls(&self, y: Interval) -> Vec<f32> {
        let mut walls: Vec<(f32, f32)> = Vec::new();
        for wall in &self.walls {
            let length = wall.extent().overlap(y).max(0.0);
            match walls.last_mut() {
                Some((at, sum)) if wall.at - *at <= ALIGN_PT => *sum += length,
                _ => walls.push((wall.at, length)),
            }
        }
        walls.retain(|&(_, length)| length * 2.0 >= y.width());
        walls.into_iter().map(|(at, _)| at).collect()
    }

    #[inline(never)]
    fn body_rows(
        &self,
        bands: &[Band],
        start: usize,
        columns: &[Column],
        em: f32,
    ) -> Vec<Draft<'_>> {
        let with_data = bands.iter().filter(|band| band.data > 0).count();
        let with_rows = bands.iter().filter(|band| band.data > 1).count();
        let is_row_ruled = if with_data == 0 {
            !self.walls.is_empty()
        } else {
            with_data >= 2 && with_rows * 4 <= with_data
        };
        let mut rows = Vec::new();
        for band in bands {
            let lines = band.lines.start.max(start)..band.lines.end;
            if lines.is_empty() {
                continue;
            }
            if (is_row_ruled && band.data < 2) || self.has_prose_cell(lines.clone(), columns) {
                rows.push(Draft {
                    slots: self.place(lines.clone(), columns),
                    lines,
                });
                continue;
            }
            let singles = lines.map(|index| Draft {
                lines: index..index + 1,
                slots: self.place(index..index + 1, columns),
            });
            self.join_labels(singles.collect(), columns, em, &mut rows);
        }
        rows
    }

    fn has_prose_cell(&self, lines: Range<usize>, columns: &[Column]) -> bool {
        if self.walls.is_empty() || lines.len() < 2 {
            return false;
        }
        let mut tokens: Vec<Vec<Token>> = vec![Vec::new(); columns.len()];
        let mut words = vec![0; columns.len()];
        for index in lines.clone() {
            for slot in self.place(index..index + 1, columns) {
                for (_, chunk) in &slot.chunks {
                    tokens[slot.first].push(Token::new(chunk, index));
                    words[slot.first] += chunk.words.len();
                }
            }
        }
        tokens.iter().zip(words).any(|(tokens, words)| {
            tokens.len() == lines.len() && words >= 4 * tokens.len() && runs_on(tokens)
        })
    }

    fn join_labels<'s>(
        &'s self,
        singles: Vec<Draft<'s>>,
        columns: &[Column],
        em: f32,
        rows: &mut Vec<Draft<'s>>,
    ) {
        let label = label_column(&singles, columns.len());
        let first = rows.len();
        for row in singles {
            let joined = rows[first..].last_mut().filter(|above| {
                let gap = self.lines[row.lines.start].y.lo - self.lines[above.lines.end - 1].y.hi;
                gap <= LABEL_LEADING_EM * em
                    && label.is_some_and(|label| continues_label(above, &row, label))
            });
            if let Some(above) = joined {
                above.lines.end = row.lines.end;
                above.slots = self.place(above.lines.clone(), columns);
            } else {
                rows.push(row);
            }
        }
    }

    fn place(&self, lines: Range<usize>, columns: &[Column]) -> Vec<Slot<'_>> {
        let mut slots: Vec<Slot<'_>> = Vec::new();
        for index in lines {
            let walls = self.walls_at(self.lines[index].y.center());
            for chunk in self.lines[index].chunks(&walls) {
                let reach = reach(chunk.x, &walls, columns);
                for part in split_at_gutters(chunk, &columns[reach.clone()]) {
                    add(&mut slots, touched(part.x, &reach, columns), index, part);
                }
            }
        }
        weavon_base::sort::sort_by_key(&mut slots, |slot| slot.first);
        slots
    }
}

fn reach(x: Interval, walls: &[f32], columns: &[Column]) -> Range<usize> {
    let side = walls.partition_point(|&wall| wall <= x.center());
    let left = side.checked_sub(1).map_or(f32::NEG_INFINITY, |i| walls[i]);
    let right = walls.get(side).copied().unwrap_or(f32::INFINITY);
    let start = columns.partition_point(|column| column.frame.center() < left);
    let end = columns.partition_point(|column| column.frame.center() <= right);
    if start < end {
        start..end
    } else {
        0..columns.len()
    }
}

fn touched(x: Interval, reach: &Range<usize>, columns: &[Column]) -> (usize, usize) {
    let (first, last) = locate(x, &columns[reach.clone()]);
    (reach.start + first, reach.start + last)
}

#[derive(Default)]
struct FrameText {
    ink: Option<Interval>,
    tokens: Vec<Token>,
    prose_lines: usize,
}

fn push_inner_columns(frame: Interval, inks: &[Interval], out: &mut Vec<Column>) {
    let mut left = frame.lo;
    for (index, &ink) in inks.iter().enumerate() {
        let right = inks
            .get(index + 1)
            .map_or(frame.hi, |next| ink.hi.midpoint(next.lo));
        out.push(Column {
            frame: Interval::new(left, right),
            ink: Some(ink),
        });
        left = right;
    }
}

fn label_column(rows: &[Draft<'_>], columns: usize) -> Option<usize> {
    let mut texts = vec![(0, 0); columns];
    for row in rows {
        for slot in &row.slots {
            let count = &mut texts[slot.first];
            count.1 += 1;
            count.0 += usize::from(!slot.chunks[0].1.is_value());
        }
    }
    let is_label = |&(texts, all): &(usize, usize)| all > 0 && texts * 2 > all;
    let first = texts.iter().position(is_label)?;
    let more = texts[first + 1..]
        .iter()
        .take_while(|count| is_label(count));
    Some(first + more.count())
}

fn continues_label(above: &Draft<'_>, row: &Draft<'_>, label: usize) -> bool {
    let at_label = |draft: &Draft<'_>| draft.slots.iter().position(|slot| slot.last == label);
    let (Some(upper), Some(lower)) = (at_label(above), at_label(row)) else {
        return is_open_cell(above, row);
    };
    let (Some((_, upper_text)), Some((_, lower_text))) = (
        above.slots[upper].chunks.last(),
        row.slots[lower].chunks.first(),
    ) else {
        return false;
    };
    let has_values = |draft: &Draft<'_>| draft.slots.iter().any(|slot| slot.first > label);
    if has_values(above) && has_values(row) {
        return false;
    }
    let runs_on = lower_text.starts_lowercase() && !upper_text.ends_sentence();
    let only_first_has_number = upper > 0 && lower == 0 && label > 0;
    runs_on || (only_first_has_number && has_values(row)) || is_open_cell(above, row)
}

fn is_open_cell(above: &Draft<'_>, row: &Draft<'_>) -> bool {
    let [slot] = above.slots.as_slice() else {
        return false;
    };
    let is_open = slot.chunks.last().is_some_and(|(_, text)| text.ends_open());
    is_open && row.slots.iter().any(|below| below.first == slot.first)
}

fn add<'l>(
    slots: &mut Vec<Slot<'l>>,
    (first, last): (usize, usize),
    line: usize,
    chunk: Chunk<'l>,
) {
    let chunks = vec![(line, chunk)];
    merge(
        slots,
        Slot {
            first,
            last,
            chunks,
        },
    );
}

fn merge<'l>(slots: &mut Vec<Slot<'l>>, mut slot: Slot<'l>) {
    let mut index = 0;
    while index < slots.len() {
        if slots[index].first <= slot.last && slot.first <= slots[index].last {
            let mut other = slots.remove(index);
            slot.first = slot.first.min(other.first);
            slot.last = slot.last.max(other.last);
            other.chunks.append(&mut slot.chunks);
            slot.chunks = other.chunks;
        } else {
            index += 1;
        }
    }
    slots.push(slot);
}

fn locate(x: Interval, columns: &[Column]) -> (usize, usize) {
    let ink = |column: &Column| column.ink.unwrap_or(column.frame);
    if let Some(found) = hits(columns.iter().map(ink), x) {
        return found;
    }
    let mut nearest = (0, f32::INFINITY);
    for (index, column) in columns.iter().enumerate() {
        let distance = -ink(column).overlap(x);
        if distance < nearest.1 {
            nearest = (index, distance);
        }
    }
    (nearest.0, nearest.0)
}

fn split_at_gutters<'l>(chunk: Chunk<'l>, columns: &[Column]) -> Vec<Chunk<'l>> {
    let inks = || columns.iter().filter_map(|column| column.ink);
    chunk.split_where(|left, right| {
        let slack = GUTTER_SLACK_EM * left.em.max(right.em);
        (left.kind.is_value() || right.kind.is_value())
            && inks().zip(inks().skip(1)).any(|(before, after)| {
                left.x.hi <= after.lo + slack
                    && right.x.lo >= before.hi - slack
                    && before.shares_column(left.x)
                    && after.shares_column(right.x)
            })
    })
}

impl Slot<'_> {
    fn into_cell(self) -> Cell {
        let (mut text, mut pieces) = (String::new(), Vec::new());
        let mut before = None;
        for (line, chunk) in self.chunks {
            for word in chunk.words {
                match before {
                    Some(last) if last != line => text.push('\n'),
                    Some(_) => text.push(' '),
                    None => {}
                }
                before = Some(line);
                text.push_str(&word.text);
                pieces.extend_from_slice(&word.pieces);
            }
        }
        Cell {
            column: self.first,
            col_span: self.last - self.first + 1,
            text,
            pieces,
        }
    }
}
