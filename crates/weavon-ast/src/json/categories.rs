//! The character classes of the key test of `aeson`, from the Unicode 15.1
//! general categories of [`crate::ucd`]: <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> uses the Unicode 15.1
//! tables of GHC.

use crate::ucd::general_category_15_1;

/// Haskell `isAlpha` of GHC: a letter (L) in Unicode 15.1.
pub(super) fn is_letter(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphabetic();
    }
    general_category_15_1(c).is_letter()
}

/// A number (N) in Unicode 15.1.
pub(super) fn is_number(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_digit();
    }
    general_category_15_1(c).is_number()
}
