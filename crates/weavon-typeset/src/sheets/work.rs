use weavon_core::Context;

use crate::{PdfResult as Result, pdf_err};

const PLAN_OF_SHEET: usize = 1 << 22;
const PAGES_OF_DOCUMENT: usize = 1 << 22;
const PAGE: usize = 1 << 15;
pub(super) const LINE: usize = 8;
pub(super) const TEXT: usize = 64;

/// The work that is left for a sheet. Print areas that overlap can give a small
/// sheet many large pages.
pub(super) struct Work<'a> {
    sheet: &'a str,
    left: usize,
}

impl<'a> Work<'a> {
    pub(super) fn of_plan(sheet: &'a str, sheet_work: usize) -> Self {
        Self {
            sheet,
            left: sheet_work.saturating_add(PLAN_OF_SHEET),
        }
    }

    pub(super) fn of_pages(
        sheet: &'a str,
        sheet_work: usize,
        pages: usize,
        all_pages: u64,
    ) -> Self {
        let all_pages = usize::try_from(all_pages).unwrap_or(usize::MAX).max(1);
        let share = PAGES_OF_DOCUMENT.saturating_mul(pages) / all_pages;
        Self {
            sheet,
            left: sheet_work
                .saturating_mul(2)
                .saturating_add(pages.saturating_mul(PAGE))
                .saturating_add(share),
        }
    }

    pub(super) fn charge(&mut self, context: &Context, units: usize) -> Result<()> {
        context.check_deadline()?;
        self.left = self.left.checked_sub(units).ok_or_else(|| {
            pdf_err(weavon_ast::join_text!(
                "The sheet ",
                self.sheet,
                " has too many cells on its pages. Set fewer or smaller print areas."
            ))
        })?;
        Ok(())
    }
}
