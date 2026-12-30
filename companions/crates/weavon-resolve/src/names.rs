use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

macro_rules! wire_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $($(#[$variant_meta:meta])* $variant:ident => $wire:literal,)+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        $vis enum $name {
            $($(#[$variant_meta])* $variant,)+
        }

        impl $name {
            /// Each variant, in the order of the specification.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// Returns the name of the variant on the wire.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire,)+
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}
pub(crate) use wire_enum;

/// A text that does not have the form that its type requires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidText {
    expected: &'static str,
}

impl InvalidText {
    pub(crate) const fn expected(expected: &'static str) -> Self {
        InvalidText { expected }
    }
}

impl fmt::Display for InvalidText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Expected {}", self.expected)
    }
}

impl std::error::Error for InvalidText {}

macro_rules! checked_text {
    ($($(#[$meta:meta])* $name:ident: $expected:literal, $valid:expr;)+) => {$(
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Cow<'static, str>);

        impl $name {
            /// Checks `text`.
            ///
            /// # Errors
            ///
            /// The text does not have the form that the type requires.
            pub fn new(text: impl Into<String>) -> Result<Self, InvalidText> {
                let text = text.into();
                let valid: fn(&str) -> bool = $valid;
                if valid(&text) {
                    Ok(Self(Cow::Owned(text)))
                } else {
                    Err(InvalidText::expected($expected))
                }
            }

            /// Returns the text.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )+};
}

checked_text! {
    /// A text with at least one character.
    NonEmptyText: "at least one character", |text| !text.is_empty();
    /// The name `subsystem.rule` of a deterministic matching rule.
    RuleId: "a rule name such as `fill.acroform_tooltip_exact`", is_rule_id;
    /// The name of a quantity of a number graph.
    QuantityId: "a name of 1 to 128 letters, digits and `_.:/-`", is_graph_id;
    /// The name of a relation of a number graph.
    RelationId: "a name of 1 to 128 letters, digits and `_.:/-`", is_graph_id;
    /// The name of a finding of a number graph.
    FindingId: "a name of 1 to 128 letters, digits and `_.:/-`", is_graph_id;
    /// A verbatim quote of 1 to 512 characters.
    QuoteExcerpt: "1 to 512 characters", |text| (1..=QUOTE_LIMIT).contains(&text.chars().count());
    /// A spreadsheet formula on one line that starts with `=`.
    FormulaText: "a formula on one line that starts with `=`", is_formula;
    /// The `id` of an HTML element. It has no white space.
    HtmlId: "an HTML id with no white space", |text| {
        !text.is_empty() && !text.contains(|c: char| c.is_whitespace() || c.is_control())
    };
}

const QUOTE_LIMIT: usize = 512;

fn is_rule_id(text: &str) -> bool {
    let mut parts = text.split('.');
    let valid = |part: &str, hyphen: bool| {
        part.starts_with(|c: char| c.is_ascii_lowercase())
            && part.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || (hyphen && b == b'-')
            })
    };
    let subsystem = parts.next().is_some_and(|part| valid(part, false));
    let mut rules = parts.peekable();
    subsystem && rules.peek().is_some() && rules.all(|part| valid(part, true))
}

fn is_graph_id(text: &str) -> bool {
    text.len() <= 128
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:/-".contains(&b))
}

fn is_formula(text: &str) -> bool {
    text.len() > 1 && text.starts_with('=') && !text.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
}

impl NonEmptyText {
    pub(crate) fn built(text: String) -> Self {
        debug_assert!(!text.is_empty(), "a built text has a literal part");
        NonEmptyText(Cow::Owned(text))
    }

    pub(crate) fn quoted(quote: &QuoteExcerpt) -> Self {
        NonEmptyText(quote.0.clone())
    }
}

impl RuleId {
    pub(crate) const fn known(text: &'static str) -> Self {
        RuleId(Cow::Borrowed(text))
    }
}

impl QuoteExcerpt {
    /// Returns the first 512 characters of `text`, or `None` when the text
    /// is empty.
    pub fn first_of(text: &str) -> Option<Self> {
        (!text.is_empty()).then(|| Self(Cow::Owned(text.chars().take(QUOTE_LIMIT).collect())))
    }
}

impl QuoteExcerpt {
    pub(crate) fn of(text: &NonEmptyText) -> Self {
        Self(Cow::Owned(
            text.as_str().chars().take(QUOTE_LIMIT).collect(),
        ))
    }
}

impl FindingId {
    pub(crate) fn of(relation: &RelationId) -> Self {
        Self(relation.0.clone())
    }
}

/// A SHA-256 digest. It prints as 64 lowercase hexadecimal digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha256Digest([u8; 32]);

impl Sha256Digest {
    /// Returns the digest with the bytes `bytes`.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Sha256Digest(bytes)
    }

    /// Returns the bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sha256Digest({self})")
    }
}

