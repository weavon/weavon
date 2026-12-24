//! The errors at a token that cannot be where it is. Pandoc selects the text
//! from the token and from the source lines before it.

use super::block::LIST_ON_KEY_LINE;
use super::properties::NO_ANCHOR_NAME;
use super::{END, Fault, Parser, Result, byte_at, ends_token, first_line, marker, shown};

pub(super) const LESS_INDENTED: &str =
    "unexpected indentation, the line has less indentation than the block scalar above it";

pub(super) fn starts_item(text: &str) -> bool {
    text.starts_with('-') && ends_token(byte_at(text, 1))
}

fn has_key(line: &str) -> bool {
    line.contains(": ") || line.contains(":\t") || line.trim_end().ends_with(':')
}

fn starts_with_key(line: &str) -> bool {
    let end = [": ", ":\t"].iter().filter_map(|c| line.find(c)).min();
    end.and_then(|end| line.get(..end))
        .is_some_and(|key| key.matches(['[', '{']).count() <= key.matches([']', '}']).count())
}

fn is_block_header(word: &str) -> bool {
    word.strip_prefix(['|', '>'])
        .is_some_and(|rest| rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'+' | b'-')))
}

fn ends_plain(text: &str) -> bool {
    let word = text
        .rsplit([' ', '\t', ',', '[', ']', '{', '}'])
        .next()
        .unwrap_or("");
    !(text.ends_with(['"', '\'', ']', '}'])
        || word.starts_with(['&', '!', '*'])
        || matches!(word, "-" | "?"))
}

