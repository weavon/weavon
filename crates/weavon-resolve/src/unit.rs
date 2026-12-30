use crate::json::Writer;
use crate::names::{InvalidText, NonEmptyText};

/// An ISO 4217 currency code, three capital letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CurrencyCode([u8; 3]);

impl CurrencyCode {
    /// Reads three capital letters.
    ///
    /// # Errors
    ///
    /// The text is not three capital letters from `A` to `Z`.
    pub fn new(code: &str) -> Result<Self, InvalidText> {
        match code.as_bytes() {
            &[a, b, c] if [a, b, c].iter().all(u8::is_ascii_uppercase) => {
                Ok(CurrencyCode([a, b, c]))
            }
            _ => Err(InvalidText::expected("three capital letters")),
        }
    }
}

/// The unit of a number. Two quantities add only when their units are equal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Unit {
    /// A currency with a known code.
    Currency(CurrencyCode),
    /// A currency symbol that does not name one currency, for example `$`.
    CurrencySymbol(NonEmptyText),
    /// Percent.
    Percent,
    /// Percentage points, an absolute difference of two percents.
    PercentagePoints,
    /// Basis points.
    BasisPoints,
    /// An index number.
    Index {
        /// The base of the index, for example `2017=100`.
        base: Option<NonEmptyText>,
    },
    /// A count of things.
    Count {
        /// The things, for example `sites`.
        label: NonEmptyText,
    },
    /// A number with no unit.
    Dimensionless,
    /// A different unit.
    Other {
        /// The unit as the document prints it.
        label: NonEmptyText,
    },
}

impl Unit {
    pub(crate) fn write_json(&self, w: &mut Writer) {
        match self {
            Unit::Currency(CurrencyCode(code)) => {
                w.str("kind", "currency");
                let text = std::str::from_utf8(code).unwrap_or("");
                w.str("code", text);
            }
            Unit::CurrencySymbol(symbol) => {
                w.str("kind", "currency_symbol");
                w.str("symbol", symbol.as_str());
            }
            Unit::Percent => w.str("kind", "percent"),
            Unit::PercentagePoints => w.str("kind", "percentage_points"),
            Unit::BasisPoints => w.str("kind", "basis_points"),
            Unit::Index { base } => {
                w.str("kind", "index");
                if let Some(base) = base {
                    w.str("base", base.as_str());
                }
            }
            Unit::Count { label } => {
                w.str("kind", "count");
                w.str("label", label.as_str());
            }
            Unit::Dimensionless => w.str("kind", "dimensionless"),
            Unit::Other { label } => {
                w.str("kind", "other");
                w.str("label", label.as_str());
            }
        }
    }
}
