//! Unicode general categories of Unicode 16.0.0 and of Unicode 15.1.0.
//!
//! One table holds the category of each code point in both versions, 4
//! bytes for each run of code points with equal categories. Use the
//! functions without a version suffix for Unicode 16.0.0. Use
//! [`general_category_15_1`] where the output must agree with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->,
//! which uses the Unicode 15.1 tables of GHC.
//!
//! ```
//! use weavon_ast_core::ucd::{self, GeneralCategory};
//!
//! assert_eq!(ucd::general_category('a'), GeneralCategory::LowercaseLetter);
//! assert!(ucd::is_letter('é') && ucd::is_number('٣') && ucd::is_mark('\u{301}'));
//! // U+1C89 is a letter that Unicode 16.0 adds.
//! assert!(ucd::is_letter('\u{1C89}'));
//! assert_eq!(ucd::general_category_15_1('\u{1C89}'), GeneralCategory::NotAssigned);
//! ```

mod table;

use std::sync::OnceLock;
use table::{ASCII_CATS, RUN_COUNT, RUNS_COMPRESSED};

fn decode_runs() -> Box<[u32]> {
    let mut out = Vec::with_capacity(RUN_COUNT);
    let data = &RUNS_COMPRESSED;
    let mut pos = 0usize;
    let mut cp = 0u32;
    while pos < data.len() {
        let tag = data[pos];
        pos += 1;
        if tag >= 0xC0 {
            let pairs = usize::from(tag & 0x3F);
            for _ in 0..pairs {
                cp += 1;
                out.push(cp);
                cp += 1;
                out.push(cp | (1u32 << 21) | (1u32 << 26));
            }
        } else if tag < 0x60 {
            let delta = u32::from((tag >> 5) + 1);
            let cat = u32::from(tag & 0x1F);
            cp += delta;
            out.push(cp | (cat << 21) | (cat << 26));
        } else {
            let c16 = u32::from(tag & 0x1F);
            let c15 = if tag < 0x80 {
                c16
            } else {
                let b = u32::from(data[pos]);
                pos += 1;
                b
            };
            let mut delta = 0u32;
            let mut shift = 0u32;
            loop {
                let b = data[pos];
                pos += 1;
                delta |= u32::from(b & 0x7F) << shift;
                if (b & 0x80) == 0 {
                    break;
                }
                shift += 7;
            }
            cp += delta;
            out.push(cp | (c16 << 21) | (c15 << 26));
        }
    }
    out.into_boxed_slice()
}

fn runs() -> &'static [u32] {
    static RUNS: OnceLock<Box<[u32]>> = OnceLock::new();
    RUNS.get_or_init(decode_runs)
}

/// A Unicode general category, in the order of the Haskell type
/// `GeneralCategory` of `Data.Char`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GeneralCategory {
    /// Lu: an uppercase letter.
    UppercaseLetter,
    /// Ll: a lowercase letter.
    LowercaseLetter,
    /// Lt: a titlecase letter, for example U+01C5.
    TitlecaseLetter,
    /// Lm: a modifier letter.
    ModifierLetter,
    /// Lo: another letter, for example a CJK ideograph.
    OtherLetter,
    /// Mn: a nonspacing mark.
    NonSpacingMark,
    /// Mc: a spacing combining mark.
    SpacingCombiningMark,
    /// Me: an enclosing mark.
    EnclosingMark,
    /// Nd: a decimal digit.
    DecimalNumber,
    /// Nl: a letter number, for example a Roman numeral.
    LetterNumber,
    /// No: another number, for example a superscript digit.
    OtherNumber,
    /// Pc: connector punctuation, for example `_`.
    ConnectorPunctuation,
    /// Pd: dash punctuation.
    DashPunctuation,
    /// Ps: opening punctuation.
    OpenPunctuation,
    /// Pe: closing punctuation.
    ClosePunctuation,
    /// Pi: an initial quotation mark.
    InitialQuote,
    /// Pf: a final quotation mark.
    FinalQuote,
    /// Po: other punctuation.
    OtherPunctuation,
    /// Sm: a mathematical symbol.
    MathSymbol,
    /// Sc: a currency symbol.
    CurrencySymbol,
    /// Sk: a modifier symbol.
    ModifierSymbol,
    /// So: another symbol.
    OtherSymbol,
    /// Zs: a space separator.
    Space,
    /// Zl: the line separator U+2028.
    LineSeparator,
    /// Zp: the paragraph separator U+2029.
    ParagraphSeparator,
    /// Cc: a control character.
    Control,
    /// Cf: a format character.
    Format,
    /// Cs: a surrogate code point.
    Surrogate,
    /// Co: a private-use character.
    PrivateUse,
    /// Cn: a code point without a character.
    NotAssigned,
}

