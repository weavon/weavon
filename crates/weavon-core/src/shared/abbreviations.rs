//! The default abbreviations of the `smart` extension.
//!
//! With `smart`, the Markdown reader of Pandoc joins a known abbreviation and
//! the next word with a non-breaking space. `tools/abbreviations.py` finds the
//! default set with the oracle only: it tests candidates that it makes
//! mechanically and keeps each candidate that the oracle joins. The set can be
//! incomplete for strings outside that candidate space (`I-SHARED-03`).

use std::sync::OnceLock;

use super::abbreviation_table::unpack;

static ABBREVIATIONS_CACHE: OnceLock<Box<[&'static str]>> = OnceLock::new();

/// Returns the default abbreviations, sorted by bytes.
///
/// Letter case matters: `Mr.` is in the set, `mr.` is not.
///
/// ```
/// use weavon_core::shared::default_abbreviations;
///
/// let set = default_abbreviations();
/// assert!(set.binary_search(&"Mr.").is_ok());
/// assert!(set.binary_search(&"mr.").is_err());
/// ```
pub fn default_abbreviations() -> &'static [&'static str] {
    ABBREVIATIONS_CACHE.get_or_init(|| Box::new(unpack()))
}

#[cfg(test)]
mod tests {
    use super::super::abbreviation_table::{
        ABBREVIATION_COUNT, ABBREVIATIONS_SPANS, ABBREVIATIONS_TEXT,
    };
    use super::super::packed::{assert_valid, fingerprint};
    use super::*;

    #[test]
    fn table_is_sorted_unique_and_matches_pre_pack_fingerprint() {
        assert_valid(ABBREVIATIONS_TEXT, ABBREVIATIONS_SPANS);
        let abbreviations = default_abbreviations();
        assert_eq!(abbreviations.len(), ABBREVIATION_COUNT);
        assert!(abbreviations.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            fingerprint(abbreviations.iter().copied()),
            0xcde9_5797_5692_e3f5
        );
    }
}
