//! Writes the cells and the `calcPr` element of a workbook.

use std::collections::HashMap;
use std::fmt;

use crate::cell::{Cell, CellContent, CellValue, FormulaState, stored_form};
use crate::position::{CellAddress, CellPos};
use crate::workbook::{Sheet, Workbook};

/// The longest text of a cell in Excel, in UTF-16 units.
const MAX_TEXT: usize = 32_767;
/// The longest formula in Excel, in UTF-16 units.
const MAX_FORMULA: usize = 8_192;

const NAMESPACE: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// Excel calculates a file on load when its `calcId` is older than the engine
/// of Excel, or absent. This is the identifier of the engine of Excel 2019 and
/// later.
const CALC_PR: &str = r#"<calcPr calcId="191029"/>"#;
const FULL_CALC_PR: &str = r#"<calcPr calcId="191029" fullCalcOnLoad="1"/>"#;

/// The XML of a workbook that depends on its cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbookXml {
    /// The `sheetData` element of each sheet, in order.
    pub sheet_data: Vec<String>,
    /// The `calcPr` element for `xl/workbook.xml`. It has `fullCalcOnLoad="1"`
    /// when a formula is [`FormulaState::Cached`] or
    /// [`FormulaState::StaleUncomputed`].
    pub calc_pr: &'static str,
    /// The part `xl/sharedStrings.xml`, or `None` when no literal is text.
    pub shared_strings: Option<String>,
}

/// Excel cannot open a file with this cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteError {
    /// The cell.
    pub at: CellAddress,
    /// The problem.
    pub kind: WriteErrorKind,
}

/// A problem with a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteErrorKind {
    /// The text is longer than 32,767 UTF-16 units.
    TextTooLong,
    /// The formula is longer than 8,192 UTF-16 units.
    FormulaTooLong,
    /// The formula has no text.
    EmptyFormula,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = &self.at;
        match self.kind {
            WriteErrorKind::TextTooLong => write!(
                f,
                "The text of cell {at} is longer than the Excel limit of {MAX_TEXT} characters"
            ),
            WriteErrorKind::FormulaTooLong => write!(
                f,
                "The formula of cell {at} is longer than the Excel limit of {MAX_FORMULA} characters"
            ),
            WriteErrorKind::EmptyFormula => write!(f, "The formula of cell {at} has no text"),
        }
    }
}

impl std::error::Error for WriteError {}

impl WorkbookXml {
    /// Writes the cells of a workbook.
    ///
    /// # Errors
    ///
    /// Fails on the first cell that Excel cannot open.
    pub fn write(workbook: &Workbook) -> Result<Self, WriteError> {
        let mut strings = SharedStrings::default();
        let mut calculate_on_load = false;
        let mut sheet_data = Vec::new();
        for sheet in workbook.sheets() {
            calculate_on_load |= sheet.cells.values().any(needs_calculation);
            sheet_data.push(write_sheet(sheet, &mut strings)?);
        }
        Ok(Self {
            sheet_data,
            calc_pr: if calculate_on_load {
                FULL_CALC_PR
            } else {
                CALC_PR
            },
            shared_strings: strings.into_part(),
        })
    }
}

fn needs_calculation(cell: &Cell) -> bool {
    match &cell.content {
        None | Some(CellContent::Literal(_)) => false,
        Some(CellContent::Formula { state, .. }) => match state {
            FormulaState::Evaluated(_) => false,
            FormulaState::Cached(_) | FormulaState::StaleUncomputed => true,
        },
    }
}

