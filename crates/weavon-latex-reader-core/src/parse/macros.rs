//! The macros of the document.

use std::sync::OnceLock;

use super::*;

#[derive(Debug, Clone)]
pub struct Macro {
    pub parameters: usize,
    pub default: Option<Vec<Tok>>,
    pub signature: Option<Arc<Signature>>,
    pub body: Arc<[Tok]>,
    pub delimiters: Option<Arc<Delimiters>>,
    /// True when a `\usepackage` file defined the macro.
    pub from_package: bool,
    pub facts: BodyFacts,
}

/// What the body of a macro holds. A copy of the macro keeps the results, so
/// many `\let` commands read a long body one time.
#[derive(Debug, Clone, Default)]
pub struct BodyFacts {
    is_plain_text: OnceLock<bool>,
}

impl Macro {
    pub fn has_no_arguments(&self) -> bool {
        self.parameters == 0
            && self.default.is_none()
            && self.signature.is_none()
            && self.delimiters.is_none()
    }

    pub fn gives_plain_text(&self) -> bool {
        self.has_no_arguments()
            && *self.facts.is_plain_text.get_or_init(|| {
                let plain = |tok: &Tok| matches!(tok.tag(), KindTag::Letters | KindTag::Space);
                self.body.iter().all(plain)
            })
    }
}
