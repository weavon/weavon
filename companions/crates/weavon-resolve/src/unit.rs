use crate::json::{Fields, Json};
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
    pub(crate) fn json(&self) -> Json {
        let kind = |kind: &str| Fields::default().with("kind", Json::text(kind));
        let fields = match self {
            Unit::Currency(CurrencyCode(code)) => kind("currency").with(
                "code",
                Json::text(code.map(char::from).iter().collect::<String>()),
            ),
            Unit::CurrencySymbol(symbol) => {
                kind("currency_symbol").with("symbol", Json::text(symbol))
            }
            Unit::Percent => kind("percent"),
            Unit::PercentagePoints => kind("percentage_points"),
            Unit::BasisPoints => kind("basis_points"),
            Unit::Index { base } => kind("index").with_some("base", base.as_ref().map(Json::text)),
            Unit::Count { label } => kind("count").with("label", Json::text(label)),
            Unit::Dimensionless => kind("dimensionless"),
            Unit::Other { label } => kind("other").with("label", Json::text(label)),
        };
        fields.object()
    }
}
