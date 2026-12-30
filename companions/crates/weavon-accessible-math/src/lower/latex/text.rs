use super::{MAX_DEPTH, MathNode, Parser, Problem, SourceError, Stop, Token, fail};
use crate::symbols;

fn text_accent(name: &str) -> Option<char> {
    Some(match name {
        "`" => '\u{300}',
        "'" => '\u{301}',
        "^" => '\u{302}',
        "~" => '\u{303}',
        "=" => '\u{304}',
        "u" => '\u{306}',
        "." => '\u{307}',
        "\"" => '\u{308}',
        "r" => '\u{30a}',
        "H" => '\u{30b}',
        "v" => '\u{30c}',
        "d" => '\u{323}',
        "c" => '\u{327}',
        "k" => '\u{328}',
        _ => return None,
    })
}

fn text_symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        " " | "\n" | "," | ":" | ";" | "space" | "quad" | "qquad" | "enspace" | "thinspace" => " ",
        "!" | "/" | "-" => "",
        "ss" => "ß",
        "ae" => "æ",
        "AE" => "Æ",
        "oe" => "œ",
        "OE" => "Œ",
        "aa" => "å",
        "AA" => "Å",
        "o" => "ø",
        "O" => "Ø",
        "l" => "ł",
        "L" => "Ł",
        "i" => "ı",
        "textendash" => "–",
        "textemdash" => "—",
        "textquoteright" => "’",
        "textquoteleft" => "‘",
        "textbackslash" => "\\",
        _ => return None,
    })
}

fn is_text_font(name: &str) -> bool {
    matches!(
        name,
        "text"
            | "textrm"
            | "textnormal"
            | "textup"
            | "textmd"
            | "textbf"
            | "textit"
            | "textsl"
            | "textsc"
            | "textsf"
            | "texttt"
            | "emph"
            | "mbox"
            | "hbox"
            | "rm"
            | "it"
            | "bf"
            | "sf"
            | "tt"
            | "sc"
            | "em"
            | "normalfont"
            | "rmfamily"
            | "bfseries"
            | "itshape"
            | "small"
            | "footnotesize"
            | "scriptsize"
            | "tiny"
            | "normalsize"
    )
}

impl Parser<'_> {
    pub(super) fn text(&mut self) -> Result<Vec<MathNode>, SourceError> {
        self.require(Token::Open, "`{`")?;
        let mut nodes = Vec::new();
        let mut text = String::new();
        self.text_group(&mut nodes, &mut text)?;
        push_text(&mut nodes, &mut text);
        Ok(nodes)
    }

    fn text_group(
        &mut self,
        nodes: &mut Vec<MathNode>,
        text: &mut String,
    ) -> Result<(), SourceError> {
        if self.depth >= MAX_DEPTH {
            return fail(self.offset, Problem::TooDeep);
        }
        self.depth += 1;
        loop {
            let start = self.offset;
            let rest = self.rest();
            let Some(ch) = rest.chars().next() else {
                return fail(start, Problem::UnexpectedEnd);
            };
            for (source, replacement) in [
                ("---", "—"),
                ("--", "–"),
                ("``", "“"),
                ("''", "”"),
                ("`", "‘"),
                ("'", "’"),
            ] {
                if rest.starts_with(source) {
                    self.offset += source.len();
                    text.push_str(replacement);
                    break;
                }
            }
            if self.offset > start {
                continue;
            }
            match ch {
                '%' => self.skip_space(),
                '\\' => {
                    let Token::Command(name) = self.next() else {
                        continue;
                    };
                    self.text_command(name, start, text)?;
                }
                _ => {
                    self.offset += ch.len_utf8();
                    match ch {
                        '}' => break,
                        '{' => self.text_group(nodes, text)?,
                        '$' => {
                            push_text(nodes, text);
                            nodes.extend(self.row(Stop::Token)?);
                            self.require(Token::Dollar, "`$`")?;
                        }
                        '~' => text.push(' '),
                        _ => text.push(ch),
                    }
                }
            }
        }
        self.depth -= 1;
        Ok(())
    }

    fn text_command(
        &mut self,
        name: &str,
        start: usize,
        text: &mut String,
    ) -> Result<(), SourceError> {
        let is_word = name.starts_with(|ch: char| ch.is_ascii_alphabetic());
        if is_word {
            let rest = self.rest();
            self.offset += rest.len() - rest.trim_start().len();
        }
        if let Some(accent) = text_accent(name) {
            let has_braces = self.take(Token::Open);
            let letter = match self.next() {
                Token::Char(letter) => letter,
                Token::Command("i") => 'i',
                Token::Command("j") => 'j',
                _ => return fail(start, Problem::Expected("a letter after an accent")),
            };
            text.extend([letter, accent]);
            if has_braces {
                self.require(Token::Close, "`}`")?;
            }
        } else if let Some(symbol) = text_symbol(name) {
            text.push_str(symbol);
        } else if let Some(symbol) = symbols::command(name) {
            text.push(symbol);
        } else if !is_text_font(name) {
            return fail(start, Problem::UnsupportedCommand(format!("\\{name}")));
        }
        Ok(())
    }
}

fn push_text(nodes: &mut Vec<MathNode>, text: &mut String) {
    if !text.is_empty() {
        nodes.push(MathNode::Mtext(std::mem::take(text)));
    }
}
