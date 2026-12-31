//! Column boundaries for lines, tables and figures in display space.

use crate::Rect;
use crate::sort::{sort_by_keys, total_cmp_key};

pub const GUTTER_EM: f32 = 0.85;
pub const COLUMN_EM: f32 = 6.0;
const CLOSE_STRIP_EM: f32 = 0.8;
type Gap = (f32, f32);

/// True for East Asian characters that can form a word without surrounding spaces.
pub fn is_unspaced_script(c: char) -> bool {
    matches!(
        c,
        '\u{2E80}'..='\u{2FDF}'
            | '\u{2FF0}'..='\u{303F}'
            | '\u{3040}'..='\u{312F}'
            | '\u{3190}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE10}'..='\u{FE1F}'
            | '\u{FE30}'..='\u{FE4F}'
            | '\u{FF00}'..='\u{FF9F}'
            | '\u{FFE0}'..='\u{FFE6}'
            | '\u{1B000}'..='\u{1B16F}'
            | '\u{20000}'..='\u{3134F}'
    )
}

/// TeX extension symbols hang below their origin. Use the top of the
/// surrounding text to recover the baseline of an inline delimiter.
pub fn math_baseline_offset(font: &str, text: &str) -> f32 {
    let family = font.split_once('+').map_or(font, |(_, name)| name);
    if family
        .get(..4)
        .is_some_and(|name| name.eq_ignore_ascii_case("cmex"))
        && !text.starts_with(['ˆ', '˜'])
    {
        0.8
    } else {
        0.0
    }
}

/// Vertical position of a run relative to the body of its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    Normal,
    Super,
    Sub,
}

impl Script {
    /// The rise is positive above the baseline, in the same units as the font sizes.
    pub fn from_rise(size: f32, body: f32, rise: f32) -> Self {
        if rise.abs() > 0.9 * body
            || (size > 0.88 * body && (size > 1.05 * body || rise.abs() <= 0.22 * size))
        {
            Self::Normal
        } else if rise > 0.12 * body {
            Self::Super
        } else if rise < -0.10 * body {
            Self::Sub
        } else {
            Self::Normal
        }
    }
}

/// One horizontal strip of a page, with the occupied intervals on its x axis.
pub struct LayoutRow {
    /// Bounds of all items in the strip.
    pub bbox: Rect,
    /// Left and right edges of each item.
    pub spans: Vec<(f32, f32)>,
}

/// A sequence of adjacent rows that share a reading order.
pub struct ReadingBand {
    /// Number of consecutive rows in this band.
    pub rows: usize,
    /// The x coordinates between columns, in increasing order.
    pub gutters: Vec<f32>,
}

struct StripGaps {
    free: Vec<Gap>,
    interior: Vec<Gap>,
}

fn strip_gaps(strips: &[LayoutRow], extent: Gap, em: f32) -> StripGaps {
    let mut occupied: Vec<Gap> = Vec::new();
    let mut spans: Vec<Gap> = Vec::new();
    for strip in strips {
        spans.extend_from_slice(&strip.spans);
    }
    sort_by_keys(&mut spans, &[&|gap| total_cmp_key(gap.0)]);
    for (x0, x1) in spans {
        match occupied.last_mut() {
            Some(last) if x0 < last.1 + GUTTER_EM * em => last.1 = last.1.max(x1),
            _ => occupied.push((x0, x1)),
        }
    }
    let mut free = Vec::new();
    let mut interior = Vec::new();
    let mut edge = extent.0;
    for (index, &(x0, x1)) in occupied.iter().enumerate() {
        if x0 > edge {
            free.push((edge, x0));
            let wide_sides = index > 0 && {
                let left = occupied[index - 1];
                left.1 - left.0 >= COLUMN_EM * em && x1 - x0 >= COLUMN_EM * em
            };
            if wide_sides && x0 - edge >= GUTTER_EM * em {
                interior.push((edge, x0));
            }
        }
        edge = edge.max(x1);
    }
    if extent.1 > edge {
        free.push((edge, extent.1));
    }
    StripGaps { free, interior }
}

fn intersect(a: &[Gap], b: &[Gap], em: f32) -> Vec<Gap> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (x0, x1) = (a[i].0.max(b[j].0), a[i].1.min(b[j].1));
        if x1 - x0 >= GUTTER_EM * em {
            out.push((x0, x1));
        }
        if a[i].1 < b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

