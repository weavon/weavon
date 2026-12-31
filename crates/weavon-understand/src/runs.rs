use crate::Result;

use weavon_core::Error;
use weavon_core::error::BoxError;
use weavon_pages::{GlyphRun, Page, PageItem, ReadingFrame, Rect, WritingDirection};

use crate::equations::is_math_font_lower;

const DESCENT_RATIO: f32 = 0.2;

const BOLD_MARKS: &str = "bold black heavy semibold demi";
const ITALIC_MARKS: &str = "italic oblique slanted";
const MONO_MARKS: &str = "mono courier consolas cousine menlo typewriter code fixed";
const TEX_BOLD: &str = "cmbx cmb sfbx ecbx";
const TEX_ITALIC: &str = "cmti cmsl sfti sfsl ecti";
const TEX_MONO: &str = "cmtt sftt ectt";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FontStyle {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) mono: bool,
}

impl FontStyle {
    pub(crate) fn of_lower(name: &str) -> Self {
        let family = name.split_once('+').map_or(name, |(_, rest)| rest);
        let has = |marks: &str, tex: &str| {
            marks.split(' ').any(|mark| family.contains(mark))
                || tex.split(' ').any(|prefix| family.starts_with(prefix))
        };
        Self {
            bold: has(BOLD_MARKS, TEX_BOLD),
            italic: has(ITALIC_MARKS, TEX_ITALIC),
            mono: has(MONO_MARKS, TEX_MONO),
        }
    }

    pub(crate) fn common(self, other: Self) -> Self {
        Self {
            bold: self.bold && other.bold,
            italic: self.italic && other.italic,
            mono: self.mono && other.mono,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TextRun<'p> {
    pub(crate) text: &'p str,
    pub(crate) bbox: Rect,
    pub(crate) size: f32,
    pub(crate) baseline: f32,
    pub(crate) style: FontStyle,
    pub(crate) math: bool,
    pub(crate) direction: WritingDirection,
    pub(crate) upright: bool,
    /// The run is in a `/Artifact` marked-content sequence, so it is not
    /// part of the content (ISO 32000-1, 14.8.2.2).
    pub(crate) artifact: bool,
}

impl TextRun<'_> {
    pub(crate) fn chars(&self) -> usize {
        self.text.chars().filter(|c| !c.is_whitespace()).count()
    }

    pub(crate) fn is_rtl(&self) -> bool {
        self.direction == WritingDirection::HorizontalRtl
    }

    pub(crate) fn is_vertical(&self) -> bool {
        matches!(
            self.direction,
            WritingDirection::VerticalRl | WritingDirection::VerticalLr
        )
    }

    pub(crate) fn into_line_frame(self) -> Result<Self> {
        let bbox = into_line_frame(self.direction, self.bbox)?;
        Ok(Self {
            bbox,
            baseline: bbox.y1() - DESCENT_RATIO * self.size,
            direction: WritingDirection::HorizontalLtr,
            ..self
        })
    }
}

pub(crate) fn into_line_frame(direction: WritingDirection, rect: Rect) -> Result<Rect> {
    let turned = match direction {
        WritingDirection::VerticalRl => Rect::new(rect.y0(), -rect.x1(), rect.y1(), -rect.x0()),
        WritingDirection::VerticalLr => Rect::new(rect.y0(), rect.x0(), rect.y1(), rect.x1()),
        _ => Some(rect),
    };
    turned.ok_or_else(too_large)
}

pub(crate) fn from_line_frame(direction: WritingDirection, rect: Rect) -> Result<Rect> {
    let turned = match direction {
        WritingDirection::VerticalRl => Rect::new(-rect.y1(), rect.x0(), -rect.y0(), rect.x1()),
        WritingDirection::VerticalLr => Rect::new(rect.y0(), rect.x0(), rect.y1(), rect.x1()),
        _ => Some(rect),
    };
    turned.ok_or_else(too_large)
}

pub(crate) fn too_large() -> BoxError {
    Error::Parse("the box of a block is too large for an f32".into()).into()
}

pub(crate) fn text_runs<'p>(page: &'p Page, frame: &ReadingFrame) -> Vec<TextRun<'p>> {
    let mut runs = Vec::new();
    let mut open = 0;
    let mut last_font: Option<&'p str> = None;
    let mut last_style = FontStyle::default();
    let mut last_math = false;
    for (item, change) in page.items.iter().zip(artifact_changes(page)) {
        open += change;
        if let PageItem::GlyphRun(run) = item
            && let Some(run) = text_run(
                run,
                frame,
                open > 0,
                &mut last_font,
                &mut last_style,
                &mut last_math,
            )
        {
            runs.push(run);
        }
    }
    runs
}

