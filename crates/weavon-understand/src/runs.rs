use crate::Result;
use std::collections::BTreeMap;

use weavon_core::Error;
use weavon_core::error::BoxError;
use weavon_pages::{GlyphRun, Page, PageItem, ReadingFrame, Rect, WritingDirection};

use crate::equations::is_math_font;

const DESCENT_RATIO: f32 = 0.2;

const BOLD_MARKS: &[&str] = &["bold", "black", "heavy", "semibold", "demi"];
const ITALIC_MARKS: &[&str] = &["italic", "oblique", "slanted"];
const MONO_MARKS: &[&str] = &[
    "mono",
    "courier",
    "consolas",
    "cousine",
    "menlo",
    "typewriter",
    "code",
    "fixed",
];
const TEX_BOLD: &[&str] = &["cmbx", "cmb", "sfbx", "ecbx"];
const TEX_ITALIC: &[&str] = &["cmti", "cmsl", "sfti", "sfsl", "ecti"];
const TEX_MONO: &[&str] = &["cmtt", "sftt", "ectt"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FontStyle {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) mono: bool,
}

impl FontStyle {
    pub(crate) fn of_font(font: &str) -> Self {
        let name = font.to_ascii_lowercase();
        let family = name.split_once('+').map_or(name.as_str(), |(_, rest)| rest);
        let has = |marks: &[&str], tex: &[&str]| {
            marks.iter().any(|mark| family.contains(mark))
                || tex.iter().any(|prefix| family.starts_with(prefix))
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
    let artifacts = artifact_items(page);
    page.items
        .iter()
        .zip(artifacts)
        .filter_map(|(item, artifact)| match item {
            PageItem::GlyphRun(run) => text_run(run, frame, artifact),
            _ => None,
        })
        .collect()
}

/// Whether each item of the page is in an `/Artifact` sequence. The time
/// grows with the items and the sequences, not with their product.
fn artifact_items(page: &Page) -> Vec<bool> {
    let count = page.items.len();
    let mut depth = vec![0_i64; count + 1];
    let index = |end: u32| usize::try_from(end).map_or(count, |end| end.min(count));
    for span in page
        .marked_content
        .iter()
        .filter(|span| span.tag == "Artifact")
    {
        let (start, end) = (index(span.item_range.start), index(span.item_range.end));
        if start < end {
            depth[start] += 1;
            depth[end] -= 1;
        }
    }
    depth
        .iter()
        .take(count)
        .scan(0, |open, change| {
            *open += change;
            Some(*open > 0)
        })
        .collect()
}

fn text_run<'p>(run: &'p GlyphRun, frame: &ReadingFrame, artifact: bool) -> Option<TextRun<'p>> {
    let size = run.font_size.abs();
    if run.is_invisible() || !size.is_finite() || size <= 0.0 || run.text.trim().is_empty() {
        return None;
    }
    let bbox = frame.from_display().transform_rect(run.bbox)?;
    let baseline = match run.glyphs.first() {
        Some(glyph) => frame.from_display().transform_point(glyph.origin)?.y(),
        None => bbox.y1() - DESCENT_RATIO * size,
    };
    Some(TextRun {
        text: &run.text,
        bbox,
        size,
        baseline,
        style: FontStyle::of_font(&run.font),
        math: is_math_font(&run.font),
        direction: run.direction,
        upright: frame.is_level(run),
        artifact,
    })
}

pub(crate) fn modal_size<'a, 'p: 'a>(
    runs: impl IntoIterator<Item = &'a TextRun<'p>>,
) -> Option<f32> {
    let mut weights = BTreeMap::<u32, usize>::new();
    for run in runs {
        let quarters = (run.size * 4.0).round();
        if quarters >= 1.0 && quarters < u32::MAX as f32 {
            *weights.entry(quarters as u32).or_default() += run.chars();
        }
    }
    weights
        .into_iter()
        .filter(|&(_, weight)| weight > 0)
        .max_by(|(size_a, weight_a), (size_b, weight_b)| {
            weight_a.cmp(weight_b).then(size_b.cmp(size_a))
        })
        .map(|(quarters, _)| quarters as f32 / 4.0)
}

pub(crate) fn union(a: Rect, b: Rect) -> Result<Rect> {
    a.union(b).ok_or_else(too_large)
}

pub(crate) fn union_all(rects: impl IntoIterator<Item = Rect>) -> Result<Option<Rect>> {
    let mut rects = rects.into_iter();
    rects
        .next()
        .map(|first| rects.try_fold(first, union))
        .transpose()
}
