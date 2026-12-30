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
const CURRENCY_SIGNS_DATA: &str = "\
US$\tUSD\t$
CA$\tCAD\t$
A$\tAUD\t$
USD\tUSD\t$
CAD\tCAD\t$
AUD\tAUD\t$
EUR\tEUR\t€
GBP\tGBP\t£
JPY\tJPY\t¥
CNY\tCNY\t¥
INR\tINR\t₹
KRW\tKRW\t₩
CHF\tCHF\tCHF
$\t\t$
£\t\t£
€\t\t€
¥\t\t¥
₹\t\t₹
₩\t\t₩";

pub(crate) fn currency_signs() -> impl Iterator<Item = (&'static str, Currency)> {
    CURRENCY_SIGNS_DATA.lines().filter_map(|line| {
        let mut parts = line.split('\t');
        let sign = parts.next()?;
        let code = parts.next().filter(|s| !s.is_empty());
        let symbol = parts.next()?;
        Some((sign, Currency::new(code, symbol)))
    })
}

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
