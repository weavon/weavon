use crate::address::{CellPos, MAX_COLS, MAX_ROWS, parse_cell, parse_column, parse_row};
use crate::value::ExcelError;

/// A corner of a reference as the formula writes it, before it is made relative.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Corner {
    pub(crate) pos: CellPos,
    pub(crate) row_absolute: bool,
    pub(crate) col_absolute: bool,
}

/// The sheet before a `!`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SheetPrefix {
    One(String),
    Span(String, String),
    External,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Token {
    Number(f64),
    Text(String),
    Error(ExcelError),
    Range(Corner, Corner),
    Sheet(SheetPrefix),
    Name(String),
    /// A function name. The token includes the `(`.
    Function(String),
    /// A table reference such as `Sales[[#This Row],[Amount]]`.
    Structured {
        table: String,
        specifier: String,
    },
    /// An operator or a delimiter of one or two bytes.
    Symbol(&'static str),
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Lexeme {
    pub(crate) token: Token,
    pub(crate) offset: usize,
    pub(crate) end: usize,
    pub(crate) space_before: bool,
}

const SYMBOLS: [&str; 22] = [
    "<>", "<=", ">=", "<", ">", "=", "+", "-", "*", "/", "^", "&", "%", "(", ")", ",", ":", "{",
    "}", ";", "@", "#",
];

/// Splits a formula into tokens. The error is the byte that starts no token.
pub(crate) fn tokenize(source: &str) -> Result<Vec<Lexeme>, usize> {
    let mut lexer = Lexer { source, at: 0 };
    let mut lexemes = Vec::new();
    loop {
        let before = lexer.at;
        lexer.skip_space();
        let offset = lexer.at;
        let token = lexer.next().ok_or(offset)?;
        let done = token == Token::End;
        lexemes.push(Lexeme {
            token,
            offset,
            end: lexer.at,
            space_before: offset > before,
        });
        if done {
            return Ok(lexemes);
        }
    }
}

struct Lexer<'s> {
    source: &'s str,
    at: usize,
}

fn is_word(symbol: char) -> bool {
    symbol.is_alphanumeric()
        || matches!(symbol, '_' | '.' | '\\' | '?' | '$')
        || (!symbol.is_ascii() && !symbol.is_whitespace())
}

impl<'s> Lexer<'s> {
    fn rest(&self) -> &'s str {
        self.source.get(self.at..).unwrap_or("")
    }

    fn skip_space(&mut self) {
        let rest = self.rest();
        self.at += rest.len() - rest.trim_start().len();
    }

    fn take(&mut self, length: usize) -> &'s str {
        let taken = self.rest().get(..length).unwrap_or("");
        self.at += taken.len();
        taken
    }

    fn word_length(text: &str) -> usize {
        text.find(|symbol| !is_word(symbol)).unwrap_or(text.len())
    }

    fn next(&mut self) -> Option<Token> {
        let rest = self.rest();
        let Some(first) = rest.chars().next() else {
            return Some(Token::End);
        };
        match first {
            '"' => self.quoted('"').map(Token::Text),
            '\'' => self.quoted_sheet(),
            '[' => self.bracket(),
            '#' => Some(match ExcelError::prefix_of(rest) {
                Some(error) => {
                    self.at += error.code().len();
                    Token::Error(error)
                }
                None => self.symbol()?,
            }),
            '0'..='9' | '.' => self.number_or_rows(),
            _ if is_word(first) => self.word(),
            _ => self.symbol(),
        }
    }

    fn symbol(&mut self) -> Option<Token> {
        let symbol = SYMBOLS
            .iter()
            .find(|entry| self.rest().starts_with(**entry))?;
        self.at += symbol.len();
        Some(Token::Symbol(symbol))
    }

    /// Reads a text between quotes, where a doubled quote stands for one.
    fn quoted(&mut self, quote: char) -> Option<String> {
        let mut text = String::new();
        self.at += 1;
        loop {
            let rest = self.rest();
            let stop = rest.find(quote)?;
            text.push_str(rest.get(..stop)?);
            self.at += stop + 1;
            if !self.rest().starts_with(quote) {
                return Some(text);
            }
            text.push(quote);
            self.at += 1;
        }
    }

    fn quoted_sheet(&mut self) -> Option<Token> {
        let name = self.quoted('\'')?;
        if !self.rest().starts_with('!') {
            return None;
        }
        self.at += 1;
        Some(Token::Sheet(if name.contains('[') {
            SheetPrefix::External
        } else if let Some((first, last)) = name.split_once(':') {
            SheetPrefix::Span(first.to_owned(), last.to_owned())
        } else {
            SheetPrefix::One(name)
        }))
    }

    /// Returns the length of the bracket group at the start of `text`. An
    /// apostrophe takes away the meaning of the character after it.
    fn group_length(text: &str) -> Option<usize> {
        let mut depth = 0_u32;
        let mut escaped = false;
        for (index, symbol) in text.char_indices() {
            match symbol {
                _ if escaped => escaped = false,
                '\'' => escaped = true,
                '[' => depth += 1,
                ']' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(index + 1);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn structured(&mut self, table: &str) -> Option<Token> {
        let length = Self::group_length(self.rest())?;
        let group = self.take(length);
        Some(Token::Structured {
            table: table.to_owned(),
            specifier: group.get(1..length - 1)?.to_owned(),
        })
    }

    /// Reads `[1]Sheet!`, or a table reference that does not name its table.
    fn bracket(&mut self) -> Option<Token> {
        let rest = self.rest();
        let length = Self::group_length(rest)?;
        let after = rest.get(length..)?;
        let book = rest.get(1..length - 1)?;
        let sheet = Self::word_length(after);
        let sheet = match after.get(sheet..)?.strip_prefix(':') {
            Some(last) => sheet + 1 + Self::word_length(last),
            None => sheet,
        };
        let is_link = after.get(sheet..)?.starts_with('!');
        if is_link && !book.is_empty() {
            self.at += length + sheet + 1;
            return Some(Token::Sheet(SheetPrefix::External));
        }
        self.structured("")
    }

    /// Reads the part after the `:` of a reference such as `A:C` or `2:5`.
    fn second_half<T>(&mut self, length: usize, read: fn(&str) -> Option<T>) -> Option<T> {
        let tail = self.rest().get(length..)?.strip_prefix(':')?;
        let end = Self::word_length(tail);
        let after = tail.get(end..)?;
        if after.starts_with(['!', '(', '[']) {
            return None;
        }
        let half = read(tail.get(..end)?)?;
        self.at += length + 1 + end;
        Some(half)
    }

    fn rows(&mut self, word: &str) -> Option<Token> {
        let (first, first_absolute) = parse_row(word)?;
        let (last, last_absolute) = self.second_half(word.len(), parse_row)?;
        let corner = |row, row_absolute, col| Corner {
            pos: CellPos::new(row, col),
            row_absolute,
            col_absolute: true,
        };
        Some(Token::Range(
            corner(first, first_absolute, 0),
            corner(last, last_absolute, MAX_COLS - 1),
        ))
    }

    fn columns(&mut self, word: &str) -> Option<Token> {
        let (first, first_absolute) = parse_column(word)?;
        let (last, last_absolute) = self.second_half(word.len(), parse_column)?;
        let corner = |col, col_absolute, row| Corner {
            pos: CellPos::new(row, col),
            row_absolute: true,
            col_absolute,
        };
        Some(Token::Range(
            corner(first, first_absolute, 0),
            corner(last, last_absolute, MAX_ROWS - 1),
        ))
    }

    fn number_or_rows(&mut self) -> Option<Token> {
        let rest = self.rest();
        let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
        let whole = digits(rest);
        if let Some(rows) = self.rows(rest.get(..whole)?) {
            return Some(rows);
        }
        let mut length = whole;
        if rest.get(length..)?.starts_with('.') {
            length += 1 + digits(rest.get(length + 1..)?);
        }
        if length == 1 && whole == 0 {
            return None;
        }
        let tail = rest.get(length..)?;
        if tail.starts_with(['e', 'E']) {
            let sign = usize::from(tail.get(1..)?.starts_with(['+', '-']));
            let exponent = digits(tail.get(1 + sign..)?);
            if exponent > 0 {
                length += 1 + sign + exponent;
            }
        }
        let number = rest.get(..length)?.parse::<f64>().ok()?;
        self.at += length;
        number.is_finite().then_some(Token::Number(number))
    }

    fn word(&mut self) -> Option<Token> {
        let rest = self.rest();
        let word = rest.get(..Self::word_length(rest))?;
        let after = rest.get(word.len()..)?;
        if after.starts_with('!') {
            self.at += word.len() + 1;
            return Some(Token::Sheet(SheetPrefix::One(word.to_owned())));
        }
        let next = after.trim_start();
        if next.starts_with('(')
            && !word.contains('$')
            && (next.len() == after.len() || parse_cell(word).is_none())
        {
            self.at += word.len() + after.len() - next.len() + 1;
            return Some(Token::Function(word.to_owned()));
        }
        if after.starts_with('[') {
            self.at += word.len();
            return self.structured(word);
        }
        if let Some(range) = self.columns(word).or_else(|| self.rows(word)) {
            return Some(range);
        }
        self.at += word.len();
        if let Some((pos, row_absolute, col_absolute)) = parse_cell(word) {
            let corner = Corner {
                pos,
                row_absolute,
                col_absolute,
            };
            return Some(Token::Range(corner, corner));
        }
        (!word.contains('$')).then(|| Token::Name(word.to_owned()))
    }
}
