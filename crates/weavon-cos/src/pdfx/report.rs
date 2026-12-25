use crate::map::CosSet;
use std::hash::Hash;

use crate::object::ObjRef;

/// Tells whether a finding breaks the conformance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CheckSeverity {
    /// The file does not conform.
    Error,
    /// The standard gives a recommendation, or its public descriptions do not
    /// agree. The file can conform.
    Warning,
}

/// One place where a document breaks the rule `R`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct CheckFinding<R> {
    /// The broken rule.
    pub rule: R,
    /// Whether the finding breaks the conformance.
    pub severity: CheckSeverity,
    /// The 1-based number of the page, for a finding on a page.
    pub page: Option<usize>,
    /// The object that breaks the rule, when it is an indirect object.
    pub object: Option<ObjRef>,
    /// What is wrong.
    pub message: String,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Place {
    pub(super) page: Option<usize>,
    pub(super) object: Option<ObjRef>,
}

impl Place {
    pub(super) const DOCUMENT: Place = Place {
        page: None,
        object: None,
    };

    pub(super) fn object(object: Option<ObjRef>) -> Place {
        Place { page: None, object }
    }

    pub(super) fn page(number: usize, object: Option<ObjRef>) -> Place {
        Place {
            page: Some(number),
            object,
        }
    }
}

pub(super) struct Findings<R> {
    list: Vec<CheckFinding<R>>,
    seen: CosSet<CheckFinding<R>>,
}

impl<R> Default for Findings<R> {
    fn default() -> Self {
        Findings {
            list: Vec::new(),
            seen: CosSet::new(),
        }
    }
}

impl<R: Copy + Eq + Hash> Findings<R> {
    pub(super) fn add(
        &mut self,
        rule: R,
        severity: CheckSeverity,
        place: Place,
        message: impl Into<String>,
    ) {
        self.add_inner(rule, severity, place, message.into());
    }

    #[inline(never)]
    fn add_inner(&mut self, rule: R, severity: CheckSeverity, place: Place, message: String) {
        let finding = CheckFinding {
            rule,
            severity,
            page: place.page,
            object: place.object,
            message,
        };
        if self.seen.insert(finding.clone()) {
            self.list.push(finding);
        }
    }

    pub(super) fn into_vec(self) -> Vec<CheckFinding<R>> {
        self.list
    }
}

pub(super) fn is_conforming<R>(findings: &[CheckFinding<R>]) -> bool {
    findings
        .iter()
        .all(|finding| finding.severity != CheckSeverity::Error)
}
