//! The recovery of blocks from untagged pages.
//!
//! The reader sorts the text runs into lines, top to bottom and then left
//! to right. It then reads blocks from the lines: tables from lines with
//! aligned column gaps, code blocks from monospace lines, headings from
//! short lines with a larger font, lists from lines that start with a
//! bullet or a number, and paragraphs from the other lines. A larger
//! vertical gap starts a new paragraph.
//!
//! Each pass is linear in the number of lines, after one sort of the runs.
//! A table scan that the cell budget refuses marks its lines, so no later
//! scan reads them again.

use weavon_ast::SortCold as _;
use weavon_ast::{Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle};
use weavon_core::Context;
use weavon_core::shared::str_from;

use crate::PdfResult as Result;

use super::content::{PageContent, PageGraphic, PageRule, TextRun};
use super::footnotes::{
    FootnoteEntry, attach_footnotes, is_caption_text, pair_captions, parse_footnotes,
    split_footnote_lines,
};
use super::tables::{TableScan, extract_ruled_tables, ruled_table_bboxes, scan_whitespace_table};
use super::tags::tighten;
use super::text::{Ignore, assemble_with_scripts};

mod cuts;
mod grid;
mod regions;
mod running;

use cuts::{find_horizontal_cut, find_spanning_band_split, find_vertical_cut};
use regions::{active_ruled_tables, is_prose_column_split, line_in_ruled_table};
pub(crate) use regions::{
    lines_of_refs, median_line_pitch, runs_bbox, segment_regions_with_layout,
};
use running::is_mostly_rtl;
#[cfg(test)]
use running::normalize_running_text;
pub(crate) use running::running_header_footer_runs;

/// The characters that start a bullet list item.
const BULLETS: &[char] = &[
    '\u{2022}', '\u{25E6}', '\u{25AA}', '\u{2023}', '\u{25CF}', '\u{25CB}', '\u{25A0}', '\u{2013}',
    '\u{2043}', '\u{00B7}', '-', '*',
];

/// Returns `true` for a bullet character.
pub(crate) fn is_bullet(c: char) -> bool {
    BULLETS.contains(&c)
}

/// The minimum gap between two table columns, in font sizes.
const COLUMN_GAP: f64 = 1.8;

/// Maximum recursive XY-cut depth to bound work on adversarial layouts.
const MAX_XY_CUT_DEPTH: usize = 12;

/// Minimum vertical gutter width between prose columns, in body font sizes.
const MIN_GUTTER_BODY_MULT: f64 = 1.2;

/// Minimum horizontal gap between stacked regions, in median line pitches.
const MIN_HORIZONTAL_GAP_MULT: f64 = 1.5;

/// A segmented reading-order region on an untagged page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegionKind {
    /// A full-width band (for example title, abstract, or full-width figure).
    FullWidth,
    /// One column inside a multi-column split.
    Column,
    /// Small-print footnote block below the main body.
    Footnote,
}

/// One recovered block together with its bounding box `[x0, y0, x1, y1]`.
pub(crate) struct PositionedBlock {
    /// The recovered Pandoc block.
    pub(crate) block: Block,
    /// Bounding box `[x0, y0, x1, y1]` in PDF user space (y increases upward).
    pub(crate) bbox: [f64; 4],
}

/// One segmented region of text runs in reading order.
pub(crate) struct Region<'r> {
    /// Text runs belonging to this region.
    pub(crate) runs: Vec<&'r TextRun>,
    /// Semantic kind of this region.
    pub(crate) kind: RegionKind,
}

/// Returns the median font size of the text that is not an artifact,
/// weighted by the number of characters.
pub(crate) fn body_size(contents: &[PageContent]) -> f64 {
    let mut sizes: Vec<(f64, usize)> = contents
        .iter()
        .flat_map(|content| &content.runs)
        .filter(|run| !run.is_artifact && run.font_size.is_finite() && run.font_size > 0.0)
        .map(|run| {
            (
                run.font_size,
                run.text.chars().filter(|c| !c.is_whitespace()).count(),
            )
        })
        .filter(|(_, count)| *count > 0)
        .collect();
    if sizes.is_empty() {
        return 10.0;
    }
    sizes.sort_cold_by(|a, b| a.0.total_cmp(&b.0));
    let total: usize = sizes.iter().map(|(_, count)| count).sum();
    let mut seen = 0;
    for (size, count) in &sizes {
        seen += count;
        if seen * 2 >= total {
            return *size;
        }
    }
    sizes[sizes.len() - 1].0
}

/// One line of text.
pub(crate) struct Line<'r> {
    pub(crate) runs: Vec<&'r TextRun>,
    pub(crate) y: f64,
    pub(crate) x0: f64,
    pub(crate) size: f64,
    /// The column spans: each is a range of `runs`.
    pub(crate) spans: Vec<std::ops::Range<usize>>,
}

