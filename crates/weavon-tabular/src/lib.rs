//! CSV and TSV readers.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::borrow::Cow;
use std::ops::ControlFlow;
use std::sync::Arc;

use weavon_ast::{
    Block, Cell, ColSpec, Inline, Pandoc, Row, Table, TableBody, TableHead, join_text,
};
use weavon_core::shared::{show_char as quoted_character, str_from, str_range, str_to, text_from};
use weavon_core::{
    Context, Error, FormatId, Limits, Reader, ReaderOptions, Result, Sources, Writer,
};

/// The syntax of delimited text.
#[derive(Clone, Copy, Debug)]
pub struct CsvOptions {
    /// The ASCII field separator.
    pub delimiter: u8,
    /// The ASCII quote character, if the format supports quoted fields.
    pub quote: Option<u8>,
    /// Keep horizontal white space immediately after a separator.
    pub keep_space: bool,
}

/// Returns the reader for a supported format.
pub fn reader(format: &str) -> Option<Reader> {
    let (delimiter, quote) = match FormatId::from_name(format) {
        Some(FormatId::Csv) => (b',', Some(b'"')),
        Some(FormatId::Tsv) => (b'\t', None),
        _ => return None,
    };
    let options = CsvOptions {
        delimiter,
        quote,
        keep_space: false,
    };
    Some(Reader::Text(Arc::new(
        move |sources: &Sources, _: &ReaderOptions, context: &mut Context| {
            let mut remaining = context.limits.max_input_size;
            let mut input = Cow::Borrowed("");
            for (index, source) in sources.0.iter().enumerate() {
                let size = source.text.len() as u64 + if index > 0 { 1 } else { 0 };
                remaining = remaining.checked_sub(size).ok_or_else(input_limit)?;
                let text = source.text.strip_prefix('\u{feff}').unwrap_or(&source.text);
                if index == 0 && text.ends_with('\n') && !text.contains('\r') {
                    input = Cow::Borrowed(text);
                    continue;
                }
                let input = input.to_mut();
                if index > 0 {
                    input.push('\n');
                }
                input.extend(text.split('\r'));
                if !text.is_empty() && !input.ends_with('\n') {
                    remaining = remaining.checked_sub(1).ok_or_else(input_limit)?;
                    input.push('\n');
                }
            }
            let blocks = read_table_with_control(&input, options, &context.limits, || {
                context.check_deadline()
            })?
            .map(|table| Block::Table(Box::new(table)))
            .into_iter()
            .collect();
            Ok(Pandoc {
                blocks,
                ..Pandoc::default()
            })
        },
    )))
}

/// Returns the writer for a supported format.
pub fn writer(_format: &str) -> Option<Writer> {
    None
}

/// Reads a table. The first record sets the table width.
///
/// The input uses line feeds as record endings and has no byte order mark.
/// The cell limit applies to the empty cells generated to pad short records.
pub fn read_table(input: &str, options: CsvOptions, limits: &Limits) -> Result<Option<Table>> {
    read_table_with_control(input, options, limits, || Ok(()))
}

#[inline(never)]
fn read_table_with_control(
    input: &str,
    options: CsvOptions,
    limits: &Limits,
    check: impl Fn() -> Result<()>,
) -> Result<Option<Table>> {
    if input.len() as u64 > limits.max_input_size {
        return Err(input_limit());
    }
    let mut scanner = Scanner::new(input, options, b'\n')?;
    let Some(header) = scanner.record(None)? else {
        return Ok(None);
    };
    let width = header.cells.len();
    let mut padding = limits.max_table_cells;
    let mut body = TableBody::default();
    while let Some(mut row) = scanner.record(Some(width))? {
        if body.body.len().is_multiple_of(128) {
            check()?;
        }
        padding = padding
            .checked_sub(width - row.cells.len())
            .ok_or_else(|| Error::App(text_from("the table exceeds the padding cell limit")))?;
        row.cells.resize_with(width, Cell::default);
        body.body.push(row);
    }
    Ok(Some(Table {
        col_specs: vec![ColSpec::default(); width],
        head: TableHead {
            rows: vec![header],
            ..TableHead::default()
        },
        bodies: vec![body],
        ..Table::default()
    }))
}

/// Converts raw field text into a Pandoc table [`Cell`].
pub fn parse_cell(text: &str) -> Cell {
    cell(text)
}