/// The categories in the order of their numbers in the table.
const ALL: [GeneralCategory; 30] = {
    use GeneralCategory::*;
    [
        UppercaseLetter,
        LowercaseLetter,
        TitlecaseLetter,
        ModifierLetter,
        OtherLetter,
        NonSpacingMark,
        SpacingCombiningMark,
        EnclosingMark,
        DecimalNumber,
        LetterNumber,
        OtherNumber,
        ConnectorPunctuation,
        DashPunctuation,
        OpenPunctuation,
        ClosePunctuation,
        InitialQuote,
        FinalQuote,
        OtherPunctuation,
        MathSymbol,
        CurrencySymbol,
        ModifierSymbol,
        OtherSymbol,
        Space,
        LineSeparator,
        ParagraphSeparator,
        Control,
        Format,
        Surrogate,
        PrivateUse,
        NotAssigned,
    ]
};

/// The two-letter abbreviations, in the order of [`ALL`].
const ABBREVIATIONS: [&str; 30] = [
    "Lu", "Ll", "Lt", "Lm", "Lo", "Mn", "Mc", "Me", "Nd", "Nl", "No", "Pc", "Pd", "Ps", "Pe", "Pi",
    "Pf", "Po", "Sm", "Sc", "Sk", "So", "Zs", "Zl", "Zp", "Cc", "Cf", "Cs", "Co", "Cn",
];

impl GeneralCategory {
    /// Returns the two-letter abbreviation of the category, for example
    /// `Lu`.
    pub fn abbreviation(self) -> &'static str {
        ABBREVIATIONS
            .get(self as usize)
            .copied()
            .unwrap_or_default()
    }

    /// Returns the category of a two-letter abbreviation, for example `Lu`.
    pub fn from_abbreviation(abbreviation: &str) -> Option<Self> {
        let index = ABBREVIATIONS.iter().position(|&a| a == abbreviation)?;
        ALL.get(index).copied()
    }

    /// Returns `true` for a letter: Lu, Ll, Lt, Lm or Lo. This is Haskell
    /// `isAlpha` and `isLetter`.
    pub fn is_letter(self) -> bool {
        self <= GeneralCategory::OtherLetter
    }

    /// Returns `true` for a cased letter: Lu, Ll or Lt.
    pub fn is_cased_letter(self) -> bool {
        self <= GeneralCategory::TitlecaseLetter
    }

    /// Returns `true` for a mark: Mn, Mc or Me. This is Haskell `isMark`.
    pub fn is_mark(self) -> bool {
        (GeneralCategory::NonSpacingMark..=GeneralCategory::EnclosingMark).contains(&self)
    }

    /// Returns `true` for a number: Nd, Nl or No. This is Haskell
    /// `isNumber`.
    pub fn is_number(self) -> bool {
        (GeneralCategory::DecimalNumber..=GeneralCategory::OtherNumber).contains(&self)
    }

    /// Returns `true` for a letter or a number. This is Haskell
    /// `isAlphaNum`.
    pub fn is_alphanumeric(self) -> bool {
        self.is_letter() || self.is_number()
    }

    /// Returns `true` for punctuation: Pc, Pd, Ps, Pe, Pi, Pf or Po. This
    /// is Haskell `isPunctuation`.
    pub fn is_punctuation(self) -> bool {
        (GeneralCategory::ConnectorPunctuation..=GeneralCategory::OtherPunctuation).contains(&self)
    }

    /// Returns `true` for a symbol: Sm, Sc, Sk or So. This is Haskell
    /// `isSymbol`.
    pub fn is_symbol(self) -> bool {
        (GeneralCategory::MathSymbol..=GeneralCategory::OtherSymbol).contains(&self)
    }

    /// Returns `true` for a separator: Zs, Zl or Zp. This is Haskell
    /// `isSeparator`.
    pub fn is_separator(self) -> bool {
        (GeneralCategory::Space..=GeneralCategory::ParagraphSeparator).contains(&self)
    }

    /// Returns `true` for an other category: Cc, Cf, Cs, Co or Cn.
    pub fn is_other(self) -> bool {
        self >= GeneralCategory::Control
    }

    /// Returns `true` for Ll. This is Haskell `isLower`.
    pub fn is_lowercase(self) -> bool {
        self == GeneralCategory::LowercaseLetter
    }

    /// Returns `true` for Lu or Lt. This is Haskell `isUpper`.
    pub fn is_uppercase(self) -> bool {
        matches!(
            self,
            GeneralCategory::UppercaseLetter | GeneralCategory::TitlecaseLetter
        )
    }

    /// Returns `true` for a category that Haskell `isPrint` accepts: each
    /// category except Zl, Zp and the other categories (C).
    pub fn is_printable(self) -> bool {
        !matches!(
            self,
            GeneralCategory::LineSeparator | GeneralCategory::ParagraphSeparator
        ) && !self.is_other()
    }
}

