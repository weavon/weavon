mod classes;

use std::sync::OnceLock;

use unicode_bidi::data_source::BidiMatchedOpeningBracket;
use unicode_bidi::{BidiClass, BidiDataSource};

use crate::runs::Bits;

include!(concat!(env!("OUT_DIR"), "/bidi.rs"));

/// Returns the brackets with their opening bracket, sorted. The stream has
/// their count, and then for each bracket its distance from the last bracket,
/// the signed distance of its opening bracket, and 1 for an opening bracket.
fn brackets() -> &'static [(u16, u16, bool)] {
    static BRACKETS: OnceLock<Vec<(u16, u16, bool)>> = OnceLock::new();
    BRACKETS.get_or_init(|| {
        let mut bits = Bits::new(PACKED_BRACKETS);
        let mut bracket = 0;
        (0..bits.number(0))
            .map(|_| {
                bracket += bits.number(0).cast_signed();
                let opening = bracket + bits.signed(0);
                (bracket as u16, opening as u16, bits.number(0) == 1)
            })
            .collect()
    })
}

pub(crate) struct Data;

impl BidiDataSource for Data {
    fn bidi_class(&self, c: char) -> BidiClass {
        let number = CLASSES.runs().number(u32::from(c));
        classes::BY_NUMBER
            .get(number)
            .copied()
            .unwrap_or(BidiClass::L)
    }

    fn bidi_matched_opening_bracket(&self, c: char) -> Option<BidiMatchedOpeningBracket> {
        let c = u16::try_from(u32::from(c)).ok()?;
        let brackets = brackets();
        let found = brackets.binary_search_by_key(&c, |&(bracket, ..)| bracket);
        let &(_, opening, is_open) = brackets.get(found.ok()?)?;
        Some(BidiMatchedOpeningBracket {
            opening: char::from_u32(u32::from(opening))?,
            is_open,
        })
    }
}

#[cfg(test)]
mod tests {
    use unicode_bidi::{BidiDataSource, HardcodedBidiData};

    use super::Data;

    #[test]
    fn each_character_has_the_class_and_the_bracket_of_unicode_bidi() {
        for c in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
            let code = u32::from(c);
            assert_eq!(
                Data.bidi_class(c),
                HardcodedBidiData.bidi_class(c),
                "U+{code:04X}"
            );
            let ours = Data.bidi_matched_opening_bracket(c);
            let theirs = HardcodedBidiData.bidi_matched_opening_bracket(c);
            assert_eq!(
                ours.map(|b| (b.opening, b.is_open)),
                theirs.map(|b| (b.opening, b.is_open)),
                "U+{code:04X}"
            );
        }
    }
}
