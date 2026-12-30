//! Splits the text inside one ruled cell into its columns.
//!
//! Many statistical tables draw a line around a block of numbers and no line
//! between the numbers. All text between two drawn lines is then one cell.
//! This module finds the columns from the white space.
//!
//! A gap of one em separates a column of text from its neighbour. Two numbers
//! need only a gap that is wider than a normal space.

use crate::geometry::{Interval, SpanBox};
use crate::grid::TableGrid;
use crate::section::Section;
use crate::words::{COLUMN_GAP_EM, Chunk, lines};

const MAX_COLUMNS: usize = 512;
const LABEL_INDENT_EM: f32 = 4.0;
const PROSE_CELL_WORDS: usize = 5;

/// Finds the rows and the columns inside one ruled cell.
///
/// Returns `None` when the text is one cell, for example a paragraph, a list
/// or one number. One line of text is one cell unless it has at least three
/// parts, with a number in them and with a gap of one em between each two.
/// The grid has at most `max_cells` positions. A larger one stays one cell.
///
/// ```
/// use weavon_table_split::{SpanBox, split_cell};
///
/// let word = |text, x0, y0| SpanBox { x0, y0, x1: x0 + 20.0, y1: y0 + 9.0, font_size: 9.0, text };
/// let cell = [
///     word("102.0", 175.0, 322.0), word("102.3", 208.0, 322.0),
///     word("100.6", 175.0, 332.0), word("101.0", 208.0, 332.0),
/// ];
/// let grid = split_cell(&cell, 1_000).ok_or("one cell")?;
/// assert_eq!(grid.texts(), [["102.0", "102.3"], ["100.6", "101.0"]]);
/// # Ok::<(), &str>(())
/// ```
pub fn split_cell(spans: &[SpanBox<'_>], max_cells: usize) -> Option<TableGrid> {
    Section::open(lines(spans, &[]), Vec::new())?.build(max_cells)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Token {
    x: Interval,
    row: usize,
    words: usize,
    is_value: bool,
    is_list_mark: bool,
    starts_lowercase: bool,
    ends_sentence: bool,
}

impl Token {
    pub(crate) fn new(chunk: &Chunk<'_>, row: usize) -> Self {
        Self {
            x: chunk.x,
            row,
            words: chunk.words.len(),
            is_value: chunk.is_value(),
            is_list_mark: chunk.is_list_mark(),
            starts_lowercase: chunk.starts_lowercase(),
            ends_sentence: chunk.ends_sentence(),
        }
    }
}

struct Track {
    ink: Interval,
    rows: Vec<usize>,
    tokens: Vec<Token>,
}

impl Track {
    fn new(token: Token) -> Self {
        Self {
            ink: token.x,
            rows: vec![token.row],
            tokens: vec![token],
        }
    }

    fn push(&mut self, token: Token) {
        self.ink = self.ink.union(token.x);
        if let Err(at) = self.rows.binary_search(&token.row) {
            self.rows.insert(at, token.row);
        }
        self.tokens.push(token);
    }

    fn join(&mut self, other: Self) {
        self.ink = self.ink.union(other.ink);
        self.rows.extend_from_slice(&other.rows);
        weavon_base::sort::sort_unstable(&mut self.rows);
        self.rows.dedup();
        self.tokens.extend(other.tokens);
    }

    fn holds_values(&self) -> bool {
        let values = self.tokens.iter().filter(|token| token.is_value).count();
        values * 5 >= self.tokens.len() * 3
    }

    fn is_list_marks(&self) -> bool {
        self.tokens.iter().all(|token| token.is_list_mark)
    }
}

pub(crate) fn columns(tokens: Vec<Token>, em: f32, prose_lines: usize) -> Option<Vec<Interval>> {
    let mut tracks = tracks(tokens)?;
    join_neighbours_with_no_shared_row(&mut tracks, em);
    is_tabular(&tracks, em, prose_lines).then(|| tracks.iter().map(|track| track.ink).collect())
}

fn tracks(mut tokens: Vec<Token>) -> Option<Vec<Track>> {
    weavon_base::sort::sort_by(&mut tokens, |a, b| {
        (a.x.width().total_cmp(&b.x.width())).then(a.x.lo.total_cmp(&b.x.lo))
    });
    let mut tracks: Vec<Track> = Vec::new();
    let mut wide = Vec::new();
    for token in tokens {
        match hits(tracks.iter().map(|track| track.ink), token.x) {
            None => {
                let at = tracks.partition_point(|track| track.ink.lo <= token.x.lo);
                tracks.insert(at, Track::new(token));
                if tracks.len() > MAX_COLUMNS {
                    return None;
                }
            }
            Some((first, last)) if first == last => tracks[first].push(token),
            Some(_) => wide.push(token),
        }
    }
    loop {
        let before = wide.len();
        wide.retain(|&token| {
            let inks = tracks.iter().map(|track| track.ink);
            let Some((first, last)) = hits(inks, token.x) else {
                return true;
            };
            if !share_no_row(&tracks[first..=last], token.row) {
                return true;
            }
            let others: Vec<Track> = tracks.drain(first + 1..=last).collect();
            tracks[first].push(token);
            for other in others {
                tracks[first].join(other);
            }
            false
        });
        if wide.len() == before {
            return Some(tracks);
        }
    }
}

pub(crate) fn hits(columns: impl Iterator<Item = Interval>, x: Interval) -> Option<(usize, usize)> {
    let mut found = None;
    for (index, column) in columns.enumerate() {
        if column.shares_column(x) {
            let (first, _) = found.unwrap_or((index, index));
            found = Some((first, index));
        }
    }
    found
}

fn share_no_row(tracks: &[Track], row: usize) -> bool {
    if tracks.len() < 2 {
        return true;
    }
    let mut seen = vec![row];
    for track in tracks {
        seen.extend_from_slice(&track.rows);
    }
    weavon_base::sort::sort_unstable(&mut seen);
    seen.windows(2).all(|pair| pair[0] != pair[1])
}

fn rows_disjoint(left: &[usize], right: &[usize]) -> bool {
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        match left[i].cmp(&right[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => return false,
        }
    }
    true
}

fn join_neighbours_with_no_shared_row(tracks: &mut Vec<Track>, em: f32) {
    let mut index = 1;
    while index < tracks.len() {
        let (left, right) = (&tracks[index - 1], &tracks[index]);
        let limit = if left.holds_values() || right.holds_values() {
            COLUMN_GAP_EM
        } else {
            LABEL_INDENT_EM
        };
        let near = right.ink.lo - left.ink.hi < limit * em;
        if near && rows_disjoint(&left.rows, &right.rows) {
            let right = tracks.remove(index);
            tracks[index - 1].join(right);
        } else {
            index += 1;
        }
    }
}

fn is_tabular(tracks: &[Track], em: f32, prose_lines: usize) -> bool {
    let Some((first, others)) = tracks.split_first().filter(|(_, rest)| !rest.is_empty()) else {
        return false;
    };
    let mut filled: Vec<usize> = Vec::new();
    for track in tracks {
        for &row in &track.rows {
            if filled.len() <= row {
                filled.resize(row + 1, 0);
            }
            filled[row] += 1;
        }
    }
    let rows = filled.iter().filter(|&&columns| columns > 0).count();
    let full_rows = filled.iter().filter(|&&columns| columns > 1).count();
    if others.iter().any(Track::holds_values) {
        let wide_gaps = tracks
            .windows(2)
            .all(|pair| pair[1].ink.lo - pair[0].ink.hi >= COLUMN_GAP_EM * em);
        let is_clear_single_row = tracks.len() >= 3 && wide_gaps;
        return full_rows >= prose_lines
            && full_rows * 4 >= rows
            && (full_rows >= 2 || is_clear_single_row);
    }
    let tokens = tracks.iter().flat_map(|track| &track.tokens);
    let (mut words, mut count) = (0, 0);
    for token in tokens {
        words += token.words;
        count += 1;
    }
    full_rows >= 3
        && full_rows * 5 >= rows * 4
        && prose_lines == 0
        && words < PROSE_CELL_WORDS * count
        && !(tracks.len() == 2 && first.is_list_marks())
        && !tracks.iter().any(|track| runs_on(&track.tokens))
}

pub(crate) fn runs_on(tokens: &[Token]) -> bool {
    let mut lines = tokens.to_vec();
    weavon_base::sort::sort_by_key(&mut lines, |token| token.row);
    let continued = lines
        .windows(2)
        .filter(|pair| !pair[0].ends_sentence && pair[1].starts_lowercase)
        .count();
    continued * 2 > lines.len().saturating_sub(1)
}