/// Streams records from delimited text without copying the full input or
/// building AST cells upfront.
///
/// Handles `\r\n`, `\n`, and `\r` line endings in place, keeps all columns of
/// ragged rows (never dropping extra fields), enforces `max_fields_per_row`
/// while scanning each row, and stops immediately when `on_record` returns
/// [`ControlFlow::Break`].
///
/// # Errors
///
/// Invalid options, malformed quotes, or a row exceeding `max_fields_per_row`
/// return an error.
pub fn scan_records<'a, F>(
    input: &'a str,
    options: CsvOptions,
    max_fields_per_row: usize,
    mut on_record: F,
) -> Result<()>
where
    F: FnMut(&[Cow<'a, str>]) -> Result<ControlFlow<()>>,
{
    let mut scanner = Scanner::new(input, options, b'\r')?;
    let mut fields: Vec<Cow<'a, str>> = Vec::new();
    while scanner.fields(&mut fields, max_fields_per_row)? {
        if let ControlFlow::Break(()) = on_record(&fields)? {
            break;
        }
    }
    Ok(())
}

fn input_limit() -> Error {
    Error::App(text_from("the table exceeds the input size limit"))
}

struct Scanner<'a> {
    input: &'a str,
    options: CsvOptions,
    /// The second byte that ends a record, or a line feed when there is none.
    line_end: u8,
    ends_unquoted_field: [bool; 256],
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn new(input: &'a str, options: CsvOptions, line_end: u8) -> Result<Self> {
        let invalid = |byte: u8| !byte.is_ascii() || byte == b'\n' || byte == line_end;
        if invalid(options.delimiter)
            || options
                .quote
                .is_some_and(|quote| invalid(quote) || quote == options.delimiter)
        {
            return Err(Error::App(text_from("invalid delimited text options")));
        }
        let mut ends_unquoted_field = [false; 256];
        for byte in [options.delimiter, b'\n', line_end] {
            ends_unquoted_field[usize::from(byte)] = true;
        }
        Ok(Scanner {
            ends_unquoted_field,
            input,
            options,
            line_end,
            pos: 0,
        })
    }

    #[inline(always)]
    fn byte(&self) -> Option<u8> {
        self.input.as_bytes().get(self.pos).copied()
    }

    fn rest(&self) -> &'a str {
        str_from(self.input, self.pos)
    }

    #[inline(always)]
    fn at_line_end(&self) -> bool {
        self.byte()
            .is_some_and(|byte| byte == b'\n' || byte == self.line_end)
    }

    fn skip_blanks(&mut self) {
        while self
            .byte()
            .is_some_and(|byte| byte != self.options.delimiter && matches!(byte, b' ' | b'\t'))
        {
            self.pos += 1;
        }
    }

    fn next_field(&mut self) -> bool {
        let found = self.byte() == Some(self.options.delimiter);
        if found {
            self.pos += 1;
            if !self.options.keep_space {
                self.skip_blanks();
            }
        }
        found
    }

    fn record(&mut self, width: Option<usize>) -> Result<Option<Row>> {
        if self.byte().is_none() || self.at_line_end() {
            self.finish()?;
            return Ok(None);
        }
        let mut cells = Vec::with_capacity(width.unwrap_or_default());
        let mut index = 0;
        loop {
            let text = match self.options.quote {
                Some(quote) if self.byte() == Some(quote) => {
                    let text = self.quoted(quote)?;
                    if self.byte() != Some(self.options.delimiter) {
                        if index == 0 && text.is_empty() {
                            return Err(self.error(None, false));
                        }
                        if self.rest().starts_with(|ch: char| !ch.is_whitespace()) {
                            return Err(self.error(Some("white space or end of input"), false));
                        }
                    }
                    text
                }
                _ => self.unquoted(),
            };
            if width.is_none_or(|width| index < width) {
                cells.push(cell(&text));
            }
            if !self.next_field() {
                if self.at_line_end() {
                    self.pos += 1;
                } else {
                    self.finish()?;
                }
                return Ok(Some(Row {
                    cells,
                    ..Row::default()
                }));
            }
            index += 1;
        }
    }

    fn fields(&mut self, fields: &mut Vec<Cow<'a, str>>, max_fields: usize) -> Result<bool> {
        fields.clear();
        if self.byte().is_none() || self.at_line_end() {
            self.finish()?;
            return Ok(false);
        }
        loop {
            if fields.len() >= max_fields {
                return Err(Error::App(
                    join_text!("row exceeds the maximum field limit of ", max_fields).into(),
                ));
            }
            fields.push(match self.options.quote {
                Some(quote) if self.byte() == Some(quote) => {
                    let text = self.quoted(quote)?;
                    if self.byte() != Some(self.options.delimiter) {
                        self.skip_blanks();
                        if self
                            .byte()
                            .is_some_and(|byte| !self.ends_unquoted_field[usize::from(byte)])
                        {
                            return Err(self.error(Some("white space or end of input"), false));
                        }
                    }
                    if text.as_bytes().contains(&b'\r') {
                        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
                    } else {
                        text
                    }
                }
                _ => self.unquoted(),
            });
            if !self.next_field() {
                if self.at_line_end() {
                    let first = self.byte();
                    self.pos += 1;
                    if first == Some(b'\r') && self.byte() == Some(b'\n') {
                        self.pos += 1;
                    }
                } else {
                    self.finish()?;
                }
                return Ok(true);
            }
        }
    }

    #[inline(always)]
    fn unquoted(&mut self) -> Cow<'a, str> {
        let start = self.pos;
        while self
            .byte()
            .is_some_and(|byte| !self.ends_unquoted_field[usize::from(byte)])
        {
            self.pos += 1;
        }
        Cow::Borrowed(str_range(self.input, start, self.pos))
    }

    /// Two quotes in a quoted field stand for one quote.
    fn quoted(&mut self, quote: u8) -> Result<Cow<'a, str>> {
        self.pos += 1;
        let mut decoded = String::new();
        loop {
            let rest = self.rest();
            let Some(end) = rest.as_bytes().iter().position(|&byte| byte == quote) else {
                self.pos = self.input.len();
                return Err(self.error(None, true));
            };
            self.pos += end + 1;
            let text = str_to(rest, end);
            if self.byte() != Some(quote) {
                return Ok(if decoded.is_empty() {
                    Cow::Borrowed(text)
                } else {
                    decoded.push_str(text);
                    Cow::Owned(decoded)
                });
            }
            decoded.push_str(text);
            decoded.push(char::from(quote));
            self.pos += 1;
        }
    }

    fn finish(&mut self) -> Result<()> {
        self.pos = self.input.len() - self.rest().trim_start().len();
        if self.byte().is_none() {
            Ok(())
        } else {
            Err(self.error(Some("end of input"), false))
        }
    }

    fn error(&self, expected: Option<&str>, quoted_eof: bool) -> Error {
        let before = str_to(self.input, self.pos);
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
        let unexpected = match self.rest().chars().next() {
            Some(ch) => quoted_character(ch),
            None if !quoted_eof && expected.is_none() => "'\\n'".into(),
            None => "end of input".into(),
        };
        let mut message =
            format!("Error at \"csv\" (line {line}, column {column}):\nunexpected {unexpected}");
        if let Some(expected) = expected {
            message.push_str("\nexpecting ");
            message.push_str(expected);
        }
        Error::Parse(message.into())
    }
}

