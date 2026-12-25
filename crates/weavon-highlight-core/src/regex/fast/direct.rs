use super::{Bail, Limit, Pred, Slots};
use weavon_ast::slicing::SliceExt as _;

/// Direct flat matcher for the most common capture-free regex shapes
/// (identifiers, integer literals, simple character runs, exact ASCII literals).
/// Avoids constructing `Run` / `Cont` recursion frames and stack `Slots`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Direct {
    Lit(Box<[u8]>),
    Repeat(Pred),
    CharThenRepeat {
        first: Pred,
        rest: Pred,
    },
    CharRepeatOpt {
        first: Pred,
        rest: Pred,
        opt: Pred,
    },
    Char2Repeat {
        first: Pred,
        second: Pred,
        rest: Pred,
    },
}

impl Direct {
    #[inline(always)]
    fn scan_one(pred: &Pred, input: &str, pos: usize) -> Option<usize> {
        let bytes = input.as_bytes();
        let &b = bytes.get(pos)?;
        if b < 128 {
            ((pred.ascii >> b) & 1 == 1).then_some(pos + 1)
        } else {
            let c = input.get(pos..)?.chars().next()?;
            pred.matches(c).then_some(pos + c.len_utf8())
        }
    }

    #[inline(always)]
    fn scan_repeat(
        pred: &Pred,
        input: &str,
        pos: usize,
        steps: &mut usize,
        limit: &mut Limit,
    ) -> Result<usize, Bail> {
        pred.run_end(input, pos, steps, limit).map_err(|_| Bail {
            steps: *steps,
            budget_exhausted: true,
        })
    }

    #[inline(never)]
    pub(super) fn run(
        &self,
        input: &str,
        mut limit: Limit,
    ) -> Result<(Option<usize>, usize), Bail> {
        let max_steps = limit.max_steps;
        if max_steps == 0 {
            return Err(Bail {
                steps: 0,
                budget_exhausted: true,
            });
        }
        match self {
            Direct::Lit(lit) => {
                let n = lit.len();
                if n > max_steps {
                    return Err(Bail {
                        steps: max_steps,
                        budget_exhausted: true,
                    });
                }
                if input
                    .as_bytes()
                    .get(..n)
                    .is_some_and(|slice| slice == &**lit)
                {
                    Ok((Some(n), n))
                } else {
                    Ok((None, n))
                }
            }
            Direct::Repeat(pred) => {
                let mut steps = 1usize;
                let end = Self::scan_repeat(pred, input, 0, &mut steps, &mut limit)?;
                Ok(((end > 0).then_some(end), steps))
            }
            Direct::CharThenRepeat { first, rest } => {
                let Some(pos) = Self::scan_one(first, input, 0) else {
                    return Ok((None, 1));
                };
                if max_steps < 2 {
                    return Err(Bail {
                        steps: max_steps,
                        budget_exhausted: true,
                    });
                }
                let mut steps = 2usize;
                let end = Self::scan_repeat(rest, input, pos, &mut steps, &mut limit)?;
                Ok((Some(end), steps))
            }
            Direct::CharRepeatOpt { first, rest, opt } => {
                let Some(pos) = Self::scan_one(first, input, 0) else {
                    return Ok((None, 1));
                };
                if max_steps < 2 {
                    return Err(Bail {
                        steps: max_steps,
                        budget_exhausted: true,
                    });
                }
                let mut steps = 2usize;
                let mut end = Self::scan_repeat(rest, input, pos, &mut steps, &mut limit)?;
                if let Some(after_opt) = Self::scan_one(opt, input, end) {
                    if steps >= max_steps {
                        return Err(Bail {
                            steps: max_steps,
                            budget_exhausted: true,
                        });
                    }
                    steps += 1;
                    end = after_opt;
                }
                Ok((Some(end), steps))
            }
            Direct::Char2Repeat {
                first,
                second,
                rest,
            } => {
                let Some(p1) = Self::scan_one(first, input, 0) else {
                    return Ok((None, 1));
                };
                if max_steps < 2 {
                    return Err(Bail {
                        steps: max_steps,
                        budget_exhausted: true,
                    });
                }
                let Some(p2) = Self::scan_one(second, input, p1) else {
                    return Ok((None, 2));
                };
                let mut steps = 2usize;
                let end = Self::scan_repeat(rest, input, p2, &mut steps, &mut limit)?;
                Ok(((end > p2).then_some(end), steps))
            }
        }
    }
}

/// Direct flat matcher for common single-capture string-opener shapes like
/// `[uUrR]?("""|''')` and `("""|''')`, avoiding recursive `Run::node` frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectCaptureAlt2 {
    pub prefix: Option<Pred>,
    pub group: usize,
    pub lit1: Box<[u8]>,
    pub lit2: Box<[u8]>,
}

impl DirectCaptureAlt2 {
    #[inline(never)]
    pub(super) fn run(
        &self,
        input: &str,
        slots: &mut Slots,
        max_steps: usize,
    ) -> Result<(Option<usize>, usize), Bail> {
        let mut start = 0usize;
        let mut steps = 0usize;
        if let Some(prefix) = &self.prefix {
            if max_steps == 0 {
                return Err(Bail {
                    steps: 0,
                    budget_exhausted: true,
                });
            }
            steps = 1;
            if let Some(p1) = Direct::scan_one(prefix, input, 0) {
                start = p1;
            }
        }
        let tail = input.as_bytes().get(start..).unwrap_or(&[]);
        for lit in [&*self.lit1, &*self.lit2] {
            let need = steps + lit.len();
            if need > max_steps {
                return Err(Bail {
                    steps: max_steps,
                    budget_exhausted: true,
                });
            }
            if tail.starts_with(lit) {
                *slots.at_mut(self.group) = Some((start, lit.len()));
                return Ok((Some(start + lit.len()), need.max(1)));
            }
            steps += 1;
        }
        Ok((None, steps.max(1)))
    }
}