impl<'a> Parser<'a, '_> {
    fn line_above(&self, col: usize) -> Option<(usize, &'a str)> {
        self.slice(0, self.pos)
            .split('\n')
            .rev()
            .skip(1)
            .find_map(|line| {
                let text = line.trim_start_matches(' ');
                let indent = line.len() - text.len();
                let content = !text.trim_start().is_empty() && !text.starts_with('#');
                (content && indent <= col).then_some((indent, line))
            })
    }

    pub(super) fn opener(&self, col: usize) -> Option<char> {
        let (indent, line) = self.line_above(col)?;
        if indent == col {
            return None;
        }
        line.get(..col)?.trim_end().chars().next_back()
    }

    pub(super) fn starts_line(&self, at: usize) -> bool {
        let before = self.slice(0, at).trim_end_matches(' ');
        before.is_empty() || before.ends_with('\n')
    }

    pub(super) fn lone_on_line(&self, at: usize) -> bool {
        self.starts_line(at) && self.lone_properties(at)
    }

    fn lone_properties(&self, at: usize) -> bool {
        let line = first_line(self.slice(at, self.text.len()));
        let mut words = line
            .split([' ', '\t'])
            .filter(|word| !word.is_empty())
            .take_while(|word| !word.starts_with('#'))
            .peekable();
        words.peek().is_some() && words.all(|word| word.starts_with(['&', '!']))
    }

    pub(super) fn lone_properties_error(&self, at: usize) -> Fault {
        self.error(
            at,
            "an anchor or a tag cannot be on a line of its own here, write it after the key or the '-'",
        )
    }

    pub(super) fn unexpected_line(&self, commented: Option<&str>) -> Fault {
        if self.lone_properties(self.pos) {
            return self.lone_properties_error(self.pos);
        }
        let col = self.column(self.pos);
        let last = commented.and_then(|text| text.rsplit([' ', '\t']).next());
        let below_header = last.is_some_and(is_block_header);
        if below_header && col > 0 {
            return self.error_here(LESS_INDENTED);
        }
        if let Some(error) = self.token_error() {
            return error;
        }
        let item = self.at_dash_item();
        if item
            && self
                .line_above(col)
                .is_some_and(|(indent, _)| indent == col)
        {
            return self.error_here("unexpected list item among mapping entries");
        }
        let starts_node = item || self.line_has_key();
        if !starts_node && !below_header && commented.is_some_and(ends_plain) {
            return self
                .error_here("a comment ends a plain scalar, so this line cannot continue it");
        }
        if col == 0 || self.below_key_text(col) {
            return self.unexpected_here();
        }
        self.error_here("unexpected indentation")
    }

    /// Pandoc names the token after a tab when the collection cannot take it.
    pub(super) fn indent_after_node(&mut self, list: bool) -> Result<usize> {
        let start = self.pos;
        let tabs = match self.indent_here() {
            Ok(n) => return Ok(n),
            Err(error) => error,
        };
        self.skip_spaces();
        let item = self.at_dash_item();
        let error = self.token_error().unwrap_or_else(|| {
            let end = matches!(self.peek(), b',' | b']' | b'}');
            if item != list || (end && !list) {
                self.unexpected_here()
            } else {
                tabs
            }
        });
        self.pos = start;
        Err(error)
    }

    fn below_key_text(&self, col: usize) -> bool {
        self.line_above(col).is_some_and(|(_, line)| {
            let (before, node) = line.split_at_checked(col).unwrap_or((line, ""));
            before.bytes().all(|b| matches!(b, b' ' | b'-'))
                && (before.is_empty() || before.ends_with(' '))
                && !node.starts_with(' ')
                && (node.contains(": ") || node.trim_end().ends_with(':'))
        })
    }

    fn line_has_key(&self) -> bool {
        has_key(self.line())
    }

    pub(super) fn unexpected_entry(&self, lone_key: bool) -> Option<Fault> {
        let c = self.peek();
        let item = self.at_dash_item();
        if !item
            && !matches!(
                c,
                b'*' | b'|' | b'>' | b'@' | b'`' | b'%' | b',' | b']' | b'}'
            )
        {
            return None;
        }
        let col = self.column(self.pos);
        if c == b'*' {
            let lone = matches!(self.peek_second(), END | b'\n');
            return (lone && !self.no_key_expected(col))
                .then(|| self.error(self.pos + 1, "expected ':' after the key"));
        }
        if matches!(c, b'|' | b'>' | b'@' | b'`' | b'%') && self.follows_item(col) {
            return Some(self.error_here("unexpected value among list items"));
        }
        if matches!(c, b'@' | b'`' | b'%') {
            return None;
        }
        let message = match self.opener(col) {
            None if item => "unexpected list item among mapping entries",
            None => return None,
            Some('-') if !lone_key => return Some(self.unexpected_here()),
            Some(_) => "unexpected indentation",
        };
        Some(self.error_here(message))
    }

    fn follows_item(&self, col: usize) -> bool {
        self.line_above(col)
            .is_some_and(|(indent, line)| indent == col && line.get(col..).is_some_and(starts_item))
    }

    /// Returns `true` when Pandoc does not expect a key at `col`, because a
    /// list or an indicator of an explicit entry opens that column.
    pub(super) fn no_key_expected(&self, col: usize) -> bool {
        self.follows_item(col) || matches!(self.opener(col), Some('?' | ':'))
    }

    pub(super) fn unexpected_among_items(&self) -> Fault {
        if self.lone_properties(self.pos) {
            return self.lone_properties_error(self.pos);
        }
        let nested = self.opener(self.column(self.pos)).is_some();
        let message = match self.peek() {
            b'-' if nested => {
                let next = self.rest().chars().nth(1).map(shown).unwrap_or_default();
                return self.error(self.pos + 1, format!("unexpected {next}"));
            }
            b'-' => return self.error(self.pos + 1, "expected a space after '-'"),
            _ if nested => {
                return self
                    .token_error()
                    .unwrap_or_else(|| self.error_here("unexpected indentation"));
            }
            b',' | b'[' | b']' | b'{' | b'}' => return self.unexpected_here(),
            b'?' if !self.plain_indicator() => "unexpected key among list items",
            _ if self.line_has_key() => "unexpected key among list items",
            _ => "unexpected value among list items",
        };
        self.error_here(message)
    }

    /// The message depends on the text of the line before the `:`, as in Pandoc.
    pub(super) fn unexpected_colon(&self) -> Fault {
        let line = self.slice(0, self.pos).rsplit('\n').next().unwrap_or("");
        let word = line.rsplit([' ', '\t']).next().unwrap_or("");
        if word.starts_with('*') && word.ends_with(':') {
            return self.alias_colon_error(self.pos);
        }
        let message = if line.is_empty() || line.ends_with([' ', '\t']) {
            if line.is_empty() || !line.trim_start().is_empty() {
                return self.unexpected_after(None);
            }
            "unexpected indentation"
        } else if marker(line).is_none() && starts_with_key(line) {
            "unexpected ':', quote the value if it contains \": \""
        } else if line.ends_with(['"', '\'']) {
            "unexpected ':', a key must be on a single line"
        } else if marker(line).is_some() {
            "unexpected ':', a mapping cannot start on the line of '---'"
        } else {
            "unexpected ':', this line continues the scalar from the line above, check the indentation and the line above"
        };
        self.error_here(message)
    }

    fn at_directive(&self) -> bool {
        let before = self.slice(0, self.pos);
        before.ends_with('\n') && !ends_token(self.peek_second()) && !before.trim().is_empty()
    }

    /// The error at a character that cannot start a plain scalar.
    pub(super) fn unexpected_token(&self) -> Fault {
        self.token_error().unwrap_or_else(|| self.unexpected_here())
    }

    pub(super) fn block_scalar_in_flow(&self) -> Fault {
        let c = char::from(self.peek());
        self.error(
            self.pos,
            format!("unexpected '{c}', a block scalar cannot be inside a flow collection"),
        )
    }

    pub(super) fn token_error(&self) -> Option<Fault> {
        let flow = !self.flow.open.is_empty();
        let alone = !self.text_follows();
        let message = match self.peek() {
            b'#' if !self.after_space() => "unexpected '#', a comment needs a space before it",
            b'%' if self.at_directive() => {
                "unexpected '%', a directive needs '...' on a line above it to end the document"
            }
            c @ (b'@' | b'`' | b'%') => {
                let c = char::from(c);
                return Some(self.error(
                    self.pos,
                    format!(
                        "unexpected '{c}', a plain scalar cannot start with it, quote the value"
                    ),
                ));
            }
            b'&' if alone => NO_ANCHOR_NAME,
            b'*' if alone => "expected an alias name after '*'",
            c @ (b'-' | b'|' | b'>') if self.flow.key && (c != b'-' || alone) => {
                return Some(self.unexpected_here());
            }
            b'-' if flow && alone => {
                "unexpected '-', a list item cannot be inside a flow collection, quote '-' if it is a string"
            }
            b'|' | b'>' if flow => return Some(self.block_scalar_in_flow()),
            _ => return None,
        };
        Some(self.error_here(message))
    }

    pub(super) fn unexpected_after(&self, next: Option<&'static str>) -> Fault {
        let Some(c) = self.peek_char() else {
            return self.unexpected_here();
        };
        let before = self.slice(0, self.pos).trim_end_matches([' ', '\t']);
        let quoted = before.ends_with(['"', '\'']);
        let touches = quoted && before.len() == self.pos;
        if touches && matches!(c, ':' | ',' | '[' | ']' | '{' | '}') {
            return next.map_or_else(|| self.unexpected_here(), |next| self.error_here(next));
        }
        if !(touches && matches!(c, '@' | '`' | '%'))
            && let Some(error) = self.token_error()
        {
            return error;
        }
        let place = if touches && before.ends_with('"') {
            " after a double-quoted scalar, write \\\" for a quote inside it"
        } else if touches {
            " after a single-quoted scalar, write '' for a quote inside it"
        } else if let Some(next) = next {
            return self.error_here(next);
        } else if quoted {
            " after the end of a quoted scalar"
        } else if before.ends_with([']', '}']) {
            " after the end of a flow collection"
        } else {
            ""
        };
        self.error(self.pos, format!("unexpected {}{place}", shown(c)))
    }

    pub(super) fn unexpected_after_colon(&self) -> Fault {
        match self.peek() {
            b':' if ends_token(self.peek_second()) => self.unexpected_colon(),
            b'-' if self.at_dash_item() => self.error_here(LIST_ON_KEY_LINE),
            _ => self.unexpected_token(),
        }
    }

    pub(super) fn alias_colon_error(&self, name_end: usize) -> Fault {
        self.error(
            name_end - 1,
            "the name of the alias includes the ':', write a space before ':' if the alias is a key",
        )
    }
}