fn cell(text: &str) -> Cell {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut pos = 0;
    while let Some(&byte) = bytes.get(pos) {
        let start = pos;
        let blank = matches!(byte, b' ' | b'\t');
        pos += 1;
        if byte == b'\n' {
            if pos < bytes.len() {
                parts.push(Inline::LineBreak);
            }
            continue;
        }
        while bytes
            .get(pos)
            .is_some_and(|&next| next != b'\n' && matches!(next, b' ' | b'\t') == blank)
        {
            pos += 1;
        }
        if !blank {
            let word = Inline::Str(text_from(str_range(text, start, pos)));
            if parts.is_empty() {
                if pos == bytes.len() {
                    parts = vec![word];
                    break;
                }
                let spaces = bytes
                    .get(pos..)
                    .unwrap_or_default()
                    .iter()
                    .filter(|&&next| next == b' ')
                    .count()
                    .min(64);
                parts.reserve_exact(2 * spaces + 1);
            }
            parts.push(word);
        } else if bytes.get(pos) != Some(&b'\n') && !matches!(parts.last(), Some(Inline::LineBreak))
        {
            parts.push(Inline::Space);
        }
    }
    Cell {
        content: if parts.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(parts)]
        },
        ..Cell::default()
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    fn csv(input: &str, limits: Limits) -> Result<Pandoc> {
        let mut context = Context::pure();
        context.limits = limits;
        let Reader::Text(reader) = reader("csv").unwrap() else {
            unreachable!();
        };
        reader.read(
            &Sources::from_text(input),
            &ReaderOptions::default(),
            &mut context,
        )
    }

    #[test]
    fn a_cancelled_csv_read_stops_before_a_malformed_last_row() {
        let mut context = Context::pure();
        let token = weavon_core::CancelToken::new();
        context.set_cancel_token(Some(token.clone()));
        let Reader::Text(reader) = reader("csv").unwrap() else {
            unreachable!();
        };
        let input = "a,b\n".repeat(1024) + "\"unclosed";
        token.cancel();
        let result = reader.read(
            &Sources::from_text(&input),
            &ReaderOptions::default(),
            &mut context,
        );
        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn counts_only_padding_cells() {
        let limits = Limits {
            max_table_cells: 1,
            ..Limits::default()
        };
        assert!(csv("a,b\n1,2,3\n4\n5,6", limits).is_ok());
        assert!(matches!(csv("a,b\n1\n2", limits), Err(Error::App(_))));
    }

    #[test]
    fn scans_extra_fields_for_errors() {
        assert_eq!(
            csv("a\n1,\"x\"bad", Limits::default())
                .unwrap_err()
                .to_string(),
            "Error at \"csv\" (line 2, column 6):\nunexpected 'b'\nexpecting white space or end of input"
        );
    }

    #[test]
    fn reports_empty_quoted_record_and_trailing_input() {
        for (input, expected) in [
            (
                "\"\"",
                "Error at \"csv\" (line 1, column 3):\nunexpected '\\n'",
            ),
            (
                "a,b\n\n1,2",
                "Error at \"csv\" (line 3, column 1):\nunexpected '1'\nexpecting end of input",
            ),
            (
                "\"a",
                "Error at \"csv\" (line 3, column 1):\nunexpected end of input",
            ),
        ] {
            let error = csv(input, Limits::default()).unwrap_err();
            assert_eq!(error.exit_code(), 64);
            assert_eq!(error.to_string(), expected);
        }
    }

    #[test]
    fn wide_and_ragged_records_fit_on_a_two_mebibyte_stack() {
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let input = format!("a{}\n1{}\n2", ",a".repeat(8_000), ",2".repeat(32_000));
                let mut limits = Limits {
                    max_table_cells: 8_000,
                    ..Limits::default()
                };
                assert!(csv(&input, limits).is_ok());
                limits.max_table_cells -= 1;
                assert!(matches!(csv(&input, limits), Err(Error::App(_))));
                limits.max_input_size = 8;
                assert!(matches!(csv(&input, limits), Err(Error::App(_))));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn a_cell_keeps_line_breaks_and_joins_blanks() {
        let word = |text: &str| Inline::Str(text.into());
        for (text, expected) in [
            ("one", vec![word("one")]),
            (
                " a \t b ",
                vec![
                    Inline::Space,
                    word("a"),
                    Inline::Space,
                    word("b"),
                    Inline::Space,
                ],
            ),
            ("a \n  b\n", vec![word("a"), Inline::LineBreak, word("b")]),
            (
                "\n\nb",
                vec![Inline::LineBreak, Inline::LineBreak, word("b")],
            ),
        ] {
            assert_eq!(
                parse_cell(text).content,
                [Block::Plain(expected)],
                "{text:?}"
            );
        }
        assert!(parse_cell("").content.is_empty());
    }

    #[test]
    fn carriage_returns_and_a_missing_last_line_feed_do_not_change_the_table() {
        let expected = csv("a,b\n1,\"x\ny\"\n", Limits::default()).unwrap();
        for input in ["a,b\r\n1,\"x\r\ny\"\r\n", "\u{feff}a,b\n1,\"x\ny\""] {
            assert_eq!(csv(input, Limits::default()).unwrap(), expected);
        }
    }

    #[test]
    fn scan_records_normalizes_line_breaks_in_quoted_fields() {
        let options = CsvOptions {
            delimiter: b',',
            quote: Some(b'"'),
            keep_space: false,
        };
        let input = "\"north\rsouth\",\"a\r\"\"b\r\nc\n\"\r";
        let mut rows = Vec::new();
        scan_records(input, options, 2, |fields| {
            rows.push(fields.iter().map(|f| f.to_string()).collect::<Vec<_>>());
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        assert_eq!(rows, [["north\nsouth", "a\n\"b\nc\n"]]);
    }

    #[test]
    fn scan_records_stops_early_handles_crlf_and_preserves_ragged_rows() {
        let options = CsvOptions {
            delimiter: b',',
            quote: Some(b'"'),
            keep_space: false,
        };
        let input = "a,b,c\r\n1,2,3,4\r\n\"x\r\ny\",\"q\"\"r\",5\r\n\"broken";
        let mut rows: Vec<Vec<String>> = Vec::new();
        scan_records(input, options, 16, |fields| {
            rows.push(fields.iter().map(|f| f.to_string()).collect());
            if rows.len() == 3 {
                Ok(ControlFlow::Break(()))
            } else {
                Ok(ControlFlow::Continue(()))
            }
        })
        .unwrap();
        assert_eq!(
            rows,
            vec![
                vec!["a", "b", "c"],
                vec!["1", "2", "3", "4"],
                vec!["x\ny", "q\"r", "5"],
            ]
        );

        let err =
            scan_records("1,2,3,4,5\n", options, 3, |_| Ok(ControlFlow::Continue(()))).unwrap_err();
        assert!(err.to_string().contains("limit"), "{err}");
    }
}
