//! The work budgets of one document.
//!
//! The reader must stay fast and small for hostile input on every surface,
//! also when the caller sets no deadline. The C ABI, Python, WASM and Node
//! surfaces set no deadline. So each budget here counts one kind of work
//! for the whole document, and a fixed number bounds it. A budget that is
//! used up stops the work cleanly. The reader keeps the text before the
//! limit and records the warning `W_PDF_PAGE_TRUNCATED`.

use weavon_core::Context;

use crate::PdfResult as Result;

/// The largest number of content tokens on one page, the operands and
/// the form content included.
pub(crate) const MAX_PAGE_TOKENS: usize = 1_000_000;
/// The largest number of content tokens of all pages.
const MAX_DOCUMENT_TOKENS: usize = 16_000_000;
/// The largest number of content bytes that the interpreter lexes for all
/// pages. Each run of a form XObject counts again.
const MAX_LEXED: usize = 128 << 20;
/// The largest number of form XObject runs of all pages.
const MAX_FORM_RUNS: usize = 65_536;
/// The largest size, in bytes, of the text that the reader keeps: the
/// text runs, the alternate text and the link targets.
const MAX_TEXT: usize = 32 << 20;
/// The kept text can be this many times the source bytes: the file and
/// the decoded streams. A valid file shows each character with at least
/// one byte, but a form XObject or a shared string can repeat text.
const TEXT_FACTOR: usize = 2;
/// The kept text can be this many bytes larger than the factor permits.
const TEXT_BASE: usize = 1 << 20;
/// The largest number of text runs of all pages.
const MAX_RUNS: usize = 500_000;
/// The largest number of CMap and `/W` entries that the reader processes
/// for all fonts. A duplicate entry counts too.
pub(crate) const MAX_FONT_WORK: usize = 4 << 20;
/// The largest number of bytes of text that all `/ToUnicode` CMaps of a
/// document keep.
pub(crate) const MAX_CMAP_TEXT: usize = 4 << 20;

/// The work that the reader can still do for one document.
#[derive(Debug)]
pub(crate) struct Budget {
    tokens: usize,
    lexed: usize,
    form_runs: usize,
    /// The bytes of kept text.
    text: usize,
    /// The largest number of bytes of kept text.
    max_text: usize,
    runs: usize,
    /// `true` after a budget is used up.
    pub(crate) exhausted: bool,
}

/// Takes `amount` from `left`. Returns `false` when `left` is too small.
fn take(left: &mut usize, amount: usize, exhausted: &mut bool) -> bool {
    match left.checked_sub(amount) {
        Some(rest) => {
            *left = rest;
            true
        }
        None => {
            *left = 0;
            *exhausted = true;
            false
        }
    }
}

impl Budget {
    /// Returns the full budget. The text budget is also at most the output
    /// size limit of `context`.
    #[inline(never)]
    pub(crate) fn new(context: &Context) -> Self {
        let output = usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
        Budget {
            tokens: MAX_DOCUMENT_TOKENS,
            lexed: MAX_LEXED,
            form_runs: MAX_FORM_RUNS,
            text: 0,
            max_text: MAX_TEXT.min(output),
            runs: MAX_RUNS,
            exhausted: false,
        }
    }

    /// Returns the content tokens that are left.
    pub(crate) fn tokens_left(&self) -> usize {
        self.tokens
    }

    /// Takes `count` content tokens.
    pub(crate) fn take_tokens(&mut self, count: usize) -> bool {
        take(&mut self.tokens, count, &mut self.exhausted)
    }

    /// Takes `count` lexed content bytes.
    pub(crate) fn take_lexed(&mut self, count: usize) -> bool {
        take(&mut self.lexed, count, &mut self.exhausted)
    }

    /// Takes one form XObject run.
    pub(crate) fn take_form_run(&mut self) -> bool {
        take(&mut self.form_runs, 1, &mut self.exhausted)
    }

    fn text_limit(&self, source: usize) -> usize {
        self.max_text
            .min(TEXT_FACTOR.saturating_mul(source).saturating_add(TEXT_BASE))
    }

    /// Returns the bytes of kept text that are left. `source` is the
    /// number of source bytes so far: the file and the decoded streams.
    pub(crate) fn text_left(&self, source: usize) -> usize {
        self.text_limit(source).saturating_sub(self.text)
    }

