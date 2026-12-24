use weavon_core::Context;

use crate::{PdfResult as Result, pdf_err};

const STEPS_OF_DOCUMENT: usize = 1 << 22;
const STEPS_OF_PAGE: usize = 1 << 15;
const KEPT_DRAWINGS_OF_DOCUMENT: usize = 1 << 23;
const KEPT_DRAWINGS_OF_PAGE: usize = 1 << 12;

pub(super) const LINE: usize = 8;
pub(super) const PATH: usize = 32;
pub(super) const TEXT: usize = 64;

/// The work that is left for a sheet. Print areas that overlap can give a small
/// sheet many large pages.
pub(super) struct Work<'a> {
    sheet: &'a str,
    steps: usize,
    kept_drawings: usize,
}

impl<'a> Work<'a> {
    pub(super) fn of_plan(sheet: &'a str, sheet_work: usize, sections: usize) -> Self {
        Self {
            sheet,
            steps: sheet_work.saturating_add(STEPS_OF_DOCUMENT / sections.max(1)),
            kept_drawings: 0,
        }
    }

    pub(super) fn of_pages(
        sheet: &'a str,
        sheet_work: usize,
        pages: usize,
        all_pages: u64,
    ) -> Self {
        let all_pages = usize::try_from(all_pages).unwrap_or(usize::MAX).max(1);
        let budget = |of_page: usize, of_document: usize| {
            let share = of_document.saturating_mul(pages) / all_pages;
            pages.saturating_mul(of_page).saturating_add(share)
        };
        let steps = budget(STEPS_OF_PAGE, STEPS_OF_DOCUMENT);
        let kept_drawings = budget(KEPT_DRAWINGS_OF_PAGE, KEPT_DRAWINGS_OF_DOCUMENT);
        Self {
            sheet,
            steps: sheet_work.saturating_mul(2).saturating_add(steps),
            kept_drawings: sheet_work.saturating_mul(3).saturating_add(kept_drawings),
        }
    }

    pub(super) fn charge(&mut self, context: &Context, units: usize) -> Result<()> {
        context.check_deadline()?;
        self.steps = self.left(self.steps, units)?;
        Ok(())
    }

    pub(super) fn draw(&mut self, context: &Context, units: usize) -> Result<()> {
        context.check_deadline()?;
        self.kept_drawings = self.left(self.kept_drawings, units)?;
        Ok(())
    }

    fn left(&self, budget: usize, units: usize) -> Result<usize> {
        budget.checked_sub(units).ok_or_else(|| {
            pdf_err(weavon_ast::join_text!(
                "The sheet ",
                self.sheet,
                " has too many cells on its pages. Set fewer or smaller print areas."
            ))
        })
    }
}