/// Returns the row of the run that holds `c`.
fn run(c: char) -> u32 {
    let code = u32::from(c);
    let table = runs();
    let index = table.partition_point(|&row| row & 0x1F_FFFF <= code);
    index
        .checked_sub(1)
        .and_then(|index| table.get(index))
        .copied()
        .unwrap_or(0x7FE0_0000)
}

fn category(number: u32) -> GeneralCategory {
    ALL.get(number as usize)
        .copied()
        .unwrap_or(GeneralCategory::NotAssigned)
}

/// Returns the general category of `c` in Unicode 16.0.0.
pub fn general_category(c: char) -> GeneralCategory {
    if c.is_ascii() {
        return category(u32::from(ASCII_CATS[c as usize]));
    }
    category((run(c) >> 21) & 0x1F)
}

/// Returns the general category of `c` in Unicode 15.1.0, the version of
/// the tables of GHC that <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> uses.
pub fn general_category_15_1(c: char) -> GeneralCategory {
    if c.is_ascii() {
        return category(u32::from(ASCII_CATS[c as usize]));
    }
    category((run(c) >> 26) & 0x1F)
}

/// Returns `true` when `c` is a letter (L) in Unicode 16.0.0.
pub fn is_letter(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphabetic();
    }
    general_category(c).is_letter()
}

/// Returns `true` when `c` is a number (N) in Unicode 16.0.0.
pub fn is_number(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_digit();
    }
    general_category(c).is_number()
}

/// Returns `true` when `c` is a letter or a number in Unicode 16.0.0.
pub fn is_alphanumeric(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    general_category(c).is_alphanumeric()
}

/// Returns `true` when `c` is a lowercase letter (Ll) in Unicode 16.0.0.
pub fn is_lowercase(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_lowercase();
    }
    general_category(c).is_lowercase()
}

/// Returns `true` when `c` is an uppercase or a titlecase letter (Lu, Lt)
/// in Unicode 16.0.0.
pub fn is_uppercase(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_uppercase();
    }
    general_category(c).is_uppercase()
}

/// Returns `true` when `c` is a mark (M) in Unicode 16.0.0.
pub fn is_mark(c: char) -> bool {
    general_category(c).is_mark()
}

/// Returns `true` when `c` is punctuation (P) in Unicode 16.0.0.
pub fn is_punctuation(c: char) -> bool {
    general_category(c).is_punctuation()
}

