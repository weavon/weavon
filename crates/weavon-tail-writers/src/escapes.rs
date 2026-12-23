pub(crate) struct Escapes {
    char_and_form_lines: &'static str,
    first_bytes: [u64; 4],
    last_bytes: u64,
}

impl Escapes {
    pub(crate) const fn new(char_and_form_lines: &'static str) -> Self {
        let bytes = char_and_form_lines.as_bytes();
        let (mut first_bytes, mut last_bytes) = ([0; 4], 0);
        let mut at = 0;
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
                last_bytes |= bit(bytes[at + size - 1]);
            }
            at += 1;
        }
        Self {
            char_and_form_lines,
            first_bytes,
            last_bytes,
        }
    }

    fn split<'a>(&self, text: &'a str) -> Option<(&'a str, &'a str, &'a str)> {
        let mut from = 0;
        loop {
            from += text
                .as_bytes()
                .get(from..)?
                .iter()
                .position(|&byte| self.first_bytes[usize::from(byte >> 6)] & bit(byte) != 0)?;
            let (plain, marked) = text.split_at_checked(from)?;
            let size = marked.chars().next()?.len_utf8();
            let (character, rest) = marked.split_at_checked(size)?;
            let last = character.bytes().next_back()?;
            if self.last_bytes & bit(last) != 0
                && let Some(form) = self
                    .char_and_form_lines
                    .split('\n')
                    .find_map(|line| line.strip_prefix(character))
            {
                return Some((plain, form, rest));
            }
            from += size;
        }
    }

    pub(crate) fn apply(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some((plain, form, next)) = self.split(rest) {
            out.push_str(plain);
            out.push_str(form);
            rest = next;
        }
        out.push_str(rest);
        out
    }

    pub(crate) fn applied_len(&self, text: &str) -> usize {
        let mut bytes = 0usize;
        let mut rest = text;
        while let Some((plain, form, next)) = self.split(rest) {
            bytes = bytes.saturating_add(plain.len() + form.len());
            rest = next;
        }
        bytes.saturating_add(rest.len())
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
        assert_eq!(SAMPLE.applied_len(text), expected.len());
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