impl<'r> Line<'r> {
    pub(crate) fn text(&self) -> String {
        self.runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(crate) fn bold(&self) -> bool {
        self.runs
            .iter()
            .all(|run| run.bold || run.text.trim().is_empty())
    }

    pub(crate) fn monospace(&self) -> bool {
        self.runs
            .iter()
            .all(|run| run.monospace || run.text.trim().is_empty())
    }

    pub(crate) fn span_start(&self, index: usize) -> f64 {
        self.spans
            .get(index)
            .and_then(|s| self.runs.get(s.start))
            .map_or(0.0, |r| r.x)
    }

    pub(crate) fn span_end(&self, index: usize) -> f64 {
        self.spans
            .get(index)
            .and_then(|s| s.end.checked_sub(1))
            .and_then(|i| self.runs.get(i))
            .map_or(0.0, |r| r.end_x)
    }

    /// Returns `true` when `run` is a raised superscript relative to this line's
    /// dominant baseline and font size.
    pub(crate) fn is_superscript(&self, run: &TextRun) -> bool {
        let size = self.size.max(0.1);
        let rise = run.y - self.y;
        (rise > 0.12 * size && run.font_size <= 0.88 * size) || rise > 0.22 * size
    }

    /// Returns this line's runs paired with their superscript flags.
    pub(crate) fn tagged_runs(&self) -> Vec<(&'r TextRun, bool)> {
        self.runs
            .iter()
            .copied()
            .map(|run| (run, self.is_superscript(run)))
            .collect()
    }

    /// Returns the runs of column span `span_idx` paired with their superscript
    /// flags.
    pub(crate) fn tagged_span_runs(&self, span_idx: usize) -> Vec<(&'r TextRun, bool)> {
        self.spans
            .get(span_idx)
            .and_then(|s| self.runs.get(s.clone()))
            .unwrap_or(&[])
            .iter()
            .copied()
            .map(|run| (run, self.is_superscript(run)))
            .collect()
    }

    /// Bounding box `[x0, y0, x1, y1]` of this line.
    fn bbox(&self) -> [f64; 4] {
        runs_bbox(&self.runs)
    }
}

/// Computes the union bounding box of a contiguous slice of lines.
fn lines_bbox(lines: &[Line<'_>]) -> [f64; 4] {
    let mut x0 = f64::INFINITY;
    let mut y0 = f64::INFINITY;
    let mut x1 = f64::NEG_INFINITY;
    let mut y1 = f64::NEG_INFINITY;
    for line in lines {
        let b = line.bbox();
        x0 = x0.min(b[0]);
        y0 = y0.min(b[1]);
        x1 = x1.max(b[2]);
        y1 = y1.max(b[3]);
    }
    if !x0.is_finite() {
        [0.0, 0.0, 0.0, 0.0]
    } else {
        [x0, y0, x1, y1]
    }
}

/// What starts a list item.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Marker {
    Bullet,
    Number(i64, ListNumberDelim),
}

fn marker(text: &str) -> Option<Marker> {
    let text = text.trim_start();
    let mut chars = text.chars();
    let first = chars.next()?;
    if is_bullet(first) {
        return match chars.next() {
            None => Some(Marker::Bullet),
            Some(c) if c.is_whitespace() => Some(Marker::Bullet),
            _ => None,
        };
    }
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() || digits.len() > 3 {
        return None;
    }
    let mut rest = str_from(text, digits.len()).chars();
    let delim = match rest.next()? {
        '.' => ListNumberDelim::Period,
        ')' => ListNumberDelim::OneParen,
        _ => return None,
    };
    match rest.next() {
        None => {}
        Some(c) if c.is_whitespace() => {}
        _ => return None,
    }
    Some(Marker::Number(digits.parse().ok()?, delim))
}

/// Removes the list marker from the start of inlines.
fn strip_marker(inlines: &mut Vec<Inline>) {
    let Some(Inline::Str(first)) = inlines.first_mut() else {
        return;
    };
    let cut = if first.starts_with(is_bullet) {
        first.chars().next().map_or(0, char::len_utf8)
    } else {
        let digits = first.chars().take_while(char::is_ascii_digit).count();
        match str_from(first, digits).chars().next() {
            Some('.' | ')') => digits + 1,
            _ => 0,
        }
    };
    first.drain(..cut);
    if first.is_empty() {
        inlines.drain(..1);
        if matches!(inlines.first(), Some(Inline::Space)) {
            inlines.drain(..1);
        }
    }
}

struct Reader<'l, 'r> {
    lines: &'l [Line<'r>],
    rules: &'l [PageRule],
    body: f64,
    /// The largest baseline distance between two lines of a paragraph.
    paragraph_gap: f64,
    cells_left: &'l mut usize,
    /// The lines before this index start no table: a scan that the cell
    /// budget refused read them.
    no_table_until: usize,
    context: &'l Context,
}

