//! One field scanner for Pandoc tables, data rows and Notion exports.

use crate::{Error, Result};
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub enum Dialect {
    /// Pandoc tables use normalized line endings and reject trailing records after a blank line.
    Table,
    /// Data records preserve every field up to the given limit and accept CR, LF and CRLF.
    Records(usize),
    /// Exported spreadsheets allow unfinished quotes, literal tails and blank lines.
    Loose,
}

/// A delimited text cursor that reuses the field buffer from row to row.
pub struct Records<'a> {
    input: &'a str,
    rest: &'a str,
    fields: Vec<Cow<'a, str>>,
    dialect: Dialect,
    separator: char,
    quote: Option<char>,
    keep_space: bool,
    endings: [char; 2],
}

impl<'a> Records<'a> {
    /// Check the ASCII separator and optional quote before scanning.
    pub fn new(
        input: &'a str,
        delimiter: u8,
        quote: Option<u8>,
        keep_space: bool,
        dialect: Dialect,
    ) -> Result<Self> {
        let separator = char::from(delimiter);
        let endings = [
            '\n',
            if matches!(dialect, Dialect::Records(_)) {
                '\r'
            } else {
                '\n'
            },
        ];
        let invalid = |b: u8| !b.is_ascii() || endings.contains(&char::from(b));
        if invalid(delimiter) || quote.is_some_and(|q| invalid(q) || q == delimiter) {
            return Err(crate::error::app_err(cold!(
                "invalid delimited text options"
            )));
        }
        Ok(Self {
            input,
            rest: input,
            fields: Vec::new(),
            dialect,
            separator,
            quote: quote.map(char::from),
            keep_space,
            endings,
        })
    }

    /// Parse every field for errors, retaining at most the header width for a table.
    pub fn next_row(&mut self, width: usize) -> Result<Option<&[Cow<'a, str>]>> {
        let sep = self.separator;
        let loose = matches!(self.dialect, Dialect::Loose);
        let records = matches!(self.dialect, Dialect::Records(_));
        if loose {
            self.rest = self.rest.trim_start_matches('\n');
        }
        if self.rest.is_empty() || self.rest.starts_with(self.endings) {
            self.finish()?;
            return Ok(None);
        }
        self.fields.clear();
        let blanks = |c| c != sep && matches!(c, ' ' | '\t');
        let ends = [sep, self.endings[0], self.endings[1]];
        loop {
            if let Dialect::Records(limit) = self.dialect
                && self.fields.len() == limit
            {
                return Err(Error::App(
                    weavon_ast::join_text!("row exceeds the maximum field limit of ", limit).into(),
                ));
            }
            let field = if let Some(q) = self.quote
                && let Some(after) = self.rest.strip_prefix(q)
            {
                self.rest = after;
                let mut field = self.quoted(q, loose)?;
                if records {
                    self.rest = self.rest.trim_start_matches(blanks);
                    if field.contains('\r') {
                        field = Cow::Owned(field.replace("\r\n", "\n").replace('\r', "\n"));
                    }
                } else if !loose
                    && self.fields.is_empty()
                    && field.is_empty()
                    && !self.rest.starts_with(sep)
                {
                    return Err(self.error(None, false));
                }
                if !self.rest.is_empty() && !self.rest.starts_with(ends) {
                    if loose {
                        field.to_mut().push_str(self.unquoted(ends));
                    } else if records || !self.rest.starts_with(char::is_whitespace) {
                        return Err(self.error(Some("white space or end of input"), false));
                    }
                }
                field
            } else {
                Cow::Borrowed(self.unquoted(ends))
            };
            if self.fields.len() < width {
                self.fields.push(field);
            }
            let Some(next) = self.rest.strip_prefix(sep) else {
                break;
            };
            self.rest = if self.keep_space {
                next
            } else {
                next.trim_start_matches(blanks)
            };
        }
        if records && let Some(next) = self.rest.strip_prefix('\r') {
            self.rest = next.strip_prefix('\n').unwrap_or(next);
        } else if let Some(next) = self.rest.strip_prefix('\n') {
            self.rest = next;
        } else {
            self.finish()?;
        }
        Ok(Some(&self.fields))
    }

    fn unquoted(&mut self, ends: [char; 3]) -> &'a str {
        let n = self.rest.find(ends).unwrap_or(self.rest.len());
        let (value, tail) = self.rest.split_at(n);
        self.rest = tail;
        value
    }

    fn quoted(&mut self, quote: char, permissive: bool) -> Result<Cow<'a, str>> {
        let mut decoded = String::new();
        loop {
            let (part, tail) = match self.rest.split_once(quote) {
                Some(pair) => pair,
                None if permissive => (self.rest, ""),
                None => {
                    self.rest = "";
                    return Err(self.error(None, true));
                }
            };
            if let Some(next) = tail.strip_prefix(quote) {
                decoded.push_str(part);
                decoded.push(quote);
                self.rest = next;
            } else {
                self.rest = tail;
                return Ok(if decoded.is_empty() {
                    Cow::Borrowed(part)
                } else {
                    decoded.push_str(part);
                    Cow::Owned(decoded)
                });
            }
        }
    }

    fn finish(&mut self) -> Result<()> {
        self.rest = self.rest.trim_start();
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(self.error(Some("end of input"), false))
        }
    }

    fn error(&self, expected: Option<&str>, quoted_eof: bool) -> Error {
        let before = super::str_to(self.input, self.input.len() - self.rest.len());
        let line = before.bytes().filter(|&byte| byte == b'\n').count() + 1;
        let line = line + usize::from(quoted_eof);
        let column = before
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .chars()
            .fold(0, |width, ch| {
                if ch == '\t' {
                    width + 8 - width % 8
                } else {
                    width + 1
                }
            })
            + 1;
        let unexpected = match self.rest.chars().next() {
            Some(ch) => super::show_char(ch),
            None if !quoted_eof && expected.is_none() => "'\\n'".into(),
            None => "end of input".into(),
        };
        let mut message = say!(
            "Error at \"csv\" (line {}, column {}):\nunexpected {}",
            display: line,
            column,
            unexpected
        );
        if let Some(expected) = expected {
            message.push_str("\nexpecting ");
            message.push_str(expected);
        }
        Error::Parse(message.into())
    }
}
