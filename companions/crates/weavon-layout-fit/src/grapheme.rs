use super::properties::{GCB_TYPES, GRAPHEME, Gcb};

pub(crate) fn property(ranges: &[u32], ch: char) -> u8 {
    let end = ranges.partition_point(|entry| entry >> 8 <= ch as u32);
    ranges[end - 1] as u8
}

pub(crate) fn mark(ch: char) -> bool {
    matches!(
        GCB_TYPES[(property(GRAPHEME, ch) & 15) as usize],
        Gcb::Extend | Gcb::SpacingMark | Gcb::Zwj
    )
}

/// UTF-8 offsets of extended grapheme boundaries, including both ends of the string.
pub fn grapheme_boundaries(text: &str) -> impl Iterator<Item = usize> + '_ {
    use Gcb::*;
    let mut prev = Other;
    let mut regional = false;
    let mut pictograph = false;
    let mut joined = false;
    let mut linked = false;
    text.char_indices()
        .filter_map(move |(i, ch)| {
            let bits = property(GRAPHEME, ch);
            let next = GCB_TYPES[(bits & 15) as usize];
            let extended = bits & 16 != 0;
            let indic = bits >> 5;
            let breaks = match (prev, next) {
                (Cr, Lf) => false,
                (Control | Cr | Lf, _) | (_, Control | Cr | Lf) => true,
                (L, L | V | Lv | Lvt) | (Lv | V, V | T) | (Lvt | T, T) => false,
                (_, Extend | Zwj | SpacingMark) | (Prepend, _) => false,
                (Ri, Ri) if regional => false,
                _ => !(joined && extended || linked && indic == 1),
            };
            regional = next == Ri && !regional;
            joined = pictograph && next == Zwj;
            pictograph = extended || pictograph && next == Extend;
            match indic {
                2 => linked = true,
                3 => {}
                _ => {
                    linked = false;
                }
            }
            prev = next;
            (i == 0 || breaks).then_some(i)
        })
        .chain(core::iter::once(text.len()))
}