/// Returns the blocks of one untagged page. `body` is the body font size
/// of the document. Runs in `ignored` (for example repeated running headers
/// and footers) are skipped. The error is the deadline.
#[cfg(test)]
pub(crate) fn page_blocks(
    runs: &[TextRun],
    body: f64,
    cells_left: &mut usize,
    context: &Context,
) -> Result<Vec<Block>> {
    let content = PageContent {
        runs: runs.to_vec(),
        ..PageContent::default()
    };
    page_blocks_content(
        &content,
        [0.0, 0.0, 612.0, 792.0],
        None,
        body,
        cells_left,
        context,
    )
}

/// Returns the blocks of one untagged page after skipping any run indices in
/// `ignored`, segmenting multi-column regions into reading order, recovering
/// ruled and whitespace-aligned merged-cell tables, pairing figure/table
/// captions, and reattaching footnotes.
pub(crate) fn page_blocks_content(
    content: &PageContent,
    media_box: [f64; 4],
    ignored: Option<&[usize]>,
    body: f64,
    cells_left: &mut usize,
    context: &Context,
) -> Result<Vec<Block>> {
    context.check_deadline()?;
    let mut active: Vec<&TextRun> = content
        .runs
        .iter()
        .enumerate()
        .filter(|(idx, run)| {
            !run.is_artifact
                && !run.text.trim().is_empty()
                && !ignored.is_some_and(|set| set.contains(idx))
        })
        .map(|(_, run)| run)
        .collect();
    if active.is_empty() {
        return Ok(Vec::new());
    }
    let rtl = is_mostly_rtl(&active);
    let native = context.compat_mode().is_native();
    let top = media_box[3];
    let fragments;
    let anchors;
    let mut tables = std::collections::HashMap::new();
    if native && *cells_left > 0 {
        use weavon_table_split::{Axis, GridLine, Options, SpanBox, extract_tables};
        let spans: Vec<_> = active
            .iter()
            .map(|run| {
                SpanBox::from_baseline(
                    &run.text,
                    (run.x.min(run.end_x) as f32, run.x.max(run.end_x) as f32),
                    run.y as f32,
                    run.font_size as f32,
                    top as f32,
                )
            })
            .collect();
        let rules: Vec<_> = content
            .rules
            .iter()
            .map(|r| {
                let (axis, at, from, to) = if r.horizontal {
                    (Axis::Horizontal, r.y0, r.x0, r.x1)
                } else {
                    (Axis::Vertical, r.x0, r.y0, r.y1)
                };
                GridLine::from_page_space(axis, at as f32, from as f32, to as f32, top as f32)
            })
            .collect();
        let page = extract_tables(
            &spans,
            &rules,
            &Options {
                max_cells: *cells_left,
                ..Options::default()
            },
        );
        context.check_deadline()?;
        if !page.tables.is_empty() {
            fragments = grid::residual(&mut active, &page.tables, page.rest);
            active.extend(&fragments);
            anchors = page
                .tables
                .iter()
                .map(|g| grid::anchor(g, top))
                .collect::<Vec<_>>();
            for (anchor, grid) in anchors.iter().zip(page.tables) {
                *cells_left -= grid.columns.len() * grid.rows.len();
                tables.insert(std::ptr::from_ref(anchor), grid::positioned(grid, top, rtl));
                active.push(anchor);
            }
        }
    }
    let regions = segment_regions_with_layout(
        &active,
        &content.rules,
        &content.graphics,
        media_box,
        body,
        rtl,
        context,
    )?;

    let mut positioned: Vec<PositionedBlock> = Vec::new();
    let mut page_footnotes: Vec<FootnoteEntry> = Vec::new();

    for region in &regions {
        let mut region_blocks = Vec::new();
        let mut remaining_runs = Vec::new();
        if native {
            for run in &region.runs {
                if let Some(table) = tables.remove(&std::ptr::from_ref(*run)) {
                    region_blocks.push(table);
                } else {
                    remaining_runs.push(*run);
                }
            }
        } else {
            let (ruled, used) =
                extract_ruled_tables(&region.runs, &content.rules, body, cells_left, context)?;
            region_blocks.extend(ruled.into_iter().map(|rt| PositionedBlock {
                block: rt.block,
                bbox: rt.bbox,
            }));
            remaining_runs.extend(
                region
                    .runs
                    .iter()
                    .zip(used)
                    .filter_map(|(run, used)| (!used).then_some(*run)),
            );
        }
        let has_tables = !region_blocks.is_empty();
        let lines = lines_of_refs(&remaining_runs);
        let (body_lines, footnote_lines) = split_footnote_lines(
            lines,
            &content.rules,
            body,
            region.kind == RegionKind::Footnote,
        );
        if !footnote_lines.is_empty() {
            page_footnotes.extend(parse_footnotes(&footnote_lines));
        }

        if !body_lines.is_empty() {
            let mut deltas: Vec<f64> = body_lines
                .windows(2)
                .filter_map(|pair| match pair {
                    [a, b] => Some(a.y - b.y),
                    _ => None,
                })
                .filter(|delta| *delta > 0.0 && *delta < 3.0 * body)
                .collect();
            deltas.sort_cold_by(f64::total_cmp);
            let median = deltas.get(deltas.len() / 2).copied();
            let paragraph_gap = match median {
                Some(median) => (1.3 * median).min(1.55 * body).max(1.1 * body),
                None => 1.55 * body,
            };
            let mut reader = Reader {
                lines: &body_lines,
                rules: &content.rules,
                body,
                paragraph_gap,
                cells_left,
                no_table_until: if native { body_lines.len() } else { 0 },
                context,
            };
            region_blocks.extend(reader.blocks()?);
        }

        if has_tables {
            region_blocks.sort_cold_by(|a, b| b.bbox[3].total_cmp(&a.bbox[3]));
        }
        positioned.extend(region_blocks);
    }

    // Pair nearby `Table N:` captions and `Figure N:` / `Fig. N.` captions with
    // extracted tables and image/graphic bounding boxes.
    pair_captions(&mut positioned, &content.graphics, media_box, body);

    let mut out: Vec<Block> = positioned.into_iter().map(|pb| pb.block).collect();
    // Reattach footnotes to matching inline references on the page as Inline::Note.
    attach_footnotes(&mut out, page_footnotes);
    Ok(out)
}