fn write_sheet<'a>(
    sheet: &'a Sheet,
    strings: &mut SharedStrings<'a>,
) -> Result<String, WriteError> {
    let mut out = String::from("<sheetData>");
    let mut open_row = None;
    for (&pos, cell) in &sheet.cells {
        if open_row != Some(pos.row()) {
            if open_row.is_some() {
                out.push_str("</row>");
            }
            open_row = Some(pos.row());
            out.push_str(&format!(r#"<row r="{}">"#, pos.row() + 1));
        }
        write_cell(&mut out, pos, cell, strings).map_err(|kind| WriteError {
            at: CellAddress::new(sheet.name(), pos),
            kind,
        })?;
    }
    if open_row.is_some() {
        out.push_str("</row>");
    }
    out.push_str("</sheetData>");
    Ok(out)
}

fn write_cell<'a>(
    out: &mut String,
    pos: CellPos,
    cell: &'a Cell,
    strings: &mut SharedStrings<'a>,
) -> Result<(), WriteErrorKind> {
    out.push_str(&format!(r#"<c r="{pos}""#));
    if let Some(style) = cell.style {
        out.push_str(&format!(r#" s="{style}""#));
    }
    let (kind, formula, value) = match &cell.content {
        None => {
            out.push_str("/>");
            return Ok(());
        }
        Some(CellContent::Literal(CellValue::Text(text))) => {
            let index = strings.index(checked_text(text)?);
            ("s", None, Some(index.to_string()))
        }
        Some(CellContent::Literal(value)) => (value_type(value), None, Some(value_text(value)?)),
        Some(CellContent::Formula { expr, state }) => match state {
            FormulaState::Evaluated(value) | FormulaState::Cached(value) => {
                (value_type(value), Some(expr), Some(value_text(value)?))
            }
            FormulaState::StaleUncomputed => ("", Some(expr), None),
        },
    };
    if !kind.is_empty() {
        out.push_str(&format!(r#" t="{kind}""#));
    }
    out.push('>');
    if let Some(expr) = formula {
        push_xstring_element(out, "f", checked_formula(expr)?);
    }
    if let Some(value) = value {
        push_xstring_element(out, "v", &value);
    }
    out.push_str("</c>");
    Ok(())
}

/// The `t` attribute. A cell with no `t` holds a number.
fn value_type(value: &CellValue) -> &'static str {
    match value {
        CellValue::Number(_) => "",
        CellValue::Text(_) => "str",
        CellValue::Bool(_) => "b",
        CellValue::Error(_) => "e",
    }
}

fn value_text(value: &CellValue) -> Result<String, WriteErrorKind> {
    Ok(match value {
        CellValue::Number(number) => shortest_decimal(number.get()),
        CellValue::Text(text) => checked_text(text)?.to_owned(),
        CellValue::Bool(value) => u8::from(*value).to_string(),
        CellValue::Error(error) => error.as_str().to_owned(),
    })
}

fn shortest_decimal(value: f64) -> String {
    if value == 0.0 || (1e-5..1e16).contains(&value.abs()) {
        value.to_string()
    } else {
        format!("{value:E}")
    }
}

fn checked_text(text: &str) -> Result<&str, WriteErrorKind> {
    if text.encode_utf16().count() > MAX_TEXT {
        return Err(WriteErrorKind::TextTooLong);
    }
    Ok(text)
}

fn checked_formula(expr: &str) -> Result<&str, WriteErrorKind> {
    let expr = stored_form(expr);
    if expr.trim().is_empty() {
        return Err(WriteErrorKind::EmptyFormula);
    }
    if expr.encode_utf16().count() > MAX_FORMULA {
        return Err(WriteErrorKind::FormulaTooLong);
    }
    Ok(expr)
}

#[derive(Default)]
struct SharedStrings<'a> {
    items: Vec<&'a str>,
    indexes: HashMap<&'a str, usize>,
    uses: usize,
}

impl<'a> SharedStrings<'a> {
    fn index(&mut self, text: &'a str) -> usize {
        self.uses += 1;
        *self.indexes.entry(text).or_insert_with(|| {
            self.items.push(text);
            self.items.len() - 1
        })
    }

    fn into_part(self) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        let mut out = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <sst xmlns=\"{NAMESPACE}\" count=\"{}\" uniqueCount=\"{}\">",
            self.uses,
            self.items.len(),
        );
        for item in self.items {
            out.push_str("<si>");
            push_xstring_element(&mut out, "t", item);
            out.push_str("</si>");
        }
        out.push_str("</sst>");
        Some(out)
    }
}

fn push_xstring_element(out: &mut String, name: &str, text: &str) {
    out.push('<');
    out.push_str(name);
    if text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace) {
        out.push_str(r#" xml:space="preserve""#);
    }
    out.push('>');
    for (at, c) in text.char_indices() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '_' if is_escape(text.get(at..).unwrap_or_default()) => out.push_str("_x005F_"),
            '\t' | '\n' => out.push(c),
            '\0'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => {
                out.push_str(&format!("_x{:04X}_", u32::from(c)));
            }
            _ => out.push(c),
        }
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

/// Reports whether Excel reads the start of `text` as an escape of one
/// character, for example `_x000D_`.
fn is_escape(text: &str) -> bool {
    text.strip_prefix("_x").is_some_and(|rest| {
        rest.as_bytes().get(4) == Some(&b'_')
            && rest.bytes().take(4).all(|digit| digit.is_ascii_hexdigit())
    })
}
