//! The change between the axes of vertical lines and the axes of the paper.

use weavon_core::Context;

use crate::PdfResult as Result;
use crate::display::{Canvas, WritingMode};
use crate::graphics::{Graphic, Graphics};
use crate::layout::{Action, PageGeom, Rendered, Settings};
use crate::tags::Attributes;

impl PageGeom {
    /// Turns a page to the axes of its vertical lines. The lines start at the
    /// top of the paper, and the first line is at the right.
    pub(crate) fn turned(self) -> Self {
        Self {
            width: self.height,
            height: self.width,
            left: self.top,
            right: self.bottom,
            top: self.right,
            bottom: self.left,
            margin_left: self.margin_top,
            margin_right: self.margin_bottom,
            margin_top: self.margin_right,
            margin_bottom: self.margin_left,
        }
    }

    fn on_paper(self) -> Self {
        Self {
            width: self.height,
            height: self.width,
            top: self.left,
            bottom: self.right,
            right: self.top,
            left: self.bottom,
            margin_top: self.margin_left,
            margin_bottom: self.margin_right,
            margin_right: self.margin_top,
            margin_left: self.margin_bottom,
        }
    }
}

impl Settings {
    /// Returns the canvas of the pages, with the axes of the writing mode.
    pub fn canvas(&self, paper: Canvas) -> Canvas {
        let mode = if self.vertical {
            WritingMode::VerticalRl {
                inline_size: self.height,
            }
        } else {
            WritingMode::HorizontalTb
        };
        Canvas { mode, ..paper }
    }

    pub(crate) fn margin_axes(&self, canvas: Canvas, page: PageGeom) -> (Canvas, PageGeom) {
        if !self.vertical {
            return (canvas, page);
        }
        let mode = WritingMode::HorizontalTb;
        (Canvas { mode, ..canvas }, page.on_paper())
    }
}

impl Rendered {
    /// Returns `true` when the lines go from top to bottom, and the pages from
    /// right to left.
    pub fn is_vertical(&self) -> bool {
        let first = self.pages.first();
        first.is_some_and(|page| page.canvas().mode != WritingMode::HorizontalTb)
    }

    pub(crate) fn on_paper(mut self, mode: WritingMode) -> Self {
        let WritingMode::VerticalRl { inline_size } = mode else {
            return self;
        };
        let turn = |[x1, y1, x2, y2]: [f64; 4]| [y1, inline_size - x2, y2, inline_size - x1];
        for size in &mut self.page_sizes {
            *size = (size.1, size.0);
        }
        (self.width, self.height) = (self.height, self.width);
        // A reader puts a target at the top left corner of its window. The
        // target is half a page to the left of its line, so that the window
        // shows the line.
        let half = self.width / 2.0;
        let target = |x: &mut f64, y: &mut f64| (*x, *y) = ((*y - half).max(0.0), inline_size - *x);
        for annot in &mut self.annots {
            annot.rect = turn(annot.rect);
            if let Action::Dest { x, y, .. } = &mut annot.action {
                target(x, y);
            }
        }
        for outline in &mut self.outlines {
            target(&mut outline.x, &mut outline.y);
        }
        for (_, _, x, y) in &mut self.named_dests {
            target(x, y);
        }
        for elem in &mut self.tree.elems {
            if let Some(Attributes::Placement { bbox, .. }) = &mut elem.attributes {
                *bbox = turn(*bbox);
            }
        }
        self
    }
}

/// Gives each graphic with its sides on the axes of vertical lines, so that it
/// stands upright on the paper.
pub(crate) struct UprightGraphics<'a>(pub(crate) &'a mut dyn Graphics);

fn turned(graphic: Graphic) -> Graphic {
    let (width, height) = graphic.natural;
    Graphic {
        natural: (height, width),
        baseline: None,
        ..graphic
    }
}

impl Graphics for UprightGraphics<'_> {
    fn image(&mut self, context: &mut Context, url: &str, alt: &str) -> Result<Option<Graphic>> {
        Ok(self.0.image(context, url, alt)?.map(turned))
    }

    fn data_uri(&mut self, context: &mut Context, url: &str) -> Option<String> {
        self.0.data_uri(context, url)
    }

    fn fragment(
        &mut self,
        context: &mut Context,
        source: &str,
    ) -> std::result::Result<Graphic, String> {
        self.0.fragment(context, source).map(turned)
    }
}
