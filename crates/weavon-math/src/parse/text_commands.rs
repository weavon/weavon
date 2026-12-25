use weavon_ast::Text;

use super::failure::Parsed;
use super::{Parser, char_text, is_tex_space, quoted};

#[derive(Clone, Copy)]
pub(super) enum TextCommand {
    Symbol(&'static str),
    /// The letters that take the accent. Each word is a letter and then the
    /// letter with its accent.
    Accent(&'static str),
    Char,
}

/// The commands, in the order of the expecting list of the oracle. A row is
/// a name, a tab, and the character that the command gives, or the letters
/// that take its accent. `\char` has no such text. The oracle writes `o` and
/// `O` with the combining cedilla.
const TEXT_COMMANDS: &str = concat!(
    " \t \n",
    "\"\tAÄ EË IÏ OÖ UÜ aä eë iï oö uü yÿ\n",
    "#\t#\n",
    "$\t$\n",
    "%\t%\n",
    "&\t&\n",
    "'\tAÁ CĆ EÉ IÍ LĹ NŃ OÓ RŔ SŚ UÚ YÝ ZŹ aá cć eé ií lĺ nń oó rŕ sś uú yý zź\n",
    ".\tCĊ EĖ GĠ Iİ ZŻ cċ eė gġ zż\n",
    "=\tAĀ EĒ IĪ OŌ UŪ aā eē iī oō uū\n",
    "AA\tÅ\n",
    "AE\tÆ\n",
    "L\tŁ\n",
    "O\tØ\n",
    "OE\tŒ\n",
    "^\tAÂ CĈ EÊ GĜ HĤ IÎ JĴ OÔ SŜ UÛ WŴ YŶ aâ cĉ eê gĝ hĥ iî jĵ oô sŝ uû wŵ yŷ\n",
    "_\t_\n",
    "`\tAÀ EÈ IÌ OÒ UÙ aà eè iì oò uù\n",
    "aa\tå\n",
    "ae\tæ\n",
    "c\tCÇ EȨ HḨ OO\u{327} SŞ TŢ cç eȩ hḩ oo\u{327} sş tţ\n",
    "char\t\n",
    "l\tł\n",
    "ldots\t…\n",
    "o\tø\n",
    "oe\tœ\n",
    "quad\t\u{2000}\n",
    "ss\tß\n",
    "textasciicircum\t^\n",
    "textasciitilde\t~\n",
    "textbackslash\t\\\n",
    "u\tAĂ EĔ GĞ IĬ OŎ UŬ aă eĕ gğ iĭ oŏ uŭ\n",
    "v\tAǍ CČ DĎ EĚ GǦ HȞ IǏ KǨ LĽ NŇ OǑ RŘ SŠ TŤ UǓ ZŽ aǎ cč dď eě gǧ hȟ iǐ jǰ kǩ lľ nň oǒ rř sš tť uǔ zž\n",
    "{\t{\n",
    "}\t}\n",
    "~\tAÃ IĨ NÑ OÕ UŨ aã iĩ nñ oõ uũ\n",
);

fn text_commands() -> impl Iterator<Item = (&'static str, &'static str)> {
    TEXT_COMMANDS
        .split('\n')
        .filter_map(|row| row.split_once('\t'))
}

pub(super) fn text_command(name: &str) -> Option<TextCommand> {
    let (_, text) = text_commands().find(|(known, _)| *known == name)?;
    Some(if text.is_empty() {
        TextCommand::Char
    } else if text.contains(' ') && text != " " {
        TextCommand::Accent(text)
    } else {
        TextCommand::Symbol(text)
    })
}

pub(super) fn longest_word_prefix(word: &str) -> Option<&'static str> {
    text_commands()
        .map(|(name, _)| name)
        .filter(|name| {
            name.starts_with(|c: char| c.is_ascii_alphabetic()) && word.starts_with(name)
        })
        .max_by_key(|name| name.len())
}

pub(super) fn starts_command_name(word: &str) -> bool {
    text_commands().any(|(name, _)| name.len() > word.len() && name.starts_with(word))
}

pub(super) fn push_text_command_tokens(out: &mut String) {
    for (index, (name, _)) in text_commands().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        out.push_str("\"\\\\");
        out.push_str(&name.replace('"', "\\\""));
        out.push('"');
    }
}

pub(super) fn accented(letters: &'static str, base: char) -> Option<&'static str> {
    letters
        .split(' ')
        .find_map(|letter| letter.strip_prefix(base))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Skipped {
    Nothing,
    Space,
    EmptyGroup,
}

impl Parser<'_> {
    pub(super) fn skip_text_command_end(&mut self) -> Skipped {
        let start = self.pos;
        self.skip_plain_space();
        if self.skip_empty_group() {
            Skipped::EmptyGroup
        } else if self.pos == start {
            Skipped::Nothing
        } else {
            Skipped::Space
        }
    }

    /// When the brace does not close right after one character, the oracle
    /// takes the `{` itself as the base.
    pub(super) fn accent_base(&mut self) -> Option<char> {
        if self.peek() == Some('{') {
            let open = self.pos;
            self.pos += 1;
            self.skip_plain_space();
            if let Some(c) = self.peek() {
                self.pos += 1;
                self.skip_plain_space();
                if self.peek() == Some('}') {
                    self.pos += 1;
                    return Some(c);
                }
            }
            self.pos = open;
        }
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    pub(super) fn char_argument(&mut self) -> Parsed<char> {
        let start = self.pos;
        self.skip_plain_space();
        let after_space = self.pos > start;
        let after_group = self.peek() == Some('{');
        if after_group {
            self.pos += 1;
            self.skip_plain_space();
            if self.peek() != Some('}') {
                return self.unexpected_here(r#"white space or "}""#);
            }
            self.pos += 1;
        }
        if self.peek() != Some('`') {
            let expect = match (after_group, after_space) {
                (true, _) => r#""`""#,
                (false, true) => r#"space, "{" or "`""#,
                (false, false) => r#"letter, white space, "{" or "`""#,
            };
            return self.unexpected_here(expect);
        }
        self.pos += 1;
        match self.peek() {
            Some(c) => {
                self.pos += 1;
                Ok(c)
            }
            None => self.fail("unexpected eof"),
        }
    }

    pub(super) fn math_text_command(&mut self, name: &str, command: TextCommand) -> Parsed<Text> {
        Ok(match command {
            TextCommand::Symbol(value) => {
                if name.starts_with(char::is_alphabetic) {
                    self.skip_text_command_end();
                }
                Text::new(value)
            }
            TextCommand::Char => char_text(self.char_argument()?),
            TextCommand::Accent(letters) => {
                self.skip_text_command_end();
                match self.accent_base() {
                    Some(base) => {
                        accented(letters, base).map_or_else(|| char_text(base), Text::new)
                    }
                    None => Text::new(name),
                }
            }
        })
    }

    fn skip_empty_group(&mut self) -> bool {
        if self.peek() != Some('{') {
            return false;
        }
        let mut end = self.pos + 1;
        while self.chars.get(end).is_some_and(|c| is_tex_space(*c)) {
            end += 1;
        }
        if self.chars.get(end) != Some(&'}') {
            return false;
        }
        self.pos = end + 1;
        true
    }

    fn unexpected_here<T>(&self, expect: &str) -> Parsed<T> {
        let found = self.peek().map_or_else(|| "eof".to_string(), quoted);
        self.fail(weavon_ast::join_text!(
            "unexpected ",
            found,
            "\n  expecting ",
            expect
        ))
    }
}
