use crate::Result;
use weavon_ast::SortCold as _;

use weavon_pages::Rect;

use crate::runs::{FontStyle, TextRun, modal_size, union};

const WORD_GAP_EM: f32 = 0.15;
pub(crate) const SEGMENT_GAP_EM: f32 = weavon_pages::layout::GUTTER_EM;
const SAME_LINE_OVERLAP: f32 = 0.5;
const MIN_HEIGHT: f32 = 0.1;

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

    pub(crate) fn join(lines: Vec<Self>) -> Result<Option<Self>> {
        let mut runs = Vec::new();
        for mut line in lines {
            runs.append(&mut line.runs);
        }
        Self::new(runs)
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

    pub(crate) fn baseline(&self) -> f32 {
        let mut baselines: Vec<f32> = Vec::with_capacity(self.runs.len());
        for run in &self.runs {
            if (run.size - self.size).abs() <= 0.5 {
                baselines.push(run.baseline);
            }
        }
        baselines.sort_cold_by(f32::total_cmp);
        baselines
            .get(baselines.len() / 2)
            .copied()
            .unwrap_or(self.bbox.y1())
    }
}

fn reading_order(runs: &mut [TextRun<'_>]) {
    runs.sort_cold_by(|a, b| a.bbox.x0().total_cmp(&b.bbox.x0()));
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

pub(crate) fn cluster_lines<T>(mut items: Vec<T>, bbox: fn(&T) -> Rect) -> Vec<Vec<T>> {
    items.sort_cold_by(|a, b| {
        let (a, b) = (bbox(a), bbox(b));
        a.center()
            .y()
            .total_cmp(&b.center().y())
            .then(a.x0().total_cmp(&b.x0()))
    });
    let mut lines: Vec<(f32, f32, f32, Vec<T>)> = Vec::new();
    for item in items {
        let rect = bbox(&item);
        let height = rect.height().max(MIN_HEIGHT);
        match lines.last_mut() {
            Some((top, bottom, line_height, line))
                if rect.y1().min(*bottom) - rect.y0().max(*top)
                    >= SAME_LINE_OVERLAP * height.min(*line_height) =>
            {
                *top = top.min(rect.y0());
                *bottom = bottom.max(rect.y1());
                *line_height = line_height.min(height);
                line.push(item);
            }
            _ => lines.push((rect.y0(), rect.y1(), height, vec![item])),
        }
    }
    lines.into_iter().map(|(_, _, _, line)| line).collect()
}

pub(crate) fn split_at_gaps<'p>(mut runs: Vec<TextRun<'p>>) -> Vec<Vec<TextRun<'p>>> {
    runs.sort_cold_by(|a, b| a.bbox.x0().total_cmp(&b.bbox.x0()));
    let mut pieces: Vec<Vec<TextRun<'p>>> = Vec::new();
    let mut right_edge = f32::NEG_INFINITY;
    for run in runs {
        let wide = pieces
            .last()
            .and_then(|piece| piece.last())
            .is_some_and(|last| {
                run.bbox.x0() - right_edge > SEGMENT_GAP_EM * last.size.max(run.size)
            });
        match pieces.last_mut() {
            Some(piece) if !wide => piece.push(run),
            _ => pieces.push(vec![run]),
        }
        right_edge = right_edge.max(run.bbox.x1());
    }
    pieces
}

pub(crate) fn segments(mut runs: Vec<TextRun<'_>>) -> Result<Vec<TextLine<'_>>> {
    runs.sort_cold_by(|a, b| a.baseline.total_cmp(&b.baseline));
    let mut segments = Vec::new();
    let mut runs = runs.into_iter().peekable();
    while let Some(first) = runs.next() {
        let mut baseline = first.baseline;
        let mut size = first.size;
        let mut line = vec![first];
        while let Some(run) =
            runs.next_if(|run| run.baseline - baseline <= 0.45 * size.max(run.size))
        {
            if run.size > size {
                size = run.size;
                baseline = run.baseline;
            }
            line.push(run);
        }
        for piece in split_at_gaps(line) {
            if let Some(segment) = TextLine::new(piece)? {
                segments.push(segment);
            }
        }
    }
    Ok(segments)
}

pub(crate) fn is_unspaced_script(c: char) -> bool {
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
