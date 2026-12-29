//! A check, and what a pack can ask of it.

use std::fmt;

use crate::extension::ExtensionCheck;
use crate::rule::Operator;
use crate::scope::{Element, FileKind};
use crate::unit::Unit;
use crate::vocabulary::CheckType;

const LENGTH_TOLERANCE_PT: f64 = 0.5;
const TYPE_TOLERANCE_PT: f64 = 0.06;
const RESOLUTION_TOLERANCE_DPI: f64 = 0.5;
const FLOAT_TOLERANCE: f64 = 1e-9;

/// What a rule measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Check {
    /// A check of the closed vocabulary.
    Vocabulary(CheckType),
    /// A check outside the closed vocabulary.
    Extension(ExtensionCheck),
}

/// The operators, units, elements, files and values that a check permits.
///
/// The first element and the first file are the defaults of [`crate::FactKey::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckSpec {
    /// The permitted operators.
    pub operators: &'static [Operator],
    /// The permitted units.
    pub units: &'static [Unit],
    /// The permitted elements.
    pub elements: &'static [Element],
    /// The permitted files.
    pub file_kinds: &'static [FileKind],
    /// The permitted tokens. An empty list permits each token.
    pub values: &'static [&'static str],
}

impl CheckSpec {
    pub(crate) const fn number(
        units: &'static [Unit],
        elements: &'static [Element],
        file_kinds: &'static [FileKind],
    ) -> Self {
        Self {
            operators: &[
                Operator::Eq,
                Operator::Lte,
                Operator::Gte,
                Operator::Between,
            ],
            units,
            elements,
            file_kinds,
            values: &[],
        }
    }

    pub(crate) const fn threshold(
        units: &'static [Unit],
        elements: &'static [Element],
        file_kinds: &'static [FileKind],
    ) -> Self {
        Self {
            operators: &[Operator::Eq, Operator::Gte],
            units,
            elements,
            file_kinds,
            values: &[],
        }
    }

    pub(crate) const fn flag(
        elements: &'static [Element],
        file_kinds: &'static [FileKind],
    ) -> Self {
        Self {
            operators: &[Operator::Required, Operator::Prohibited],
            units: &[Unit::Bool],
            elements,
            file_kinds,
            values: &[],
        }
    }

    pub(crate) const fn token(
        values: &'static [&'static str],
        elements: &'static [Element],
        file_kinds: &'static [FileKind],
    ) -> Self {
        Self {
            operators: &[Operator::Eq],
            units: &[Unit::EnumStr],
            elements,
            file_kinds,
            values,
        }
    }

    pub(crate) const fn set(
        values: &'static [&'static str],
        elements: &'static [Element],
        file_kinds: &'static [FileKind],
    ) -> Self {
        Self {
            operators: &[Operator::InSet, Operator::NotInSet],
            units: &[Unit::StringList],
            elements,
            file_kinds,
            values,
        }
    }
}

impl Check {
    /// The operators, units, elements, files and values that this check permits.
    #[must_use]
    pub const fn spec(self) -> CheckSpec {
        match self {
            Self::Vocabulary(check) => check.spec(),
            Self::Extension(check) => check.spec(),
        }
    }

    /// The name in packs and in reports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vocabulary(check) => check.as_str(),
            Self::Extension(check) => check.as_str(),
        }
    }

    /// The check that has this name in packs and in reports.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        CheckType::parse(name)
            .map(Self::Vocabulary)
            .or_else(|| ExtensionCheck::parse(name).map(Self::Extension))
    }

    /// Whether the check permits this element in this file.
    #[must_use]
    pub fn permits(self, element: Element, file_kind: FileKind) -> bool {
        let spec = self.spec();
        let listed = spec.elements.contains(&element) && spec.file_kinds.contains(&file_kind);
        let paired = match self {
            Self::Vocabulary(check) if check.pairs_figure_text_with_figures() => {
                (element == Element::FigureText) == (file_kind == FileKind::Figure)
            }
            _ => true,
        };
        listed && paired
    }

    /// The rounding tolerance of a comparison.
    ///
    /// Lengths compare in points. A page or a margin gets 0.5 pt, because PDF files round A4 to
    /// 595 by 842 pt and Word rounds to 1/20 pt. A type size gets 0.06 pt, because TeX uses 72.27
    /// points to the inch, so 14-point type from TeX measures 13.948 pt. A resolution gets
    /// 0.5 dpi, because image tools round it to an integer. Each other number compares exactly.
    #[must_use]
    pub const fn tolerance(self) -> f64 {
        match self {
            Self::Vocabulary(CheckType::FontSize | CheckType::LineLeading) => TYPE_TOLERANCE_PT,
            Self::Vocabulary(CheckType::ResolutionDpi)
            | Self::Extension(ExtensionCheck::LineArtResolution) => RESOLUTION_TOLERANCE_DPI,
            _ => match self.spec().units {
                [Unit::Inch, ..] => LENGTH_TOLERANCE_PT,
                _ => FLOAT_TOLERANCE,
            },
        }
    }
}

impl From<CheckType> for Check {
    fn from(check: CheckType) -> Self {
        Self::Vocabulary(check)
    }
}

impl From<ExtensionCheck> for Check {
    fn from(check: ExtensionCheck) -> Self {
        Self::Extension(check)
    }
}

impl fmt::Display for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
