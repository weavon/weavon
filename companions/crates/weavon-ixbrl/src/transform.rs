//! The number formats of the Inline XBRL Transformation Registry.
//!
//! Versions 1 to 3 restrict digit groups. Versions 4 and 5 permit separators
//! anywhere in the integer part.

use crate::decimal::Decimal;
use crate::name::Name;

const REGISTRY: &str = "http://www.xbrl.org/inlineXBRL/transformation/";
const DASHES: &str =
    "-\u{58a}\u{5be}\u{2010}\u{2011}\u{2012}\u{2013}\u{2014}\u{2015}\u{fe58}\u{fe63}\u{ff0d}";

#[derive(Debug, Clone, Copy)]
pub(crate) enum Format {
    /// Digits with a decimal mark and with separators between the digits.
    Separated {
        decimal_mark: char,
        separators: &'static str,
        grouping: Grouping,
    },
    /// Digits with words, for example `3.000 euro 5 cent`.
    WithUnits {
        separators: &'static str,
        grouping: Grouping,
    },
    /// One dash that stands for zero.
    Dash(&'static str),
    /// Each text stands for zero.
    Zero,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Grouping {
    RequiredThousands,
    Thousands,
    Indian,
    Free,
}

const fn separated(decimal_mark: char, separators: &'static str, grouping: Grouping) -> Format {
    Format::Separated {
        decimal_mark,
        separators,
        grouping,
    }
}

/// A number as the document prints it, with no sign and no scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Printed {
    pub(crate) magnitude: Decimal,
    pub(crate) shown_decimals: u32,
}

impl Printed {
    const ZERO: Printed = Printed {
        magnitude: Decimal::ZERO,
        shown_decimals: 0,
    };

    fn new(whole: &str, fraction: &str) -> Option<Self> {
        Some(Printed {
            magnitude: Decimal::from_digits(whole, fraction)?,
            shown_decimals: u32::try_from(fraction.len()).ok()?,
        })
    }
}

impl Format {
    pub(crate) fn of(name: &Name) -> Option<Self> {
        use Grouping::{Free, Indian, RequiredThousands, Thousands};
        let version = match name.namespace().strip_prefix(REGISTRY)? {
            "2010-04-20" => 1,
            "2011-07-31" => 2,
            "2015-02-26" => 3,
            "2020-02-12" => 4,
            "2022-02-16" => 5,
            _ => return None,
        };
        Some(match (version, name.local()) {
            (1, "numcommadot") => separated('.', ",", RequiredThousands),
            (1, "numdotcomma") => separated(',', ".", RequiredThousands),
            (1, "numspacedot") => separated('.', " \u{a0}", RequiredThousands),
            (1, "numspacecomma") => separated(',', " \u{a0}", RequiredThousands),
            (1, "numcomma") => separated(',', "", Thousands),
            (1, "numdash") => Self::Dash("-"),
            (2 | 3, "numdotdecimal") => separated('.', ", \u{a0}", Thousands),
            (2 | 3, "numcommadecimal") => separated(',', ". \u{a0}", Thousands),
            (3, "numdotdecimalin") => separated('.', ", \u{a0}", Indian),
            (2 | 3, "numunitdecimal") => Self::WithUnits {
                separators: ".,，",
                grouping: Thousands,
            },
            (3, "numunitdecimalin") => Self::WithUnits {
                separators: ", \u{a0}",
                grouping: Indian,
            },
            (2 | 3, "zerodash") => Self::Dash(DASHES),
            (4 | 5, "num-dot-decimal") => separated('.', ", \u{a0}", Free),
            (4 | 5, "num-comma-decimal") => separated(',', ". \u{a0}", Free),
            (5, "num-dot-decimal-apos") => separated('.', ",'`´’′ \u{a0}", Free),
            (5, "num-comma-decimal-apos") => separated(',', ".'`´’′ \u{a0}", Free),
            (4 | 5, "num-unit-decimal") => Self::WithUnits {
                separators: ".,，",
                grouping: Free,
            },
            (5, "num-unit-decimal-apos") => Self::WithUnits {
                separators: ".,，'`´’′＇",
                grouping: Free,
            },
            (4 | 5, "fixed-zero" | "fixedzero") => Self::Zero,
            _ => return None,
        })
    }