impl Reader<'_, '_> {
    /// Returns `true` when `next` follows `line` with paragraph spacing.
    fn close(&self, line: &Line<'_>, next: &Line<'_>) -> bool {
        let delta = line.y - next.y;
        let scale = line.size.max(next.size) / self.body.max(0.1);
        delta > 0.0 && delta <= self.paragraph_gap * scale.max(1.0)
    }

    fn heading_level(&self, line: &Line<'_>) -> Option<i64> {
        let text = line.text();
        if text.chars().count() > 200 || marker(&text).is_some() || is_caption_text(&text) {
            return None;
        }
        let ratio = line.size / self.body.max(0.1);
        if ratio >= 1.6 {
            Some(1)
        } else if ratio >= 1.35 {
            Some(2)
        } else if ratio >= 1.18 || (ratio >= 1.05 && line.bold()) {
            Some(3)
        } else {
            None
        }
    }

    fn blocks(&mut self) -> Result<Vec<PositionedBlock>> {
        let mut out = Vec::new();
        let mut index = 0;
        let mut steps = 0usize;
        while index < self.lines.len() {
            steps += 1;
            if steps.is_multiple_of(1024) {
                self.context.check_deadline()?;
            }
            if index >= self.no_table_until {
                match scan_whitespace_table(
                    self.lines,
                    index,
                    self.body,
                    self.rules,
                    self.cells_left,
                ) {
                    TableScan::Table(block, count) => {
                        let bbox = lines_bbox(self.lines.get(index..index + count).unwrap_or(&[]));
                        out.push(PositionedBlock { block, bbox });
                        index += count;
                        continue;
                    }
                    TableScan::Refused(end) => self.no_table_until = end,
                    TableScan::None => {}
                }
            }
            let Some(line) = self.lines.get(index) else {
                break;
            };
            let count = if line.monospace() {
                self.code(index, &mut out)
            } else if let Some(level) = self.heading_level(line) {
                self.heading(index, level, &mut out)
            } else if let Some(marker) = marker(&line.text()) {
                self.list(index, marker, &mut out)
            } else {
                self.paragraph(index, &mut out)
            };
            index += count.max(1);
        }
        Ok(out)
    }

    fn tagged_runs(&self, lines: std::ops::Range<usize>) -> Vec<(&TextRun, bool)> {
        self.lines
            .get(lines)
            .unwrap_or(&[])
            .iter()
            .flat_map(Line::tagged_runs)
            .collect()
    }

    fn runs(&self, lines: std::ops::Range<usize>) -> Vec<&TextRun> {
        self.lines
            .get(lines)
            .unwrap_or(&[])
            .iter()
            .flat_map(|line| line.runs.iter().copied())
            .collect()
    }

    fn code(&self, start: usize, out: &mut Vec<PositionedBlock>) -> usize {
        let mut end = start + 1;
        while let (Some(prev), Some(cur)) = (self.lines.get(end - 1), self.lines.get(end))
            && cur.monospace()
            && prev.y - cur.y < 3.0 * cur.size
        {
            end += 1;
        }
        let slice = self.lines.get(start..end).unwrap_or(&[]);
        let x0 = slice
            .iter()
            .map(|line| line.x0)
            .fold(f64::INFINITY, f64::min);
        let mut text = String::new();
        for (offset, line) in slice.iter().enumerate() {
            if offset > 0 {
                text.push('\n');
            }
            let Some(&first) = line.runs.first() else {
                continue;
            };
            let chars = first.text.chars().count().max(1) as f64;
            let advance = ((first.end_x - first.x) / chars).max(0.1);
            let indent = ((line.x0 - x0) / advance).round().clamp(0.0, 200.0) as usize;
            text.extend(std::iter::repeat_n(' ', indent));
            let mut previous: Option<&TextRun> = None;
            for run in &line.runs {
                if let Some(previous) = previous {
                    let gap = ((run.x - previous.end_x) / advance)
                        .round()
                        .clamp(0.0, 200.0);
                    text.extend(std::iter::repeat_n(' ', gap as usize));
                }
                text.push_str(&run.text);
                previous = Some(run);
            }
        }
        out.push(PositionedBlock {
            block: Block::code_block(Attr::default(), text.into()),
            bbox: lines_bbox(slice),
        });
        end - start
    }

