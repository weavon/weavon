//! Identifiers and names that must be unique or have a form that Word accepts.

use crate::model::{Block, Inline, SceneDoc, for_each_block, for_each_inline};
use crate::units::ParaId;

/// Gives each paragraph of the file its own `w14:paraId`.
#[derive(Debug, Default)]
pub(super) struct ParaIds {
    /// The identifiers that the scene has. No other paragraph gets one of them.
    reserved: Vec<ParaId>,
    used: Vec<ParaId>,
    count: u32,
}

impl ParaIds {
    pub(super) fn new(scene: &SceneDoc) -> Self {
        let mut ids = Self::default();
        let mut reserve = |block: &Block| {
            if let Block::Paragraph(paragraph) = block
                && let Some(id) = paragraph.id
                && let Err(pos) = ids.reserved.binary_search(&id)
            {
                ids.reserved.insert(pos, id);
            }
        };
        for story in scene.stories() {
            for_each_block(story, &mut reserve);
        }
        ids
    }

    /// The identifier of the scene when no paragraph has it yet, or a new one.
    pub(super) fn take(&mut self, own: Option<ParaId>) -> ParaId {
        if let Some(id) = own
            && let Err(pos) = self.used.binary_search(&id)
        {
            self.used.insert(pos, id);
            return id;
        }
        loop {
            self.count = self.count.wrapping_add(1);
            let id = ParaId::new(self.count.wrapping_mul(0x2545_F491) & ParaId::MAX);
            if let Some(id) = id
                && self.reserved.binary_search(&id).is_err()
            {
                return id;
            }
        }
    }
}

/// The FNV-1a hash of a text.
pub(super) fn hash(text: &str) -> u64 {
    text.bytes().fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// The largest number of characters of a bookmark name in Word.
const MAX_BOOKMARK: usize = 40;

/// Allocate names before emission so a link can precede its bookmark.
pub(super) fn bookmarks(scene: &SceneDoc) -> Vec<(&str, String)> {
    let mut names: Vec<(&str, String)> = Vec::new();
    let mut used: Vec<String> = Vec::new();
    let mut referenced: Vec<usize> = Vec::new();
    for section in &scene.sections {
        for_each_inline(&section.blocks, &mut |inline| {
            if let Inline::Note(index) = inline
                && let Err(pos) = referenced.binary_search(&(*index as usize))
            {
                referenced.insert(pos, *index as usize);
            }
        });
    }
    let notes = referenced
        .into_iter()
        .filter_map(|index| scene.notes.get(index).map(|note| &note.blocks));
    let comments = scene.comments.iter().map(|comment| &comment.blocks);
    for story in scene.section_stories().chain(notes).chain(comments) {
        for_each_inline(story, &mut |inline| {
            let Inline::Bookmark { name, .. } = inline else {
                return;
            };
            if names.iter().any(|(known, _)| *known == name.as_str()) {
                return;
            }
            let allowed = |c: char| c.is_alphanumeric() || c == '_';
            let starts = |c: char| c.is_alphabetic() || c == '_';
            let lower = name.to_lowercase();
            let chosen = if name.encode_utf16().count() <= MAX_BOOKMARK
                && name.chars().all(allowed)
                && name.starts_with(starts)
                && !used.contains(&lower)
            {
                used.push(lower);
                name.clone()
            } else {
                let mut candidate = hash(name);
                loop {
                    let id = format!("b_{candidate:016x}");
                    if !used.contains(&id) {
                        used.push(id.clone());
                        break id;
                    }
                    candidate = candidate.wrapping_add(1);
                }
            };
            names.push((name.as_str(), chosen));
        });
    }
    names
}

/// An address with only the characters that a URI has. Word reports a file with
/// other characters as damaged.
pub(super) fn uri(address: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(address.len());
    let bytes = address.trim().as_bytes();
    for (at, &byte) in bytes.iter().enumerate() {
        let hex = |offset: usize| bytes.get(at + offset).is_some_and(u8::is_ascii_hexdigit);
        let keep = byte.is_ascii_alphanumeric()
            || b"-._~:/?#[]@!$&'()*+,;=".contains(&byte)
            || (byte == b'%' && hex(1) && hex(2));
        if keep {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[(byte >> 4) as usize]));
            out.push(char::from(HEX[(byte & 0xF) as usize]));
        }
    }
    out
}

/// Whether a text has the form `2026-12-25T10:00:00Z` of `xsd:dateTime`, with an
/// optional fraction and zone.
pub(super) fn is_date_time(text: &str) -> bool {
    const FORM: &[u8] = b"0000-00-00T00:00:00";
    let Some((head, tail)) = text.split_at_checked(FORM.len()) else {
        return false;
    };
    let digit = |form: u8, byte: u8| match form {
        b'0' => byte.is_ascii_digit(),
        _ => byte == form,
    };
    let number = |range| {
        head.get(range)
            .and_then(|text: &str| text.parse::<u8>().ok())
    };
    let within = |range, limits: std::ops::RangeInclusive<u8>| {
        number(range).is_some_and(|value| limits.contains(&value))
    };
    let zone = tail.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let fraction = tail.strip_suffix(zone).unwrap_or_default();
    let zone_is_known = match zone.as_bytes() {
        b"" | b"Z" => true,
        [b'+' | b'-', h1, h2, b':', m1, m2] => {
            [h1, h2, m1, m2].iter().all(|byte| byte.is_ascii_digit())
                && *m1 <= b'5'
                && zone.get(1..).is_some_and(|time| time <= "14:00")
        }
        _ => false,
    };
    let fraction_is_known = fraction.is_empty()
        || fraction
            .strip_prefix('.')
            .is_some_and(|digits| !digits.is_empty() && !digits.contains('.'));
    let Some(year) = head
        .get(..4)
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|&y| y > 0)
    else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match number(5..7) {
        Some(2) => 28 + u8::from(leap),
        Some(4 | 6 | 9 | 11) => 30,
        _ => 31,
    };
    FORM.iter()
        .zip(head.bytes())
        .all(|(form, byte)| digit(*form, byte))
        && within(5..7, 1..=12)
        && within(8..10, 1..=days)
        && within(11..13, 0..=23)
        && within(14..16, 0..=59)
        && within(17..19, 0..=59)
        && fraction_is_known
        && zone_is_known
}