fn artifact_changes(page: &Page) -> Vec<i64> {
    let count = page.items.len();
    let mut changes = vec![0_i64; count + 1];
    let index = |end: u32| usize::try_from(end).map_or(count, |end| end.min(count));
    for span in page
        .marked_content
        .iter()
        .filter(|span| span.tag == "Artifact")
    {
        let (start, end) = (index(span.item_range.start), index(span.item_range.end));
        if start < end {
            changes[start] += 1;
            changes[end] -= 1;
        }
    }
    changes
}

fn text_run<'p>(
    run: &'p GlyphRun,
    frame: &ReadingFrame,
    artifact: bool,
    last_font: &mut Option<&'p str>,
    last_style: &mut FontStyle,
    last_math: &mut bool,
) -> Option<TextRun<'p>> {
    let size = run.font_size.abs();
    if run.is_invisible() || !size.is_finite() || size <= 0.0 || run.text.trim().is_empty() {
        return None;
    }
    let bbox = frame.from_display().transform_rect(run.bbox)?;
    let baseline = match run.glyphs.first() {
        Some(glyph) => frame.from_display().transform_point(glyph.origin)?.y(),
        None => bbox.y1() - DESCENT_RATIO * size,
    };
    let baseline =
        baseline + size * weavon_pages::layout::math_baseline_offset(&run.font, &run.text);
    if *last_font != Some(run.font.as_str()) {
        let lower = run.font.to_ascii_lowercase();
        *last_style = FontStyle::of_lower(&lower);
        *last_math = is_math_font_lower(&lower);
        *last_font = Some(run.font.as_str());
    }
    Some(TextRun {
        text: &run.text,
        bbox,
        size,
        baseline,
        style: *last_style,
        math: *last_math,
        direction: run.direction,
        upright: frame.is_level(run),
        artifact,
    })
}

use weavon_ast::SortCold as _;

pub(crate) fn modal_size(runs: &[TextRun<'_>]) -> Option<f32> {
    let mut weights: Vec<u64> = Vec::with_capacity(runs.len());
    for run in runs {
        let quarters = (run.size * 4.0).round();
        if quarters >= 1.0 && quarters < u32::MAX as f32 {
            let chars = u32::try_from(run.chars()).unwrap_or(u32::MAX);
            weights.push(u64::from(quarters as u32) << 32 | u64::from(chars));
        }
    }
    weights.sort_cold();
    let (mut best, mut most) = (None, 0);
    for same_size in weights.chunk_by(|a, b| a >> 32 == b >> 32) {
        let weight: u64 = same_size.iter().map(|entry| entry & 0xFFFF_FFFF).sum();
        if weight > most {
            most = weight;
            best = Some((same_size[0] >> 32) as f32 / 4.0);
        }
    }
    best
}

pub(crate) fn union(a: Rect, b: Rect) -> Result<Rect> {
    a.union(b).ok_or_else(too_large)
}

pub(crate) fn union_all(rects: &mut dyn Iterator<Item = Rect>) -> Result<Option<Rect>> {
    let mut all = None;
    for rect in rects {
        all = Some(match all {
            Some(all) => union(all, rect)?,
            None => rect,
        });
    }
    Ok(all)
}
