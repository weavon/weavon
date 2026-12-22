use weavon_ast::Block;
use weavon_plugin_kit::doc::words;
use weavon_plugin_sdk::Failure;

use crate::bytes::{index, u16_at, u32_at, u64_at};
use crate::grid::{self, Placed, Size};
use crate::{Budget, MAX_TABLE_CELLS};

use super::Workbook;
use super::record::{Records, kind};
use super::strings::Text;

const HEADER_ROWS: usize = 1;
const MAX_MERGES: usize = 1 << 16;

enum Value {
    Shared(usize),
    Own(String),
}

struct SheetCell {
    at: (u16, u16),
    value: Value,
}

struct Merge {
    rows: (u16, u16),
    columns: (u16, u16),
}

struct Sheet<'w> {
    workbook: &'w Workbook,
    cells: Vec<SheetCell>,
    merges: Vec<Merge>,
}

pub(super) fn read(
    records: &mut Records<'_>,
    workbook: &Workbook,
    budget: &mut Budget,
) -> Result<Option<Block>, Failure> {
    let start = records.next()?.ok_or(Failure::Malformed)?;
    if start.kind != kind::BOF {
        return Err(Failure::Malformed);
    }
    let mut sheet = Sheet {
        workbook,
        cells: Vec::new(),
        merges: Vec::new(),
    };
    let mut embedded_charts = 0_usize;
    let mut formula_text_at = None;
    loop {
        let record = records.next()?.ok_or(Failure::Malformed)?;
        match record.kind {
            kind::BOF => embedded_charts += 1,
            kind::EOF if embedded_charts == 0 => break,
            kind::EOF => embedded_charts -= 1,
            _ if embedded_charts > 0 => {}
            kind::FORMULA => formula_text_at = sheet.formula(record.body)?,
            kind::STRING => {
                if let Some(at) = formula_text_at.take() {
                    let parts = records.joined(record.body)?;
                    sheet.push_text(at, Text::new(&parts).unicode()?)?;
                }
            }
            kind::LABEL => {
                let parts = records.joined(record.body)?;
                let at = position(record.body)?;
                sheet.push_text(at, Text::new(&parts).skip(6)?.unicode()?)?;
            }
            other => sheet.cell(other, record.body)?,
        }
    }
    sheet.into_table(budget)
}

fn position(body: &[u8]) -> Result<(u16, u16), Failure> {
    u16_at(body, 0)
        .zip(u16_at(body, 2))
        .ok_or(Failure::Malformed)
}

fn rk_number(rk: u32) -> f64 {
    const HUNDREDTHS: u32 = 1;
    const INTEGER: u32 = 2;
    let number = if rk & INTEGER == 0 {
        f64::from_bits(u64::from(rk & !3) << 32)
    } else {
        f64::from(rk.cast_signed() >> 2)
    };
    if rk & HUNDREDTHS == 0 {
        number
    } else {
        number / 100.0
    }
}

fn error_text(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        0x2A => "#N/A",
        _ => "#ERROR!",
    }
}

fn bool_text(value: u8) -> &'static str {
    if value == 0 { "FALSE" } else { "TRUE" }
}

