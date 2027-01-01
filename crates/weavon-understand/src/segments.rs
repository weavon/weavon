use crate::Result;
use weavon_ast::SortColdFn as _;
use weavon_pages::layout::{COLUMN_EM, is_unspaced_script};

use weavon_pages::Rect;

use crate::runs::{FontStyle, TextRun, modal_size, union};

const WORD_GAP_EM: f32 = 0.15;
pub(crate) const SEGMENT_GAP_EM: f32 = weavon_pages::layout::GUTTER_EM;

#[derive(Clone, Debug)]
pub(crate) struct TextLine<'p> {
    pub(crate) runs: Vec<TextRun<'p>>,
    pub(crate) bbox: Rect,
    pub(crate) size: f32,
    pub(crate) style: FontStyle,
}

impl<'p> TextLine<'p> {
    pub(crate) fn new(mut runs: Vec<TextRun<'p>>) -> Result<Option<Self>> {
        reading_order(&mut runs);
        let Some(first) = runs.first() else {
            return Ok(None);
        };
        let (mut bbox, mut style) = (first.bbox, first.style);
        for run in &runs[1..] {
            bbox = union(bbox, run.bbox)?;
            style = style.common(run.style);
        }
        let size = modal_size(&runs).unwrap_or(first.size);
        Ok(Some(Self {
            runs,
            bbox,
            size,
            style,
        }))
    }

    pub(crate) fn text(&self) -> String {
        let mut text = String::new();
        for (start, run) in self.spans() {
            if text.len() < start {
                text.push(' ');
            }
            text.push_str(run.text);
        }
        text
    }

    fn spans(&self) -> impl Iterator<Item = (usize, &TextRun<'p>)> {
        let mut end = 0;
        self.runs.iter().enumerate().map(move |(index, run)| {
            let start = end + usize::from(index > 0 && needs_space(&self.runs[index - 1], run));
            end = start + run.text.len();
            (start, run)
        })
    }

    pub(crate) fn x_at(&self, offset: usize) -> f32 {
        for (start, run) in self.spans() {
            if offset < start + run.text.len() {
                let before = run
                    .text
                    .get(..offset.saturating_sub(start))
                    .map_or(0, |text| text.chars().count());
                let total = run.text.chars().count().max(1);
                return run.bbox.x0() + run.bbox.width() * before as f32 / total as f32;
            }
        }
        self.bbox.x1()
    }

    pub(crate) fn after(&self, offset: usize) -> Self {
        let mut runs = Vec::new();
        for (start, run) in self.spans() {
            if offset < start + run.text.len() {
                let rest = run.text.get(offset.saturating_sub(start)..);
                runs.push(TextRun {
                    text: rest.unwrap_or(run.text),
                    ..*run
                });
            }
        }
        Self {
            runs,
            bbox: self.bbox,
            size: self.size,
            style: self.style,
        }
    }

    pub(crate) fn words(&self) -> usize {
        let mut words = 0;
        for run in &self.runs {
            for word in run.text.split_whitespace() {
                let letters = word.chars().filter(|&c| is_unspaced_script(c)).count();
                words += letters.max(1);
            }
        }
        words
    }

    pub(crate) fn anchor(&self) -> (f32, f32) {
        let mut anchor = (0.0, self.bbox.y1());
        for run in &self.runs {
            if run.size > anchor.0 {
                anchor = (run.size, run.baseline);
            }
        }
        anchor
    }
}

fn reading_order(runs: &mut [TextRun<'_>]) {
    runs.sort_cold_fn(|a, b| a.bbox.x0().total_cmp(&b.bbox.x0()));
    let mut weights = [0, 0];
    for run in runs.iter() {
        weights[usize::from(run.is_rtl())] += run.chars();
    }
    let rtl_base = weights[1] > weights[0];
    if rtl_base {
        runs.reverse();
    }
    for embedded in runs.chunk_by_mut(|a, b| a.is_rtl() == b.is_rtl()) {
        if embedded.first().is_some_and(|run| run.is_rtl() != rtl_base) {
            embedded.reverse();
        }
    }
}

pub(crate) fn needs_space(left: &TextRun<'_>, right: &TextRun<'_>) -> bool {
    let gap = (right.bbox.x0() - left.bbox.x1()).max(left.bbox.x0() - right.bbox.x1());
    gap > WORD_GAP_EM * left.size.min(right.size)
        && !left.text.ends_with(char::is_whitespace)
        && !right.text.starts_with(char::is_whitespace)
}

pub(crate) fn split_at_gaps<'p>(mut runs: Vec<TextRun<'p>>) -> Vec<Vec<TextRun<'p>>> {
    runs.sort_cold_fn(|a, b| a.bbox.x0().total_cmp(&b.bbox.x0()));
    let mut pieces: Vec<Vec<TextRun<'p>>> = Vec::new();
    let mut right_edge = f32::NEG_INFINITY;
    for run in runs {
        let wide = pieces
            .last()
            .and_then(|piece| piece.last())
            .is_some_and(|last| {
                let size = last.size.max(run.size);
                let gap = run.bbox.x0() - right_edge;
                let columns = last.bbox.width().min(run.bbox.width()) >= COLUMN_EM * size;
                gap > size || (columns && gap > SEGMENT_GAP_EM * size)
            });
        match pieces.last_mut() {
            Some(piece) if !wide => piece.push(run),
            _ => pieces.push(vec![run]),
        }
        right_edge = right_edge.max(run.bbox.x1());
    }
    pieces
}

pub(crate) fn cluster_lines(mut runs: Vec<TextRun<'_>>) -> Vec<Vec<TextRun<'_>>> {
    runs.sort_cold_fn(|a, b| a.baseline.total_cmp(&b.baseline));
    let mut lines = Vec::new();
    let mut runs = runs.into_iter().peekable();
    while let Some(first) = runs.next() {
        let mut baseline = first.baseline;
        let mut size = first.size;
        let mut left = first.bbox.x0();
        let mut line = vec![first];
        while let Some(run) = runs.next_if(|run| {
            let body = size.max(run.size);
            let tolerance = if size.min(run.size) < 0.88 * body {
                0.65
            } else {
                0.45
            };
            run.baseline - baseline <= tolerance * body
        }) {
            if run.size > size || (run.size == size && run.bbox.x0() < left) {
                left = run.bbox.x0();
                size = run.size;
                baseline = run.baseline;
            }
            line.push(run);
        }
        lines.push(line);
    }
    lines
}

pub(crate) fn segments(runs: Vec<TextRun<'_>>) -> Result<Vec<TextLine<'_>>> {
    let mut segments = Vec::new();
    for line in cluster_lines(runs) {
        for piece in split_at_gaps(line) {
            if let Some(segment) = TextLine::new(piece)? {
                segments.push(segment);
            }
        }
    }
    Ok(segments)
}