    /// Takes `count` bytes of kept text. `source` is the number of source
    /// bytes so far: the file and the decoded streams.
    pub(crate) fn take_text(&mut self, count: usize, source: usize) -> bool {
        let limit = self.text_limit(source);
        match self.text.checked_add(count).filter(|&total| total <= limit) {
            Some(total) => {
                self.text = total;
                true
            }
            None => {
                self.exhausted = true;
                false
            }
        }
    }

    /// Takes one new text run.
    pub(crate) fn take_run(&mut self) -> bool {
        take(&mut self.runs, 1, &mut self.exhausted)
    }
}

/// A count of work steps with a fixed maximum. It checks the deadline
/// every 1,024 steps.
pub(crate) struct Steps<'c> {
    left: usize,
    done: usize,
    context: Option<&'c Context>,
}

impl<'c> Steps<'c> {
    /// Returns a count that permits `left` steps.
    pub(crate) fn new(left: usize, context: Option<&'c Context>) -> Self {
        Steps {
            left,
            done: 0,
            context,
        }
    }

    /// Takes one step. Returns `false` when no step is left. The error is
    /// the deadline.
    pub(crate) fn step(&mut self) -> Result<bool> {
        if self.done >= self.left {
            return Ok(false);
        }
        self.done += 1;
        if self.done.is_multiple_of(1024)
            && let Some(context) = self.context
        {
            context.check_deadline()?;
        }
        Ok(true)
    }

    /// Returns the number of steps taken.
    pub(crate) fn done(&self) -> usize {
        self.done
    }

    /// Checks the deadline, for loops that take no steps.
    pub(crate) fn check_deadline(&self) -> Result<()> {
        match self.context {
            Some(context) => Ok(context.check_deadline()?),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stop_at_the_maximum() {
        let mut steps = Steps::new(3, None);
        let taken = (0..10).filter(|_| steps.step().unwrap()).count();
        assert_eq!(taken, 3);
        assert_eq!(steps.done(), 3);
    }

    #[test]
    fn kept_text_grows_with_the_source_bytes() {
        let mut budget = Budget::new(&Context::pure());
        assert!(budget.take_text(TEXT_BASE, 0));
        assert!(!budget.take_text(1, 0));
        assert!(budget.exhausted);
        let mut budget = Budget::new(&Context::pure());
        assert!(budget.take_text(TEXT_BASE + 2000, 1000));
        assert!(!budget.take_text(MAX_TEXT, usize::MAX));
    }

    fn edges(limit: usize) -> Vec<usize> {
        let near = |value: usize| [value.saturating_sub(1), value, value.saturating_add(1)];
        [near(0), near(limit), near(usize::MAX)].concat()
    }

    #[test]
    fn a_budget_gives_at_most_what_it_has() {
        for left in edges(1000) {
            for amount in [edges(left), edges(1000)].concat() {
                for used_up in [false, true] {
                    let (mut rest, mut exhausted) = (left, used_up);
                    let taken = take(&mut rest, amount, &mut exhausted);
                    let case = format!("{amount} of {left}");
                    assert_eq!(taken, amount <= left, "{case}");
                    assert_eq!(rest, if taken { left - amount } else { 0 }, "{case}");
                    assert_eq!(exhausted, used_up || !taken, "{case}");
                }
            }
        }
    }

    #[test]
    fn kept_text_never_passes_its_limit() {
        let half = (MAX_TEXT - TEXT_BASE) / TEXT_FACTOR;
        for source in edges(half) {
            let wide = TEXT_FACTOR as u128 * source as u128 + TEXT_BASE as u128;
            let limit = wide.min(MAX_TEXT as u128) as usize;
            for used in edges(limit).into_iter().filter(|&used| used <= limit) {
                for count in [edges(limit - used), edges(limit)].concat() {
                    let mut budget = Budget::new(&Context::pure());
                    let case = format!("{count} after {used} of {limit}");
                    assert!(budget.take_text(used, source), "{case}");
                    assert_eq!(budget.text_left(source), limit - used, "{case}");
                    let fits = used as u128 + count as u128 <= limit as u128;
                    assert_eq!(budget.take_text(count, source), fits, "{case}");
                    assert_eq!(budget.exhausted, !fits, "{case}");
                    let kept = if fits { used + count } else { used };
                    assert_eq!(budget.text_left(source), limit - kept, "{case}");
                }
            }
        }
    }
}