impl Sheet<'_> {
    fn push(&mut self, at: (u16, u16), value: Value) -> Result<(), Failure> {
        if self.cells.len() == MAX_TABLE_CELLS {
            return Err(Failure::Limit);
        }
        self.cells.push(SheetCell { at, value });
        Ok(())
    }

    fn push_text(&mut self, at: (u16, u16), text: impl Into<String>) -> Result<(), Failure> {
        self.push(at, Value::Own(text.into()))
    }

    fn number(&mut self, at: (u16, u16), format: Option<u16>, number: f64) -> Result<(), Failure> {
        let format = format.ok_or(Failure::Malformed)?;
        self.push_text(at, self.workbook.numbers.text(format, number))
    }

    fn cell(&mut self, record: u16, body: &[u8]) -> Result<(), Failure> {
        match record {
            kind::LABEL_SST => {
                let string = u32_at(body, 6).ok_or(Failure::Malformed)?;
                self.push(position(body)?, Value::Shared(index(string)))
            }
            kind::NUMBER => {
                let bits = u64_at(body, 6).ok_or(Failure::Malformed)?;
                self.number(position(body)?, u16_at(body, 4), f64::from_bits(bits))
            }
            kind::RK => {
                let rk = u32_at(body, 6).ok_or(Failure::Malformed)?;
                self.number(position(body)?, u16_at(body, 4), rk_number(rk))
            }
            kind::MUL_RK => {
                let (row, first) = position(body)?;
                let (values, _) = body.get(4..).unwrap_or_default().as_chunks::<6>();
                for (value, column) in values.iter().zip(first..=u16::MAX) {
                    let rk = u32_at(value, 2).ok_or(Failure::Malformed)?;
                    self.number((row, column), u16_at(value, 0), rk_number(rk))?;
                }
                Ok(())
            }
            kind::BOOL_ERR => {
                let (&value, &is_error) = body.get(6).zip(body.get(7)).ok_or(Failure::Malformed)?;
                let text = if is_error == 0 {
                    bool_text(value)
                } else {
                    error_text(value)
                };
                self.push_text(position(body)?, text)
            }
            kind::MERGE_CELLS => {
                let count = u16_at(body, 0).ok_or(Failure::Malformed)?;
                let (ranges, _) = body.get(2..).unwrap_or_default().as_chunks::<8>();
                self.merges
                    .extend(ranges.iter().take(count.into()).filter_map(merge));
                if self.merges.len() > MAX_MERGES {
                    return Err(Failure::Limit);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Adds the cached value of a formula cell. A text value is in the next
    /// `String` record, so the function returns the position that the text
    /// needs.
    fn formula(&mut self, body: &[u8]) -> Result<Option<(u16, u16)>, Failure> {
        const NOT_A_NUMBER: [u8; 2] = [0xFF, 0xFF];
        const STRING: u8 = 0;
        const BOOLEAN: u8 = 1;
        const ERROR: u8 = 2;
        let at = position(body)?;
        let value = u64_at(body, 6).ok_or(Failure::Malformed)?;
        match value.to_le_bytes() {
            [STRING, .., a, b] if [a, b] == NOT_A_NUMBER => return Ok(Some(at)),
            [BOOLEAN, _, value, .., a, b] if [a, b] == NOT_A_NUMBER => {
                self.push_text(at, bool_text(value))?;
            }
            [ERROR, _, value, .., a, b] if [a, b] == NOT_A_NUMBER => {
                self.push_text(at, error_text(value))?;
            }
            [.., a, b] if [a, b] == NOT_A_NUMBER => {}
            _ => self.number(at, u16_at(body, 4), f64::from_bits(value))?,
        }
        Ok(None)
    }

    fn text<'t>(&'t self, value: &'t Value) -> Result<&'t str, Failure> {
        match value {
            Value::Own(text) => Ok(text),
            Value::Shared(string) => self
                .workbook
                .strings
                .get(*string)
                .map(|text| &**text)
                .ok_or(Failure::Malformed),
        }
    }

    fn into_table(mut self, budget: &mut Budget) -> Result<Option<Block>, Failure> {
        self.cells.sort_by_key(|cell| cell.at);
        let mut cells = Vec::new();
        for (index, cell) in self.cells.iter().enumerate() {
            let replaced = self
                .cells
                .get(index + 1)
                .is_some_and(|next| next.at == cell.at);
            let text = self.text(&cell.value)?;
            if replaced || text.trim().is_empty() {
                continue;
            }
            budget.spend_text(text.len())?;
            cells.push((cell.at, vec![Block::Plain(words(text))]));
        }
        let Some((rows, columns)) = axes(&cells) else {
            return Ok(None);
        };
        let placed = cells.into_iter().map(|(at, content)| Placed {
            row: rows.index(at.0),
            column: columns.index(at.1),
            content,
            ..Placed::default()
        });
        let mut placed: Vec<Placed> = placed.collect();
        let with_text = placed.len();
        for merge in &self.merges {
            let at = (rows.index(merge.rows.0), columns.index(merge.columns.0));
            let row_span = rows.index_after(merge.rows.1).saturating_sub(at.0);
            let col_span = columns.index_after(merge.columns.1).saturating_sub(at.1);
            if row_span == 0 || col_span == 0 {
                continue;
            }
            let found = placed
                .get(..with_text)
                .and_then(|cells| {
                    let place = |cell: &Placed| (cell.row, cell.column);
                    cells.binary_search_by_key(&at, place).ok()
                })
                .and_then(|found| placed.get_mut(found));
            match found {
                Some(cell) => (cell.row_span, cell.col_span) = (row_span, col_span),
                None => placed.push(Placed {
                    row: at.0,
                    column: at.1,
                    row_span,
                    col_span,
                    content: Vec::new(),
                }),
            }
        }
        let size = Size {
            rows: rows.len(),
            columns: columns.len(),
        };
        grid::table(size, HEADER_ROWS, placed, budget).map(Some)
    }
}

fn merge(range: &[u8; 8]) -> Option<Merge> {
    let merge = Merge {
        rows: (u16_at(range, 0)?, u16_at(range, 2)?),
        columns: (u16_at(range, 4)?, u16_at(range, 6)?),
    };
    (merge.rows.0 <= merge.rows.1 && merge.columns.0 <= merge.columns.1).then_some(merge)
}

enum Axis {
    Full(usize),
    Used(Vec<u16>),
}

impl Axis {
    fn len(&self) -> usize {
        match self {
            Axis::Full(len) => *len,
            Axis::Used(used) => used.len(),
        }
    }

    fn index(&self, at: u16) -> usize {
        match self {
            Axis::Full(len) => usize::from(at).min(*len),
            Axis::Used(used) => used.partition_point(|&used| used < at),
        }
    }

    fn index_after(&self, at: u16) -> usize {
        match self {
            Axis::Full(len) => (usize::from(at) + 1).min(*len),
            Axis::Used(used) => used.partition_point(|&used| used <= at),
        }
    }
}

fn axes(cells: &[((u16, u16), Vec<Block>)]) -> Option<(Axis, Axis)> {
    const SMALL_GRID: usize = 4_096;
    const PLACES_PER_CELL: usize = 64;
    let used = |place: fn(&(u16, u16)) -> u16| {
        let mut used: Vec<u16> = cells.iter().map(|(at, _)| place(at)).collect();
        used.sort_unstable();
        used.dedup();
        used
    };
    let last_row = cells.iter().map(|(at, _)| at.0).max()?;
    let last_column = cells.iter().map(|(at, _)| at.1).max()?;
    let full = Size {
        rows: usize::from(last_row) + 1,
        columns: usize::from(last_column) + 1,
    };
    let limit = SMALL_GRID.max(cells.len().saturating_mul(PLACES_PER_CELL));
    Some(if full.places() <= limit {
        (Axis::Full(full.rows), Axis::Full(full.columns))
    } else {
        (Axis::Used(used(|at| at.0)), Axis::Used(used(|at| at.1)))
    })
}