    fn heading(&self, start: usize, level: i64, out: &mut Vec<PositionedBlock>) -> usize {
        let start_size = self.lines.get(start).map_or(0.0, |l| l.size);
        let mut end = start + 1;
        while end - start < 3
            && let (Some(prev), Some(cur)) = (self.lines.get(end - 1), self.lines.get(end))
            && self.heading_level(cur) == Some(level)
            && (cur.size - start_size).abs() < 0.05 * start_size
            && self.close(prev, cur)
        {
            end += 1;
        }
        let plain = self.runs(start..end);
        let tagged = self.tagged_runs(start..end);
        let inlines = assemble_with_scripts(&tagged, Ignore::uniform(&plain));
        if !inlines.is_empty() {
            out.push(PositionedBlock {
                block: Block::header(level, Attr::default(), inlines),
                bbox: lines_bbox(self.lines.get(start..end).unwrap_or(&[])),
            });
        }
        end - start
    }

    fn list(&self, start: usize, first: Marker, out: &mut Vec<PositionedBlock>) -> usize {
        let ordered = matches!(first, Marker::Number(..));
        let mut items: Vec<std::ops::Range<usize>> = Vec::new();
        let mut index = start;
        while let Some(line) = self.lines.get(index) {
            let Some(kind) = marker(&line.text()) else {
                break;
            };
            if matches!(kind, Marker::Number(..)) != ordered {
                break;
            }
            if index > start
                && let Some(prev) = self.lines.get(index - 1)
                && !self.close_item(prev, line)
            {
                break;
            }
            let mut end = index + 1;
            while let (Some(prev), Some(next)) = (self.lines.get(end - 1), self.lines.get(end)) {
                if marker(&next.text()).is_some()
                    || next.x0 <= line.x0 + 0.3 * line.size
                    || !self.close(prev, next)
                    || self.heading_level(next).is_some()
                {
                    break;
                }
                end += 1;
            }
            items.push(index..end);
            index = end;
        }
        let mut bodies: Vec<Vec<Block>> = items
            .iter()
            .map(|range| {
                let mut inlines =
                    assemble_with_scripts(&self.tagged_runs(range.clone()), Ignore::default());
                strip_marker(&mut inlines);
                vec![Block::Para(inlines)]
            })
            .collect();
        tighten(&mut bodies);
        let block = match first {
            Marker::Number(start_number, delim) => Block::ordered_list(
                ListAttributes {
                    start: start_number,
                    style: ListNumberStyle::Decimal,
                    delim,
                },
                bodies,
            ),
            Marker::Bullet => Block::BulletList(bodies),
        };
        out.push(PositionedBlock {
            block,
            bbox: lines_bbox(self.lines.get(start..index).unwrap_or(&[])),
        });
        index - start
    }

    /// Returns `true` when a list item follows the line before with list
    /// spacing: at most two paragraph gaps.
    fn close_item(&self, line: &Line<'_>, next: &Line<'_>) -> bool {
        let delta = line.y - next.y;
        delta > 0.0 && delta <= 2.0 * self.paragraph_gap
    }

