/// The number of slots in the index of a table, a power of two.
const SLOTS: usize = 64;

pub(crate) struct Escapes {
    char_and_form_lines: &'static str,
    first_bytes: [u64; 4],
    /// The end of the search for a character is a slot with 0. Each other slot
    /// holds 1 more than the offset of a line.
    lines: [u8; SLOTS],
}

impl Escapes {
    pub(crate) const fn new(char_and_form_lines: &'static str) -> Self {
        let bytes = char_and_form_lines.as_bytes();
        assert!(bytes.len() < 255);
        let (mut first_bytes, mut lines) = ([0; 4], [0; SLOTS]);
        let (mut at, mut count) = (0, 0);
        while at < bytes.len() {
            if at == 0 || bytes[at - 1] == b'\n' {
                let first = bytes[at];
                first_bytes[(first >> 6) as usize] |= bit(first);
                let size = match first {
                    0..=0x7f => 1,
                    0x80..=0xdf => 2,
                    0xe0..=0xef => 3,
                    _ => 4,
                };
                let mut slot = bytes[at + size - 1] as usize % SLOTS;
                while lines[slot] != 0 {
                    slot = (slot + 1) % SLOTS;
                }
                lines[slot] = at as u8 + 1;
                count += 1;
                assert!(count < SLOTS);
            }
            at += 1;
        }
        Self {
            char_and_form_lines,
            first_bytes,
            lines,
        }
    }

    fn form(&self, character: &str) -> Option<&'static str> {
        let mut slot = usize::from(character.bytes().next_back()?) % SLOTS;
        loop {
            let start = usize::from(self.lines[slot]).checked_sub(1)?;
            let line = self.char_and_form_lines.get(start..)?;
            if let Some(form) = line.strip_prefix(character) {
                return form.split('\n').next();
            }
            slot = (slot + 1) % SLOTS;
        }
    }

    /// Splits `text` around the first listed character that starts before `end`.
    fn split<'a>(&self, text: &'a str, end: usize) -> Option<(&'a str, &'static str, &'a str)> {
        let bytes = text.as_bytes();
        let bytes = bytes.get(..end).unwrap_or(bytes);
        let mut from = 0;
        loop {
            from += bytes
                .get(from..)?
                .iter()
                .position(|&byte| self.first_bytes[usize::from(byte >> 6)] & bit(byte) != 0)?;
            let (plain, marked) = text.split_at_checked(from)?;
            let size = marked.chars().next()?.len_utf8();
            let (character, rest) = marked.split_at_checked(size)?;
            if let Some(form) = self.form(character) {
                return Some((plain, form, rest));
            }
            from += size;
        }
    }

    pub(crate) fn apply(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some((plain, form, next)) = self.split(rest, usize::MAX) {
            out.push_str(plain);
            out.push_str(form);
            rest = next;
        }
        out.push_str(rest);
        out
    }

    /// Returns the length of [`apply`](Self::apply) when it is at most `limit`.
    /// The scan stops where the length passes `limit`.
    pub(crate) fn applied_len_within(&self, text: &str, limit: usize) -> Option<usize> {
        let mut left = limit;
        let mut rest = text;
        while let Some((plain, form, next)) = self.split(rest, left.saturating_add(1)) {
            left = left.checked_sub(plain.len() + form.len())?;
            rest = next;
        }
        Some(limit - left.checked_sub(rest.len())?)
    }
}

const fn bit(byte: u8) -> u64 {
    1 << (byte & 63)
}

#[cfg(test)]
mod tests {
    use super::Escapes;

    static SAMPLE: Escapes = Escapes::new("’'\n{\\{\n\u{1}\n\u{ffff}\n…\\ldots{}");

    fn check(text: &str, expected: &str) {
        assert_eq!(SAMPLE.apply(text), expected);
        let len = expected.len();
        assert_eq!(SAMPLE.applied_len_within(text, usize::MAX), Some(len));
        assert_eq!(SAMPLE.applied_len_within(text, len), Some(len));
        for limit in 0..len {
            assert_eq!(SAMPLE.applied_len_within(text, limit), None, "{limit}");
        }
    }

    #[test]
    fn listed_characters_change_and_the_others_stay() {
        check("", "");
        check("plain text\n", "plain text\n");
        check("{it’s…}", "\\{it's\\ldots{}}");
        check("\u{1}a\u{ffff}\u{1}", "a");
    }

    #[test]
    fn a_character_with_the_first_or_last_byte_of_a_listed_one_stays() {
        check("“ ” • ≙ ﾙ é \u{fffe} 😀", "“ ” • ≙ ﾙ é \u{fffe} 😀");
        check("•’•", "•'•");
    }
}