impl FromStr for Sha256Digest {
    type Err = InvalidText;

    /// Reads 64 lowercase hexadecimal digits.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || InvalidText::expected("64 lowercase hexadecimal digits");
        let digit = |b: u8| match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            _ => Err(invalid()),
        };
        if text.len() != 64 {
            return Err(invalid());
        }
        let mut bytes = [0u8; 32];
        let (pairs, _) = text.as_bytes().as_chunks::<2>();
        for (byte, [high, low]) in bytes.iter_mut().zip(pairs) {
            *byte = digit(*high)? << 4 | digit(*low)?;
        }
        Ok(Sha256Digest(bytes))
    }
}

/// A list with at least one item.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NonEmpty<T> {
    first: T,
    rest: Vec<T>,
}

impl<T> NonEmpty<T> {
    /// Returns the list with the one item `first`.
    pub const fn new(first: T) -> Self {
        NonEmpty {
            first,
            rest: Vec::new(),
        }
    }

    /// Returns the items of `items`, or `None` when there are none.
    pub fn from_vec(items: Vec<T>) -> Option<Self> {
        let mut items = items.into_iter();
        let first = items.next()?;
        Some(NonEmpty {
            first,
            rest: items.collect(),
        })
    }

    /// Adds `item` at the end.
    #[must_use]
    pub fn and(mut self, item: T) -> Self {
        self.rest.push(item);
        self
    }

    /// Returns the first item.
    pub const fn first(&self) -> &T {
        &self.first
    }

    /// Returns the items in order.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        std::iter::once(&self.first).chain(&self.rest)
    }
}

/// A finite number from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Probability(f64);

impl Probability {
    /// The probability 0.
    pub const ZERO: Self = Probability(0.0);

    /// Returns `value`, or `None` when it is not a number from 0 to 1.
    pub fn new(value: f64) -> Option<Self> {
        (0.0..=1.0).contains(&value).then_some(Probability(value))
    }

    /// Returns the number.
    pub const fn get(self) -> f64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_names_have_a_subsystem_and_a_rule() {
        for good in ["fill.a", "pull_back.para-id", "a.b.c_1"] {
            assert!(RuleId::new(good).is_ok(), "{good}");
        }
        for bad in [
            "", "fill", "fill.", ".a", "Fill.a", "fi-ll.a", "a..b", "a.1", "a.b\n",
        ] {
            assert!(RuleId::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn graph_names_have_up_to_128_characters() {
        assert!(QuantityId::new("q_1:a/b.c-d").is_ok());
        assert!(QuantityId::new("q".repeat(128)).is_ok());
        for bad in [
            String::new(),
            "_q".into(),
            "q q".into(),
            "q".repeat(129),
            "q\n".into(),
        ] {
            assert!(QuantityId::new(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_digest_reads_only_64_lowercase_digits() {
        let text = "0123456789abcdef".repeat(4);
        assert_eq!(
            text.parse::<Sha256Digest>()
                .map(|digest| digest.to_string()),
            Ok(text.clone())
        );
        for bad in [
            text.to_uppercase(),
            format!("{text}\n"),
            text[1..].into(),
            "é".repeat(32),
        ] {
            assert!(bad.parse::<Sha256Digest>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_quote_counts_characters_and_not_bytes() {
        assert!(QuoteExcerpt::new("é".repeat(512)).is_ok());
        assert!(QuoteExcerpt::new("é".repeat(513)).is_err());
        let cut =
            QuoteExcerpt::first_of(&"é".repeat(600)).map(|quote| quote.as_str().chars().count());
        assert_eq!(cut, Some(512));
        assert_eq!(QuoteExcerpt::first_of(""), None);
    }

    #[test]
    fn a_probability_is_from_0_to_1() {
        assert!(Probability::new(0.01).is_some());
        for bad in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
            assert!(Probability::new(bad).is_none(), "{bad}");
        }
    }
}