    fn paragraph(&self, start: usize, out: &mut Vec<PositionedBlock>) -> usize {
        let mut end = start + 1;
        while let (Some(previous), Some(next)) = (self.lines.get(end - 1), self.lines.get(end)) {
            let ratio = next.size / previous.size.max(0.1);
            if !self.close(previous, next)
                || !(0.85..=1.15).contains(&ratio)
                || next.monospace()
                || self.heading_level(next).is_some()
                || marker(&next.text()).is_some()
                || is_caption_text(&next.text())
                || next.spans.len() > 1
            {
                break;
            }
            end += 1;
        }
        let inlines = assemble_with_scripts(&self.tagged_runs(start..end), Ignore::default());
        if !inlines.is_empty() {
            out.push(PositionedBlock {
                block: Block::Para(inlines),
                bbox: lines_bbox(self.lines.get(start..end).unwrap_or(&[])),
            });
        }
        end - start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_need_a_space_or_their_own_run() {
        assert_eq!(marker("\u{2022} item"), Some(Marker::Bullet));
        assert_eq!(marker("\u{2022}"), Some(Marker::Bullet));
        assert_eq!(
            marker("12. item"),
            Some(Marker::Number(12, ListNumberDelim::Period))
        );
        assert_eq!(
            marker("3) item"),
            Some(Marker::Number(3, ListNumberDelim::OneParen))
        );
        assert_eq!(marker("-5 degrees"), None);
        assert_eq!(marker("1.5 litres"), None);
        assert_eq!(marker("Plain text"), None);
    }

    fn run(text: &str, x: f64, y: f64, width: f64, font_size: f64, bold: bool) -> TextRun {
        TextRun {
            text: text.to_owned(),
            x,
            y,
            end_x: x + width,
            font_size,
            bold,
            italic: false,
            monospace: false,
            mcid: None,
            is_artifact: false,
            rtl_ordered: false,
        }
    }

    fn flatten_block_texts(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .map(|b| weavon_core::shared::stringify_blocks(std::slice::from_ref(b)).into_string())
            .collect()
    }

    /// Kendall rank correlation coefficient tau between ground-truth order and
    /// recovered order of block identifiers.
    fn kendall_tau(expected: &[&str], recovered: &[String]) -> f64 {
        let positions: Vec<usize> = expected
            .iter()
            .filter_map(|needle| recovered.iter().position(|h| h.contains(needle)))
            .collect();
        let n = positions.len();
        if n < 2 {
            return 0.0;
        }
        let mut concordant = 0i64;
        let mut discordant = 0i64;
        for i in 0..n {
            for j in (i + 1)..n {
                if positions[i] < positions[j] {
                    concordant += 1;
                } else {
                    discordant += 1;
                }
            }
        }
        let pairs = (n * (n - 1) / 2) as f64;
        (concordant - discordant) as f64 / pairs
    }

    #[test]
    fn two_column_academic_paper_reads_title_left_column_then_right_column() {
        let ctx = Context::pure();
        let mut runs = Vec::new();
        // Full-width title & abstract crossing the center gutter (x = 72..540).
        runs.push(run(
            "Fast Document Layout Analysis in Two Columns",
            72.0,
            730.0,
            460.0,
            18.0,
            true,
        ));
        runs.push(run(
            "Abstract: We evaluate recursive XY-cut column recovery on born-digital papers.",
            72.0,
            700.0,
            465.0,
            10.0,
            false,
        ));

        // Left column (x = 72..292, width = 220 pt) — 8 prose lines.
        let left_lines = [
            ("1. Introduction", true, 12.0, 650.0),
            (
                "LEFT-A Academic papers place dense prose across two parallel columns.",
                false,
                10.0,
                634.0,
            ),
            (
                "Reading top to bottom across the whole page interleaves unrelated sentences.",
                false,
                10.0,
                620.0,
            ),
            (
                "A clean vertical whitespace gutter separates the left and right columns.",
                false,
                10.0,
                606.0,
            ),
            ("2. Method", true, 12.0, 576.0),
            (
                "LEFT-B Recursive XY-cut isolates full-width headers from column bands.",
                false,
                10.0,
                560.0,
            ),
            (
                "Each band splits along gutters wider than one point two body sizes.",
                false,
                10.0,
                546.0,
            ),
            (
                "Column regions then flow into standard block recovery in reading order.",
                false,
                10.0,
                532.0,
            ),
        ];
        for (text, bold, size, y) in left_lines {
            runs.push(run(text, 72.0, y, 218.0, size, bold));
        }

        // Right column (x = 316..536, width = 220 pt, gutter = 24 pt >= 1.2 * 10).
        let right_lines = [
            ("3. Evaluation", true, 12.0, 650.0),
            (
                "RIGHT-A We compare recovered block order against tagged structure trees.",
                false,
                10.0,
                634.0,
            ),
            (
                "Kendall rank correlation measures agreement across every pair of blocks.",
                false,
                10.0,
                620.0,
            ),
            (
                "Papers with mixed full-width abstracts and two columns stay strictly ordered.",
                false,
                10.0,
                606.0,
            ),
            ("4. Conclusion", true, 12.0, 576.0),
            (
                "RIGHT-B Multi-column layout recovery avoids interleaving across gutters.",
                false,
                10.0,
                560.0,
            ),
            (
                "It keeps short tables intact while reordering genuine prose columns cleanly.",
                false,
                10.0,
                546.0,
            ),
            (
                "This achieves exact reading order for born-digital academic manuscripts.",
                false,
                10.0,
                532.0,
            ),
        ];
        for (text, bold, size, y) in right_lines {
            runs.push(run(text, 316.0, y, 218.0, size, bold));
        }

        // Full-width small-print footnote below both columns.
        runs.push(run(
            "FOOTNOTE-1 Correspondence to authors at example.org across the full page width.",
            72.0,
            480.0,
            440.0,
            8.0,
            false,
        ));

        let mut cells_left = 10_000;
        let blocks = page_blocks(&runs, 10.0, &mut cells_left, &ctx).expect("layout");
        let texts = flatten_block_texts(&blocks);
        let expected = [
            "Fast Document Layout",
            "Abstract:",
            "1. Introduction",
            "LEFT-A",
            "2. Method",
            "LEFT-B",
            "3. Evaluation",
            "RIGHT-A",
            "4. Conclusion",
            "RIGHT-B",
            "FOOTNOTE-1",
        ];
        let tau = kendall_tau(&expected, &texts);
        assert!(
            tau >= 0.99,
            "expected Kendall tau >= 0.99, got {tau}; blocks={texts:?}"
        );
    }

    #[test]
    fn rtl_two_column_page_reads_right_column_before_left_column() {
        let ctx = Context::pure().with_compat(weavon_core::CompatMode::Native);
        let mut runs = Vec::new();
        for (i, y) in [680.0, 666.0, 652.0, 638.0].into_iter().enumerate() {
            runs.push(run(
                &format!("العمود الايمن السطر رقم {i} من النص العربي المتصل في هذه الفقرة"),
                316.0,
                y,
                220.0,
                10.0,
                false,
            ));
            runs.push(run(
                &format!("العمود الايسر السطر رقم {i} من النص العربي الثاني بعد العمود الاول"),
                72.0,
                y,
                220.0,
                10.0,
                false,
            ));
        }
        let mut cells_left = 10_000;
        let blocks = page_blocks(&runs, 10.0, &mut cells_left, &ctx).expect("layout");
        let texts = flatten_block_texts(&blocks);
        let pos_right = texts
            .iter()
            .position(|t| t.contains("الايمن"))
            .expect("right col");
        let pos_left = texts
            .iter()
            .position(|t| t.contains("الايسر"))
            .expect("left col");
        assert!(
            pos_right < pos_left,
            "RTL must read right column first: {texts:?}"
        );
    }

    #[test]
    fn three_column_newsletter_reads_left_middle_right() {
        let ctx = Context::pure();
        let mut runs = Vec::new();
        for (col_idx, (tag, x)) in [("COL1", 40.0), ("COL2", 220.0), ("COL3", 400.0)]
            .into_iter()
            .enumerate()
        {
            for (line_idx, y) in [680.0, 666.0, 652.0, 638.0].into_iter().enumerate() {
                runs.push(run(
                    &format!("{tag} line {line_idx} newsletter column {col_idx} prose words here"),
                    x,
                    y,
                    150.0,
                    10.0,
                    false,
                ));
            }
        }
        let mut cells_left = 10_000;
        let blocks = page_blocks(&runs, 10.0, &mut cells_left, &ctx).expect("layout");
        let texts = flatten_block_texts(&blocks);
        assert!(kendall_tau(&["COL1", "COL2", "COL3"], &texts) >= 0.99);
    }

    #[test]
    fn narrow_two_column_table_stays_a_table_and_is_not_column_split() {
        let ctx = Context::pure().with_compat(weavon_core::CompatMode::Native);
        let runs = vec![
            run("Name", 72.0, 700.0, 30.0, 10.0, true),
            run("Value", 220.0, 700.0, 32.0, 10.0, true),
            run("Alpha", 72.0, 684.0, 30.0, 10.0, false),
            run("10", 220.0, 684.0, 14.0, 10.0, false),
            run("Beta", 72.0, 668.0, 26.0, 10.0, false),
            run("20", 220.0, 668.0, 14.0, 10.0, false),
        ];
        let mut empty = 0;
        let prose = page_blocks(&runs, 10.0, &mut empty, &ctx).expect("bounded layout");
        assert_eq!(empty, 0);
        assert!(!prose.iter().any(|b| matches!(b, Block::Table(_))));
        let text = flatten_block_texts(&prose).join(" ");
        assert_eq!(text.matches("Alpha").count(), 1);
        let mut cells_left = 10_000;
        let blocks = page_blocks(&runs, 10.0, &mut cells_left, &ctx).expect("layout");
        assert!(
            matches!(blocks.as_slice(), [Block::Table(_)]),
            "expected a single Table block, got {blocks:?}"
        );
    }

    #[test]
    fn h5_two_columns_with_a_small_table_in_the_left_column_do_not_interleave() {
        let ctx = Context::pure().with_compat(weavon_core::CompatMode::Native);
        let mut runs = Vec::new();
        let prose = |tag: &str, i: usize| {
            format!("{tag}-{i} Prose of this column continues with several plain words here.")
        };
        // Both columns: three prose lines, then a paragraph gap. Below the
        // gap, the left column has a narrow 2 x 2 table and the right column
        // has three more prose lines.
        for (i, y) in [700.0, 686.0, 672.0].into_iter().enumerate() {
            runs.push(run(&prose("LEFT", i), 72.0, y, 218.0, 10.0, false));
        }
        runs.push(run("Key", 72.0, 640.0, 18.0, 10.0, true));
        runs.push(run("Value", 120.0, 640.0, 26.0, 10.0, true));
        runs.push(run("Alpha", 72.0, 626.0, 26.0, 10.0, false));
        runs.push(run("42", 120.0, 626.0, 12.0, 10.0, false));
        for (i, y) in [700.0, 686.0, 672.0, 640.0, 626.0, 612.0]
            .into_iter()
            .enumerate()
        {
            runs.push(run(&prose("RIGHT", i), 316.0, y, 218.0, 10.0, false));
        }
        let mut cells_left = 10_000;
        let blocks = page_blocks(&runs, 10.0, &mut cells_left, &ctx).expect("layout");
        let texts = flatten_block_texts(&blocks);
        let joined = texts.join(" | ");
        let first_right = joined.find("RIGHT-").expect("right text");
        for left in ["LEFT-0", "LEFT-2", "Key", "Alpha", "42"] {
            let at = joined.find(left).expect("left text");
            assert!(
                at < first_right,
                "the left column, table included, must read before the right column: {texts:?}"
            );
        }
        assert!(joined.find("LEFT-2").unwrap() < joined.find("Key").unwrap());
    }

    #[test]
    fn aligned_cjk_prose_columns_split() {
        let ctx = Context::pure();
        let mut runs = Vec::new();
        for (i, y) in [700.0, 686.0, 672.0, 658.0].into_iter().enumerate() {
            runs.push(run(
                &format!("左欄{i}これは日本語の段落で空白のない文章が続きます"),
                72.0,
                y,
                218.0,
                10.0,
                false,
            ));
            runs.push(run(
                &format!("右栏{i}这是中文段落没有空格的连续文字内容"),
                316.0,
                y,
                218.0,
                10.0,
                false,
            ));
        }
        let mut cells_left = 10_000;
        let blocks = page_blocks(&runs, 10.0, &mut cells_left, &ctx).expect("layout");
        let texts = flatten_block_texts(&blocks);
        let joined = texts.join(" | ");
        let last_left = joined.rfind("左欄").expect("left text");
        let first_right = joined.find("右栏").expect("right text");
        assert!(
            last_left < first_right,
            "the left column must read before the right column: {texts:?}"
        );
        assert!(!blocks.iter().any(|block| matches!(block, Block::Table(_))));
    }

    #[test]
    fn running_headers_and_footers_repeat_across_three_pages_and_are_ignored() {
        let pages: Vec<PageContent> = (1..=4)
            .map(|p| PageContent {
                runs: vec![
                    run("Journal of Testing Systems", 72.0, 760.0, 160.0, 9.0, false),
                    run(
                        &format!("Body content unique to page {p}."),
                        72.0,
                        500.0,
                        200.0,
                        10.0,
                        false,
                    ),
                    run(&format!("Page {p}"), 280.0, 36.0, 40.0, 9.0, false),
                ],
                ..PageContent::default()
            })
            .collect();
        let boxes = vec![[0.0, 0.0, 612.0, 792.0]; 4];
        let ignored = running_header_footer_runs(&pages, &boxes, 10.0);
        for set in &ignored {
            assert!(set.contains(&0), "running header should be ignored");
            assert!(!set.contains(&1), "body text must be kept");
            assert!(set.contains(&2), "running footer should be ignored");
        }
    }

    #[test]
    fn running_header_normalization_preserves_roman_suffix_body_lines() {
        assert_eq!(normalize_running_text("iv"), "#");
        assert_eq!(normalize_running_text("IV"), "#");
        assert_eq!(normalize_running_text("- iv -"), "- # -");
        assert_eq!(normalize_running_text("Page iv"), "page #");
        assert_eq!(normalize_running_text("p. IV"), "p. #");

        assert_eq!(
            normalize_running_text("Treatment group I"),
            "treatment group i"
        );
        assert_eq!(
            normalize_running_text("Treatment group II"),
            "treatment group ii"
        );
        assert_eq!(
            normalize_running_text("Treatment group III"),
            "treatment group iii"
        );

        let pages: Vec<PageContent> = ["I", "II", "III"]
            .into_iter()
            .enumerate()
            .map(|(i, suffix)| PageContent {
                runs: vec![
                    run(
                        &format!("Treatment group {suffix}"),
                        72.0,
                        720.0,
                        120.0,
                        10.0,
                        false,
                    ),
                    run(
                        &format!("Body details for group {suffix} on page {}.", i + 1),
                        72.0,
                        706.0,
                        240.0,
                        10.0,
                        false,
                    ),
                ],
                ..PageContent::default()
            })
            .collect();
        let boxes = vec![[0.0, 0.0, 612.0, 792.0]; 3];
        let ignored = running_header_footer_runs(&pages, &boxes, 10.0);
        for (i, set) in ignored.iter().enumerate() {
            assert!(
                set.is_empty(),
                "page {i} body lines must not be stripped: {set:?}"
            );
        }
    }
}
