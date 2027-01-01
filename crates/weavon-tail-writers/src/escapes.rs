const SLOTS: usize = 64;

pub(crate) struct Escapes {
    char_and_form_lines: &'static str,
    first_bytes: [u64; 4],
    /// One more than the start of each line, or zero for a free slot.
    lines_by_last_byte: [u8; SLOTS],
}

impl Escapes {
    pub(crate) const fn new(char_and_form_lines: &'static str) -> Self {
        let bytes = char_and_form_lines.as_bytes();
        assert!(bytes.len() < 255);
        let (mut first_bytes, mut lines) = ([0; 4], [0; SLOTS]);
        let (mut start, mut count) = (0, 0);
        while start < bytes.len() {
            let first = bytes[start];
            first_bytes[(first >> 6) as usize] |= bit(first);
            let form = start + char_len(first);
            let mut end = form;
            while end < bytes.len() && bytes[end] != b'\n' {
                end += 1;
            }
            let mut slot = bytes[form - 1] as usize % SLOTS;
            while lines[slot] != 0 {
                slot = (slot + 1) % SLOTS;
            }
            lines[slot] = start as u8 + 1;
            count += 1;
            assert!(count < SLOTS);
            start = end + 1;
        }
        Self {
            char_and_form_lines,
            first_bytes,
            lines_by_last_byte: lines,
        }
    }

    fn form(&self, character: &[u8]) -> Option<&'static str> {
        let mut slot = usize::from(*character.last()?) % SLOTS;
        loop {
            let start = usize::from(self.lines_by_last_byte[slot]).checked_sub(1)?;
            let line = self.char_and_form_lines.get(start..)?;
            if line.as_bytes().starts_with(character) {
                return line.get(character.len()..)?.split('\n').next();
            }
            slot = (slot + 1) % SLOTS;
        }
    }

    #[inline]
    fn find(
        &self,
        text: &str,
        from: usize,
        start_limit: usize,
    ) -> Option<(usize, usize, &'static str)> {
        let bytes = text.as_bytes();
        let mut at = from;
        while at < start_limit
            && let Some(&first) = bytes.get(at)
        {
            if self.first_bytes[usize::from(first >> 6)] & bit(first) == 0 {
                at += 1;
                continue;
            }
            let next = at + char_len(first);
            if let Some(form) = self.form(bytes.get(at..next)?) {
                return Some((at, next, form));
            }
            at = next;
        }
        None
    }

    pub(crate) fn apply(&self, text: &str) -> String {
        self.apply_within(text, usize::MAX).unwrap_or_default()
    }

    pub(crate) fn apply_within(&self, text: &str, limit: usize) -> Option<String> {
        if self.find(text, 0, limit.saturating_add(1)).is_none() {
            return (text.len() <= limit).then(|| text.to_owned());
        }
        let mut out = String::with_capacity(self.applied_len_within(text, limit)?);
        let mut from = 0;
        while let Some((at, next, form)) = self.find(text, from, usize::MAX) {
            if from < at {
                out.push_str(text.get(from..at).unwrap_or_default());
            }
            out.push_str(form);
            from = next;
        }
        out.push_str(text.get(from..).unwrap_or_default());
        Some(out)
    }

    fn applied_len_within(&self, text: &str, limit: usize) -> Option<usize> {
        let (mut left, mut from) = (limit, 0);
        while let Some((at, next, form)) =
            self.find(text, from, from.saturating_add(left).saturating_add(1))
        {
            left = left.checked_sub(at - from + form.len())?;
            from = next;
        }
        Some(limit - left.checked_sub(text.len() - from)?)
    }
}

const fn char_len(first: u8) -> usize {
    match first {
        0..=0x7f => 1,
        0x80..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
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
        let len = expected.len();
        let applied = SAMPLE.apply(text);
        assert_eq!((applied.as_str(), applied.capacity()), (expected, len));
        assert_eq!(SAMPLE.applied_len_within(text, usize::MAX), Some(len));
        assert_eq!(SAMPLE.applied_len_within(text, len), Some(len));
        for limit in [len, usize::MAX] {
            let applied = SAMPLE.apply_within(text, limit);
            let applied = applied
                .as_ref()
                .map(|text| (text.as_str(), text.capacity()));
            assert_eq!(applied, Some((expected, len)), "{limit}");
        }
        for limit in 0..len {
            assert_eq!(SAMPLE.applied_len_within(text, limit), None, "{limit}");
            assert_eq!(SAMPLE.apply_within(text, limit), None, "{limit}");
        }
    }

    #[test]
    fn listed_characters_change_and_the_others_stay() {
        check("", "");
        check("plain text\n", "plain text\n");
        check("{it’s…}", "\\{it's\\ldots{}}");
        check("\u{1}a\u{ffff}\u{1}", "a");
        check(&"’".repeat(100), &"'".repeat(100));
    }

    #[test]
    fn a_character_with_the_first_or_last_byte_of_a_listed_one_stays() {
        check("“ ” • ≙ ﾙ é \u{fffe} 😀", "“ ” • ≙ ﾙ é \u{fffe} 😀");
        check("•’•", "•'•");
    }
}