fn close(upper: &LayoutRow, lower: &LayoutRow, em: f32) -> bool {
    lower.bbox.y0() - upper.bbox.y1() <= CLOSE_STRIP_EM * em
}

fn continues_column(upper: &LayoutRow, lower: &LayoutRow, em: f32) -> bool {
    close(upper, lower, em)
        && upper.bbox.x0() < lower.bbox.x1()
        && lower.bbox.x0() < upper.bbox.x1()
}

struct Span {
    start: usize,
    end: usize,
    gutters: Vec<Gap>,
}

/// Groups rows in display order into bands with consistent column boundaries.
/// A band with no gutters reads straight down the page.
pub fn reading_bands(strips: &[LayoutRow], em: f32) -> Vec<ReadingBand> {
    let mut extent = (f32::INFINITY, f32::NEG_INFINITY);
    for strip in strips {
        extent.0 = extent.0.min(strip.bbox.x0());
        extent.1 = extent.1.max(strip.bbox.x1());
    }
    let mut gaps: Vec<StripGaps> = Vec::with_capacity(strips.len());
    for strip in strips {
        gaps.push(strip_gaps(std::slice::from_ref(strip), extent, em));
    }
    let mut found = Vec::new();
    let mut index = 0;
    while index < strips.len() {
        let Some(seed) = seed(strips, &gaps, index, extent, em) else {
            index += 1;
            continue;
        };
        let floor = found.last().map_or(0, |span: &Span| span.end);
        let span = grow_span(strips, &gaps, seed, floor, em);
        index = span.end;
        if span.end - span.start > 1
            || found
                .last()
                .is_some_and(|earlier| !intersect(&earlier.gutters, &span.gutters, em).is_empty())
        {
            found.push(span);
        }
    }
    let count = strips.len();

    let mut sections = Vec::new();
    let mut add = |count: usize, gutters: Vec<Gap>| {
        if count > 0 {
            sections.push(ReadingBand {
                rows: count,
                gutters: gutters
                    .into_iter()
                    .map(|(x0, x1)| (x0 + x1) * 0.5)
                    .collect(),
            });
        }
    };
    let mut next = 0;
    for span in found {
        add(span.start - next, Vec::new());
        add(span.end - span.start, span.gutters);
        next = span.end;
    }
    add(count - next, Vec::new());
    sections
}

fn seed(
    strips: &[LayoutRow],
    gaps: &[StripGaps],
    index: usize,
    extent: Gap,
    em: f32,
) -> Option<Span> {
    if !gaps[index].interior.is_empty() {
        return Some(Span {
            start: index,
            end: index + 1,
            gutters: gaps[index].interior.clone(),
        });
    }
    let upper = &strips[index];
    let lower = strips
        .get(index + 1)
        .filter(|lower| close(upper, lower, em))?;
    let above = index.checked_sub(1).map(|above| &strips[above]);
    if above.is_some_and(|above| continues_column(above, upper, em))
        || strips
            .get(index + 2)
            .is_some_and(|below| continues_column(lower, below, em))
    {
        return None;
    }
    let gutters = strip_gaps(&strips[index..index + 2], extent, em).interior;
    (!gutters.is_empty()).then_some(Span {
        start: index,
        end: index + 2,
        gutters,
    })
}

fn grow_span(
    strips: &[LayoutRow],
    gaps: &[StripGaps],
    mut span: Span,
    floor: usize,
    em: f32,
) -> Span {
    while span.end < strips.len() {
        let end = span.end;
        let joined = intersect(&span.gutters, &gaps[end].free, em);
        let near = !gaps[end].interior.is_empty()
            || strips[end].bbox.y0() - strips[end - 1].bbox.y1() < 4.0 * em;
        if joined.is_empty() || !near {
            break;
        }
        span.gutters = joined;
        span.end += 1;
    }
    while span.start > floor {
        let start = span.start;
        let joined = intersect(&span.gutters, &gaps[start - 1].free, em);
        if joined.is_empty()
            || (!close(&strips[start - 1], &strips[start], em)
                && (strips[start - 1].spans.len() < 2
                    || strips[start].bbox.y0() - strips[start - 1].bbox.y1() >= 4.0 * em))
        {
            break;
        }
        span.gutters = joined;
        span.start -= 1;
    }
    span
}
