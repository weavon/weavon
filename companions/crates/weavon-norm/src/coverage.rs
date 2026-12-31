use crate::{Error, Fuel, Result, metered};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    UnsupportedLogic,
    AmbiguousSyntax,
    ExternalFact,
    OpenTextured,
    Discretionary,
}
impl Reason {
    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::UnsupportedLogic => "unsupported_logic_fragment",
            Self::AmbiguousSyntax => "ambiguous_syntax",
            Self::ExternalFact => "external_fact_dependent",
            Self::OpenTextured => "open_textured_standard",
            Self::Discretionary => "discretionary_judgment",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Structural,
    Formalized,
    Partial(Reason),
    Outside(Reason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalysisScope {
    Inapplicable,
    Fragment,
    AllClauses,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Coverage {
    pub total: usize,
    pub formalized: usize,
    pub partial: usize,
    pub out_of_fragment: usize,
}
impl Coverage {
    pub fn scope(&self) -> AnalysisScope {
        if self.total == 0 {
            AnalysisScope::Inapplicable
        } else if self.formalized == self.total {
            AnalysisScope::AllClauses
        } else {
            AnalysisScope::Fragment
        }
    }

    pub(crate) fn record(&mut self, status: Status) {
        match status {
            Status::Structural => return,
            Status::Formalized => self.formalized += 1,
            Status::Partial(_) => self.partial += 1,
            Status::Outside(_) => self.out_of_fragment += 1,
        }
        self.total += 1;
    }

    pub fn share(&self, f: &mut Fuel) -> Result<String> {
        metered(f, |f| {
            f.reserve(32)?;
            f.step(8)?;
            if self
                .formalized
                .checked_add(self.partial)
                .and_then(|x| x.checked_add(self.out_of_fragment))
                != Some(self.total)
            {
                return Err(Error::WireRange);
            }
            if self.formalized == 0 {
                return Ok("0".into());
            }
            if self.formalized == self.total {
                return Ok("1".into());
            }
            let d = self.total as u128;
            let n = self.formalized as u128 * 10_000_000;
            let (mut q, r) = (n / d, n % d);
            if r * 2 > d || (r * 2 == d && q % 2 == 1) {
                q += 1;
            }
            if !(1..10_000_000).contains(&q) {
                return Err(Error::WireRange);
            }
            Ok(format!("0.{q:07}").trim_end_matches('0').to_owned())
        })
    }
}
