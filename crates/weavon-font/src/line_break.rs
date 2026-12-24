//! The Unicode Line Breaking Algorithm (UAX #14).

use std::sync::OnceLock;

use crate::text::BreakOpportunity;

include!(concat!(env!("OUT_DIR"), "/line_break.rs"));

/// The next state and the break for each class and each state.
fn steps() -> &'static [u8] {
    static STEPS: OnceLock<Vec<u8>> = OnceLock::new();
    STEPS.get_or_init(|| {
        let mut steps = Vec::new();
        crate::runs::each_run(PACKED_STEPS, |length, step| {
            steps.resize(steps.len() + length as usize, step);
        });
        steps
    })
}

pub(crate) fn line_breaks(text: &str) -> impl Iterator<Item = BreakOpportunity> + '_ {
    let (classes, steps) = (CLASSES.runs(), steps());
    let mut state = 0;
    text.char_indices()
        .filter_map(move |(offset, c)| {
            let step = steps.get(classes.number(u32::from(c)) * STATES + state)?;
            state = usize::from(step & ((1 << STATE_BITS) - 1));
            let kind = step >> STATE_BITS;
            (kind != 0).then_some(BreakOpportunity {
                offset,
                mandatory: kind == MANDATORY,
            })
        })
        .chain((!text.is_empty()).then_some(BreakOpportunity {
            offset: text.len(),
            mandatory: true,
        }))
}

#[cfg(test)]
mod tests {
    use unicode_linebreak::{BreakOpportunity as Kind, break_property, linebreaks};

    use super::{BreakOpportunity, line_breaks};

    fn assert_same_breaks(text: &str) {
        let theirs = linebreaks(text).map(|(offset, kind)| BreakOpportunity {
            offset,
            mandatory: kind == Kind::Mandatory,
        });
        assert!(line_breaks(text).eq(theirs), "{text:?}");
    }

    fn one_character_of_each_class() -> Vec<char> {
        let mut seen = [false; 256];
        (0..=u32::from(char::MAX))
            .filter_map(char::from_u32)
            .filter(|&c| !std::mem::replace(&mut seen[break_property(u32::from(c)) as usize], true))
            .collect()
    }

    #[test]
    fn each_character_breaks_as_its_class_in_unicode_linebreak() {
        let samples = one_character_of_each_class();
        let sample_of = |c| {
            let class = break_property(u32::from(c));
            samples
                .iter()
                .find(|&&s| break_property(u32::from(s)) == class)
        };
        for c in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
            assert_eq!(
                Some(super::CLASSES.runs().number(u32::from(c))),
                sample_of(c).map(|&s| super::CLASSES.runs().number(u32::from(s))),
                "U+{:04X}",
                u32::from(c)
            );
        }
    }

    #[test]
    fn each_sequence_of_three_classes_breaks_as_in_unicode_linebreak() {
        let samples = one_character_of_each_class();
        assert_same_breaks("");
        for &a in &samples {
            assert_same_breaks(&String::from(a));
            for &b in &samples {
                assert_same_breaks(&String::from_iter([a, b]));
                for &c in &samples {
                    assert_same_breaks(&String::from_iter([a, b, c]));
                }
            }
        }
    }

    #[test]
    fn long_mixed_sequences_break_as_in_unicode_linebreak() {
        let samples = one_character_of_each_class();
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        for _ in 0..20_000 {
            let text: String = (0..24)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    samples[(seed % samples.len() as u64) as usize]
                })
                .collect();
            assert_same_breaks(&text);
        }
    }
}
