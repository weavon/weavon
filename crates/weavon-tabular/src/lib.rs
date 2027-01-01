//! CSV and TSV readers.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::borrow::Cow;
use std::ops::ControlFlow;

use weavon_ast::{Block, Cell, ColSpec, Inline, Pandoc, Row, Table, TableBody};
use weavon_core::shared::{
    delimited::{Dialect, Records},
    str_range, text_from,
};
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
    match FormatId::from_name(format) {
        Some(FormatId::Csv) => Some(Reader::text_fn(read_csv)),
        Some(FormatId::Tsv) => Some(Reader::text_fn(read_tsv)),
        _ => None,
    }
}

fn read_csv(sources: &Sources, _: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    read_delimited(
        sources,
        CsvOptions {
            delimiter: b',',
            quote: Some(b'"'),
            keep_space: false,
        },
        context,
    )
}

fn read_tsv(sources: &Sources, _: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    read_delimited(
        sources,
        CsvOptions {
            delimiter: b'\t',
            quote: None,
            keep_space: false,
        },
        context,
    )
}

fn read_delimited(sources: &Sources, options: CsvOptions, context: &mut Context) -> Result<Pandoc> {
    let mut remaining = context.limits.max_input_size;
    let mut input = Cow::Borrowed("");
    for (i, source) in sources.0.iter().enumerate() {
        remaining = remaining
            .checked_sub(source.text.len() as u64 + u64::from(i > 0))
            .ok_or_else(input_limit)?;
        let text = source.text.strip_prefix('\u{feff}').unwrap_or(&source.text);
        if i == 0 && text.ends_with('\n') && !text.contains('\r') {
            input = Cow::Borrowed(text);
            continue;
        }
        let joined = input.to_mut();
        if i > 0 {
            joined.push('\n');
        }
        joined.extend(text.split('\r'));
        if !text.is_empty() && !joined.ends_with('\n') {
            remaining = remaining.checked_sub(1).ok_or_else(input_limit)?;
            joined.push('\n');
        }
    }
    let mut doc = Pandoc::default();
    if let Some(table) = table(&input, options, &context.limits, &|| {
        context.check_deadline()
    })? {
        doc.blocks.push(Block::Table(Box::new(table)));
    }
    Ok(doc)
}

/// Returns the writer for a supported format.
pub fn writer(_format: &str) -> Option<Writer> {
    None
}

fn input_limit() -> Error {
    Error::App(text_from("the table exceeds the input size limit"))
}

/// Reads a table. The first record sets the table width.
///
/// The input uses line feeds as record endings and has no byte order mark.
/// The cell limit applies to the empty cells generated to pad short records.
pub fn read_table(input: &str, options: CsvOptions, limits: &Limits) -> Result<Option<Table>> {
    table(input, options, limits, &|| Ok(()))
}

#[inline(never)]
fn table(
    input: &str,
    options: CsvOptions,
    limits: &Limits,
    check: &dyn Fn() -> Result<()>,
) -> Result<Option<Table>> {
    if input.len() as u64 > limits.max_input_size {
        return Err(input_limit());
    }
    let mut padding = limits.max_table_cells;
    let mut table = Table::default();
    let mut body = TableBody::default();
    let mut records = records(input, options, Dialect::Table)?;
    let mut width = usize::MAX;
    while let Some(fields) = records.next_row(width)? {
        let mut row = Row {
            cells: fields.iter().map(|s| parse_cell(s)).collect(),
            ..Row::default()
        };
        if table.head.rows.is_empty() {
            width = fields.len();
            table.col_specs.resize(fields.len(), ColSpec::default());
            table.head.rows.push(row);
        } else {
            if body.body.len().is_multiple_of(128) {
                check()?;
            }
            padding = padding
                .checked_sub(width - fields.len())
                .ok_or_else(|| Error::App(text_from("the table exceeds the padding cell limit")))?;
            row.cells.resize_with(width, Cell::default);
            body.body.push(row);
        }
    }
    table.bodies.push(body);
    Ok((!table.head.rows.is_empty()).then_some(table))
}

/// Converts raw field text into a Pandoc table cell.
pub fn parse_cell(text: &str) -> Cell {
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
    let mut records = records(input, options, Dialect::Records(max_fields_per_row))?;
    while let Some(fields) = records.next_row(usize::MAX)? {
        if on_record(fields)?.is_break() {
            break;
        }
    }
    Ok(())
}

fn records(input: &str, options: CsvOptions, dialect: Dialect) -> Result<Records<'_>> {
    Records::new(
        input,
        options.delimiter,
        options.quote,
        options.keep_space,
        dialect,
    )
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