/// Returns `true` when `c` is a symbol (S) in Unicode 16.0.0.
pub fn is_symbol(c: char) -> bool {
    general_category(c).is_symbol()
}

/// Returns `true` when `c` is a separator (Z) in Unicode 16.0.0.
pub fn is_separator(c: char) -> bool {
    general_category(c).is_separator()
}

#[cfg(test)]
mod tests {
    use super::GeneralCategory::*;
    use super::*;

    #[test]
    fn the_table_is_sorted_and_starts_at_zero() {
        let table = runs();
        assert_eq!(table.len(), RUN_COUNT);
        assert_eq!(table.first().map(|row| row & 0x1F_FFFF), Some(0));
        assert!(
            table
                .windows(2)
                .all(|pair| pair[0] & 0x1F_FFFF < pair[1] & 0x1F_FFFF)
        );
        assert!(
            table
                .iter()
                .all(|row| (row >> 21) & 0x1F < 30 && (row >> 26) & 0x1F < 30)
        );
    }

    #[test]
    fn categories_of_known_characters() {
        for (c, expected) in [
            ('\0', Control),
            (' ', Space),
            ('A', UppercaseLetter),
            ('z', LowercaseLetter),
            ('\u{1C5}', TitlecaseLetter),
            ('\u{2B0}', ModifierLetter),
            ('中', OtherLetter),
            ('\u{301}', NonSpacingMark),
            ('\u{903}', SpacingCombiningMark),
            ('\u{20DD}', EnclosingMark),
            ('7', DecimalNumber),
            ('Ⅻ', LetterNumber),
            ('²', OtherNumber),
            ('_', ConnectorPunctuation),
            ('-', DashPunctuation),
            ('(', OpenPunctuation),
            (')', ClosePunctuation),
            ('«', InitialQuote),
            ('»', FinalQuote),
            ('!', OtherPunctuation),
            ('+', MathSymbol),
            ('$', CurrencySymbol),
            ('^', ModifierSymbol),
            ('©', OtherSymbol),
            ('\u{2028}', LineSeparator),
            ('\u{2029}', ParagraphSeparator),
            ('\u{AD}', Format),
            ('\u{E000}', PrivateUse),
            ('\u{10FFFD}', PrivateUse),
            ('\u{378}', NotAssigned),
            ('\u{10FFFF}', NotAssigned),
            ('\u{20000}', OtherLetter),
        ] {
            assert_eq!(general_category(c), expected, "{c:?}");
            assert_eq!(general_category_15_1(c), expected, "{c:?}");
            assert_eq!(
                GeneralCategory::from_abbreviation(expected.abbreviation()),
                Some(expected)
            );
        }
    }

    #[test]
    fn unicode_16_additions_are_unassigned_in_15_1() {
        // U+1C89 CYRILLIC CAPITAL LETTER TJE, a Garay letter and a
        // Symbols for Legacy Computing Supplement character are new in 16.0.
        for c in ['\u{1C89}', '\u{10D4A}', '\u{1CC00}'] {
            assert_ne!(general_category(c), NotAssigned, "{c:?}");
            assert_eq!(general_category_15_1(c), NotAssigned, "{c:?}");
        }
    }

    #[test]
    fn predicates_agree_with_the_table_for_ascii() {
        for byte in 0u8..128 {
            let c = char::from(byte);
            let category = general_category(c);
            assert_eq!(is_letter(c), category.is_letter(), "{c:?}");
            assert_eq!(is_number(c), category.is_number(), "{c:?}");
            assert_eq!(is_alphanumeric(c), category.is_alphanumeric(), "{c:?}");
            assert_eq!(is_lowercase(c), category.is_lowercase(), "{c:?}");
            assert_eq!(is_uppercase(c), category.is_uppercase(), "{c:?}");
        }
        assert!(is_punctuation('.') && is_symbol('=') && is_separator('\u{3000}'));
        assert!(Space.is_printable() && !Control.is_printable() && !LineSeparator.is_printable());
    }
}
