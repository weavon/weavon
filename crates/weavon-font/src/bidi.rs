mod classes;

use unicode_bidi::data_source::BidiMatchedOpeningBracket;
use unicode_bidi::{BidiClass, BidiDataSource};

include!(concat!(env!("OUT_DIR"), "/bidi.rs"));

pub(crate) struct Data;

impl BidiDataSource for Data {
    fn bidi_class(&self, c: char) -> BidiClass {
        CLASSES
            .number(u32::from(c))
            .and_then(|number| classes::BY_NUMBER.get(number).copied())
            .unwrap_or(BidiClass::L)
    }

    fn bidi_matched_opening_bracket(&self, c: char) -> Option<BidiMatchedOpeningBracket> {
        let c = u16::try_from(u32::from(c)).ok()?;
        let pair = BRACKETS
            .binary_search_by_key(&c, |&(bracket, ..)| bracket)
            .ok()?;
        let &(_, opening, is_open) = BRACKETS.get(pair)?;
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