    pub(crate) fn read(self, text: &str) -> Option<Printed> {
        match self {
            Format::Zero => Some(Printed::ZERO),
            Format::Dash(dashes) => {
                let mut chars = text.chars();
                let is_dash = chars.next().is_some_and(|c| dashes.contains(c));
                (is_dash && chars.next().is_none()).then_some(Printed::ZERO)
            }
            Format::Separated {
                decimal_mark,
                separators,
                grouping,
            } => {
                let (whole, fraction) = match text.split_once(decimal_mark) {
                    Some((whole, fraction)) => (whole, Some(fraction)),
                    None => (text, None),
                };
                let whole = grouping.join(whole, separators)?;
                let fraction = match (fraction, grouping) {
                    (None, _) => String::new(),
                    (Some(digits), Grouping::Free) => without(digits, " \u{a0}"),
                    (Some(digits), _) => digits.to_owned(),
                };
                let has_empty_fraction = text.contains(decimal_mark) && fraction.is_empty();
                if has_empty_fraction {
                    return None;
                }
                Printed::new(&whole, &fraction)
            }
            Format::WithUnits {
                separators,
                grouping,
            } => read_with_units(text, separators, grouping),
        }
    }
}

/// Reads a number that has no format, in the lexical form of `xs:decimal`.
pub(crate) fn read_plain(text: &str) -> Option<Printed> {
    let digits = text.strip_prefix('+').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    Printed::new(whole, fraction)
}

impl Grouping {
    /// Removes the separators when they are at the permitted places.
    fn join(self, whole: &str, separators: &str) -> Option<String> {
        let groups: Vec<&str> = whole.split(|c| separators.contains(c)).collect();
        let (first, others) = groups.split_first()?;
        let is_valid = match self {
            Grouping::Free => true,
            Grouping::RequiredThousands => {
                (1..=3).contains(&first.len()) && others.iter().all(|group| group.len() == 3)
            }
            Grouping::Thousands => {
                !first.is_empty()
                    && others
                        .iter()
                        .all(|group| !group.is_empty() && group.len() % 3 == 0)
            }
            Grouping::Indian => match others.split_last() {
                None => !first.is_empty(),
                Some((last, middle)) => {
                    (1..=2).contains(&first.len())
                        && middle.iter().all(|group| group.len() == 2)
                        && last.len() == 3
                }
            },
        };
        is_valid.then(|| groups.concat())
    }
}

fn read_with_units(text: &str, separators: &str, grouping: Grouping) -> Option<Printed> {
    let text: String = text.chars().map(halfwidth).collect();
    let is_number_part = |c: char| c.is_ascii_digit() || separators.contains(c);
    let end = text.find(|c| !is_number_part(c))?;
    let whole_end = text[..end].trim_end_matches([' ', '\u{a0}']).len();
    let (whole, rest) = text.split_at(whole_end);
    let fraction_start = rest.find(|c: char| c.is_ascii_digit())?;
    let fraction = &rest[fraction_start..];
    let fraction_end = fraction
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(fraction.len());
    let (hundredths, tail) = fraction.split_at(fraction_end);
    let whole = grouping.join(whole, separators)?;
    if matches!(grouping, Grouping::Thousands)
        && ((whole.starts_with('0') && whole.len() > 1)
            || rest[..fraction_start].contains(['.', ',', '，', '．'])
            || tail.contains(['.', ',', '，', '．']))
    {
        return None;
    }
    if whole.is_empty() || hundredths.len() > 2 || tail.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Printed::new(&whole, &format!("{hundredths:0>2}"))
}

fn without(text: &str, separators: &str) -> String {
    text.chars().filter(|c| !separators.contains(*c)).collect()
}

fn halfwidth(c: char) -> char {
    match c {
        '\u{ff10}'..='\u{ff19}' => {
            char::from_u32(u32::from(c) - 0xff10 + u32::from('0')).unwrap_or(c)
        }
        c => c,
    }
}
