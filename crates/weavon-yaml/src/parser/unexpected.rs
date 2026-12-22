//! The errors at a token that cannot be where it is. Pandoc selects the text
//! from the token and from the source lines before it.

use super::flow::{is_blank, is_flow_indicator, starts_item};
use super::{Parser, Result, YamlError, marker, shown};

/// Returns `true` when the line looks like a key and its value: no bracket is
/// open before the first `:` that separates.
fn starts_with_key(line: &str) -> bool {
    let end = [": ", ":\t"].iter().filter_map(|c| line.find(c)).min();
    end.and_then(|end| line.get(..end))
        .is_some_and(|key| key.matches(['[', '{']).count() <= key.matches([']', '}']).count())
}

/// Returns `true` for the header of a block scalar, for example `|2-`.
fn is_block_header(word: &str) -> bool {
    word.strip_prefix(['|', '>'])
        .is_some_and(|rest| rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'+' | b'-')))
}

/// Returns `true` when `text` ends with a word of a plain scalar, and not with
/// text that looks like the end of another node.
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
    /// The indentation and the text of the nearest line with content above
    /// the position that has at most `col` spaces of indentation.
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

    /// The indicator that opens the collection at `col`, when no line above
    /// starts at that column.
    pub(super) fn opener(&self, col: usize) -> Option<char> {
        let (indent, line) = self.line_above(col)?;
        if indent == col {
            return None;
        }
        line.get(..col)?.trim_end().chars().next_back()
    }

    /// Returns `true` when only spaces are before `at` on its line.
    pub(super) fn starts_line(&self, at: usize) -> bool {
        let before = self.slice(0, at).trim_end_matches(' ');
        before.is_empty() || before.ends_with('\n')
    }

    /// Returns `true` when properties at `at` are all the text of their line.
    pub(super) fn lone_on_line(&self, at: usize) -> bool {
        self.starts_line(at) && self.lone_properties(at)
    }

    /// Returns `true` when the text from `at` to the line end is properties.
    fn lone_properties(&self, at: usize) -> bool {
        let line = self
            .slice(at, self.text.len())
            .split('\n')
            .next()
            .unwrap_or("");
        let mut words = line
            .split([' ', '\t'])
            .filter(|word| !word.is_empty())
            .take_while(|word| !word.starts_with('#'))
            .peekable();
        words.peek().is_some() && words.all(|word| word.starts_with(['&', '!']))
    }

    pub(super) fn lone_properties_error(&self, at: usize) -> YamlError {
        self.error(
            at,
            "an anchor or a tag cannot be on a line of its own here, write it after the key or the '-'",
        )
    }

    /// The error at the start of a line that no open collection can take.
    /// `commented` is the text of the plain scalar that a comment ended.
    pub(super) fn unexpected_line(&self, commented: Option<&str>) -> YamlError {
        if self.lone_properties(self.pos) {
            return self.lone_properties_error(self.pos);
        }
        let col = self.column(self.pos);
        let last = commented.and_then(|text| text.rsplit([' ', '\t']).next());
        let below_header = last.is_some_and(is_block_header);
        if below_header && col > 0 {
            return self.error(
                self.pos,
                "unexpected indentation, the line has less indentation than the block scalar above it",
            );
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
            return self.error(self.pos, "unexpected list item among mapping entries");
        }
        let starts_node = item || self.line_has_key();
        if !starts_node && !below_header && commented.is_some_and(ends_plain) {
            return self.error(
                self.pos,
                "a comment ends a plain scalar, so this line cannot continue it",
            );
        }
        if col == 0 || self.below_key_text(col) {
            return self.unexpected_here();
        }
        self.error(self.pos, "unexpected indentation")
    }

    /// The indentation of the line below a node of a list or of a mapping.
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
            let end = matches!(self.peek(), Some(',' | ']' | '}'));
            if item != list || (end && !list) {
                self.unexpected_here()
            } else {
                tabs
            }
        });
        self.pos = start;
        Err(error)
    }

    /// Returns `true` when the node above at `col` has a `:` that looks like
    /// the separator of a key, for example in `[a: b]`.
    fn below_key_text(&self, col: usize) -> bool {
        self.line_above(col).is_some_and(|(_, line)| {
            let (before, node) = line.split_at_checked(col).unwrap_or((line, ""));
            before.bytes().all(|b| matches!(b, b' ' | b'-'))
                && (before.is_empty() || before.ends_with(' '))
                && !node.starts_with(' ')
                && (node.contains(": ") || node.trim_end().ends_with(':'))
        })
    }

    /// Returns `true` when the line at the position has a `:` that looks like
    /// the separator of a key.
    fn line_has_key(&self) -> bool {
        let line = self.rest().split('\n').next().unwrap_or("").trim_end();
        line.contains(": ") || line.contains(":\t") || line.ends_with(':')
    }

    /// The error at an entry of a mapping that cannot be a key. `lone_key` is
    /// `true` after an explicit key without a value.
    pub(super) fn unexpected_entry(&self, lone_key: bool) -> Option<YamlError> {
        let c = self.peek()?;
        let item = self.at_dash_item();
        if !item && !matches!(c, '*' | '|' | '>' | '@' | '`' | '%' | ',' | ']' | '}') {
            return None;
        }
        let col = self.column(self.pos);
        if c == '*' {
            let lone = matches!(self.peek_second(), None | Some('\n'));
            return (lone && !self.no_key_expected(col))
                .then(|| self.error(self.pos + 1, "expected ':' after the key"));
        }
        if matches!(c, '|' | '>' | '@' | '`' | '%') && self.follows_item(col) {
            return Some(self.error(self.pos, "unexpected value among list items"));
        }
        if matches!(c, '@' | '`' | '%') {
            return None;
        }
        let message = match self.opener(col) {
            None if item => "unexpected list item among mapping entries",
            None => return None,
            Some('-') if !lone_key => return Some(self.unexpected_here()),
            Some(_) => "unexpected indentation",
        };
        Some(self.error(self.pos, message))
    }

    /// Returns `true` when the nearest line above at `col` is a list item.
    fn follows_item(&self, col: usize) -> bool {
        self.line_above(col)
            .is_some_and(|(indent, line)| indent == col && line.get(col..).is_some_and(starts_item))
    }

    /// Returns `true` when Pandoc does not expect a key at `col`, because a
    /// list or an indicator of an explicit entry opens that column.
    pub(super) fn no_key_expected(&self, col: usize) -> bool {
        self.follows_item(col) || matches!(self.opener(col), Some('?' | ':'))
    }

    /// The error at a line at the column of a list that is not an item.
    pub(super) fn unexpected_among_items(&self) -> YamlError {
        if self.lone_properties(self.pos) {
            return self.lone_properties_error(self.pos);
        }
        let nested = self.opener(self.column(self.pos)).is_some();
        let message = match self.peek() {
            Some('-') if nested => {
                let next = self.peek_second().map(shown).unwrap_or_default();
                return self.error(self.pos + 1, format!("unexpected {next}"));
            }
            Some('-') => return self.error(self.pos + 1, "expected a space after '-'"),
            _ if nested => {
                return self
                    .token_error()
                    .unwrap_or_else(|| self.error(self.pos, "unexpected indentation"));
            }
            Some(',' | '[' | ']' | '{' | '}') => return self.unexpected_here(),
            Some('?') if !self.plain_indicator() => "unexpected key among list items",
            _ if self.line_has_key() => "unexpected key among list items",
            _ => "unexpected value among list items",
        };
        self.error(self.pos, message)
    }

    /// The error at a `:` before a space or a line end that no key precedes.
    /// The message depends on the text of the line before it, as in Pandoc.
    pub(super) fn unexpected_colon(&self) -> YamlError {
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
        self.error(self.pos, message)
    }

    /// Returns `true` at a directive below the start of the document.
    fn at_directive(&self) -> bool {
        let before = self.slice(0, self.pos);
        before.ends_with('\n')
            && self.peek_second().is_some_and(|c| !is_blank(c))
            && !before.trim().is_empty()
    }

    /// The error at a character that cannot start a token.
    pub(super) fn token_error(&self) -> Option<YamlError> {
        let c = self.peek()?;
        let flow = !self.flow.open.is_empty();
        let alone = || {
            self.peek_second()
                .is_none_or(|c| is_blank(c) || is_flow_indicator(c))
        };
        let message = match c {
            '#' if !self.after_space() => {
                "unexpected '#', a comment needs a space before it".to_string()
            }
            '%' if self.at_directive() => {
                "unexpected '%', a directive needs '...' on a line above it to end the document"
                    .to_string()
            }
            '@' | '`' | '%' => format!(
                "unexpected {}, a plain scalar cannot start with it, quote the value",
                shown(c)
            ),
            '&' if alone() => "expected an anchor name after '&'".to_string(),
            '*' if alone() => "expected an alias name after '*'".to_string(),
            '-' | '|' | '>' if self.flow.key && (c != '-' || alone()) => {
                return Some(self.unexpected_here());
            }
            '-' if flow && alone() => {
                "unexpected '-', a list item cannot be inside a flow collection, quote '-' if it is a string".to_string()
            }
            '|' | '>' if flow => format!(
                "unexpected {}, a block scalar cannot be inside a flow collection",
                shown(c)
            ),
            _ => return None,
        };
        Some(self.error(self.pos, message))
    }

    /// The error at a character that cannot follow a node. In a flow
    /// collection, `next` is the text for a token that cannot be there.
    pub(super) fn unexpected_after(&self, next: Option<&'static str>) -> YamlError {
        let Some(c) = self.peek() else {
            return self.unexpected_here();
        };
        let before = self.slice(0, self.pos).trim_end_matches([' ', '\t']);
        let quote = before
            .chars()
            .next_back()
            .filter(|c| matches!(c, '"' | '\''));
        let touches = before.len() == self.pos;
        if touches && quote.is_some() && (c == ':' || is_flow_indicator(c)) {
            return next.map_or_else(|| self.unexpected_here(), |next| self.error(self.pos, next));
        }
        if let Some(error) = self.token_error()
            && !(touches && quote.is_some() && matches!(c, '@' | '`' | '%'))
        {
            return error;
        }
        let place = match (quote, next) {
            (Some('"'), _) if touches => {
                " after a double-quoted scalar, write \\\" for a quote inside it"
            }
            (Some(_), _) if touches => {
                " after a single-quoted scalar, write '' for a quote inside it"
            }
            (_, Some(next)) => return self.error(self.pos, next),
            (Some(_), None) => " after the end of a quoted scalar",
            (None, None) if before.ends_with([']', '}']) => " after the end of a flow collection",
            (None, None) => "",
        };
        self.error(self.pos, format!("unexpected {}{place}", shown(c)))
    }

    /// The error at a character right after the `:` of a key.
    pub(super) fn unexpected_after_colon(&self) -> YamlError {
        match self.peek() {
            Some(':') if matches!(self.peek_second(), None | Some(' ' | '\t' | '\n')) => {
                self.unexpected_colon()
            }
            Some('-') if self.at_dash_item() => self.error(
                self.pos,
                "unexpected '-', a list cannot start on the line of its key",
            ),
            _ => self.token_error().unwrap_or_else(|| self.unexpected_here()),
        }
    }

    pub(super) fn alias_colon_error(&self, name_end: usize) -> YamlError {
        self.error(
            name_end - 1,
            "the name of the alias includes the ':', write a space before ':' if the alias is a key",
        )
    }
}
