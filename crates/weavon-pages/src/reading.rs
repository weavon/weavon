use crate::boxes::PageBoxes;
use crate::geometry::{Rotation, Transform2D};
use crate::page::{GlyphRun, Page, PageItem, WritingDirection};

const MAX_SLOPE: f32 = 0.25;

/// The space in which most of the text of a page is level.
///
/// It is display space, or display space without the rotation of the page
/// when more text is level there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReadingFrame {
    size: (f32, f32),
    from_display: Transform2D,
    to_display: Transform2D,
}

impl ReadingFrame {
    fn shown(boxes: &PageBoxes) -> Self {
        Self {
            size: boxes.display_size(),
            from_display: Transform2D::IDENTITY,
            to_display: Transform2D::IDENTITY,
        }
    }

    fn unrotated(boxes: &PageBoxes) -> Option<Self> {
        let flat = boxes.with_rotation(Rotation::Deg0);
        Some(Self {
            size: flat.display_size(),
            from_display: boxes
                .display_to_pdf_transform()
                .multiply(flat.pdf_to_display_transform())?,
            to_display: flat
                .display_to_pdf_transform()
                .multiply(boxes.pdf_to_display_transform())?,
        })
    }

    /// The width and the height of the page in this space.
    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// The transform from display space to this space.
    pub fn from_display(&self) -> Transform2D {
        self.from_display
    }

    /// The transform from this space to display space.
    pub fn to_display(&self) -> Transform2D {
        self.to_display
    }

    /// Whether the text of `run` is level in this space. Vertical text is
    /// level when its lines go down the page.
    pub fn is_level(&self, run: &GlyphRun) -> bool {
        let Some(transform) = run.transform.multiply(self.from_display) else {
            return false;
        };
        let [a, b, c, d, ..] = transform.coefficients();
        match run.direction {
            WritingDirection::VerticalRl | WritingDirection::VerticalLr => {
                c.abs() <= d.abs() * MAX_SLOPE
            }
            _ => b.abs() <= a * MAX_SLOPE,
        }
    }

    fn level_characters(&self, page: &Page) -> usize {
        page.items
            .iter()
            .filter_map(|item| match item {
                PageItem::GlyphRun(run) if !run.is_invisible() && self.is_level(run) => {
                    Some(run.text.chars().filter(|c| !c.is_whitespace()).count())
                }
                _ => None,
            })
            .sum()
    }
}

impl Page {
    /// The space in which most of the visible text of the page is level.
    ///
    /// It is display space for a page without a rotation, also when text
    /// stands on its side there.
    pub fn reading_frame(&self) -> ReadingFrame {
        let shown = ReadingFrame::shown(&self.boxes);
        if self.boxes.rotation() == Rotation::Deg0 {
            return shown;
        }
        ReadingFrame::unrotated(&self.boxes)
            .filter(|flat| flat.level_characters(self) > shown.level_characters(self))
            .unwrap_or(shown)
    }
}
