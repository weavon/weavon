//! Units of measure.

/// A currency, named by its ISO 4217 code when the document gives one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Currency {
    /// The ISO 4217 code, for example `USD`.
    pub code: Option<&'static str>,
    /// The printed symbol, for example `$`.
    pub symbol: &'static str,
}

impl Currency {
    const fn new(code: Option<&'static str>, symbol: &'static str) -> Self {
        Self { code, symbol }
    }

    /// Whether both can name the same money. A bare `$` can be `USD`.
    #[must_use]
    pub fn can_equal(self, other: Self) -> bool {
        self.symbol == other.symbol
            && (self.code == other.code || self.code.is_none() || other.code.is_none())
    }
}

/// Printed currency signs. A longer sign comes before a sign that it contains.
pub(crate) const CURRENCY_SIGNS: &[(&str, Currency)] = &[
    ("US$", Currency::new(Some("USD"), "$")),
    ("CA$", Currency::new(Some("CAD"), "$")),
    ("A$", Currency::new(Some("AUD"), "$")),
    ("USD", Currency::new(Some("USD"), "$")),
    ("CAD", Currency::new(Some("CAD"), "$")),
    ("AUD", Currency::new(Some("AUD"), "$")),
    ("EUR", Currency::new(Some("EUR"), "€")),
    ("GBP", Currency::new(Some("GBP"), "£")),
    ("JPY", Currency::new(Some("JPY"), "¥")),
    ("CNY", Currency::new(Some("CNY"), "¥")),
    ("INR", Currency::new(Some("INR"), "₹")),
    ("KRW", Currency::new(Some("KRW"), "₩")),
    ("CHF", Currency::new(Some("CHF"), "CHF")),
    ("$", Currency::new(None, "$")),
    ("£", Currency::new(None, "£")),
    ("€", Currency::new(None, "€")),
    ("¥", Currency::new(None, "¥")),
    ("₹", Currency::new(None, "₹")),
    ("₩", Currency::new(None, "₩")),
];

/// The unit of a number.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unit {
    /// Money.
    Currency(Currency),
    /// A percentage.
    Percent,
    /// A difference between two percentages.
    PercentagePoints,
    /// A hundredth of a percentage point.
    BasisPoints,
    /// An index with its base period, for example `1982-84=100`.
    Index {
        /// The base period, when the document prints it.
        base: Option<String>,
    },
    /// A count of things.
    Count {
        /// What is counted.
        label: String,
    },
    /// A plain ratio.
    Dimensionless,
    /// A unit that the document names in its own words.
    Other {
        /// The words of the document.
        label: String,
    },
}

impl Unit {
    /// Whether two numbers with these units can be compared or added.
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Unit::Currency(left), Unit::Currency(right)) => left.can_equal(*right),
            _ => self == other,
        }
    }
}
