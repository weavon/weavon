use std::borrow::Cow;

use weavon_plugin_kit::work::{Work, can_hold, check_fuel};
use weavon_plugin_sdk::{Failure, has_room};

use crate::grow;

use super::schema::{self, Columns};
use super::{
    FILE_HEADER_LEN, INDEX_INTERIOR, INDEX_LEAF, MAGIC, TABLE_INTERIOR, TABLE_LEAF, local_len,
    table_leaf_max,
};

type Result<T> = std::result::Result<T, Failure>;

/// The largest number of pages from the root of a table to a leaf. A page
/// has two cells or more, so a file cannot need more.
const MAX_LEVELS: usize = 32;
/// A table of Anki has 18 columns or less.
pub(super) const MAX_COLUMNS: usize = 64;
const MAX_OBJECTS: usize = 1 << 10;
const MAX_SCHEMA_BYTES: usize = 32 << 10;
const MAX_STATEMENT_BYTES: usize = 4 << 10;

const UNITS_PER_PAGE: u64 = 700;
/// The measured fuel of a row with no value, and of each byte of its header.
const UNITS_PER_ROW: u64 = 200;
const UNITS_PER_HEADER_BYTE: u64 = 50;
/// The measured fuel to scan one byte of a long record.
const UNITS_PER_OVERFLOW_BYTE: u64 = 6;
/// The measured fuel to read a byte of a text and to find its fields.
const UNITS_PER_ASCII_BYTE: u64 = 16;
const UNITS_PER_UTF8_BYTE: u64 = 34;
const UNITS_PER_UTF16_BYTE: u64 = 74;
/// The measured fuel for each byte of a text that is not UTF-8.
const UNITS_PER_WRONG_BYTE: u64 = 150;
/// The largest number of UTF-8 bytes for one unit of UTF-16 and for one wrong byte.
const MAX_CHAR: usize = 3;
/// The new text doubles its memory when it is full.
const MEMORY_PER_WRONG_BYTE: usize = 2 * MAX_CHAR + 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

pub(crate) struct Database<'a> {
    bytes: &'a [u8],
    page_len: usize,
    /// The bytes of a page that hold data. The other bytes are at the end.
    usable: usize,
    encoding: Encoding,
    work: Work,
}

pub(crate) struct Table {
    root: u32,
    columns: Columns,
}

impl Table {
    pub(crate) fn column(&self, name: &str) -> Result<usize> {
        let mut names = self.columns.names.iter();
        names
            .position(|column| column.eq_ignore_ascii_case(name))
            .ok_or(Failure::Malformed)
    }
}

fn spend(left: &mut usize, count: usize) -> Result<()> {
    *left = left.checked_sub(count).ok_or(Failure::Limit)?;
    Ok(())
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N]> {
    let bytes = bytes.get(at..).and_then(<[u8]>::first_chunk);
    bytes.copied().ok_or(Failure::Malformed)
}

fn u16_at(bytes: &[u8], at: usize) -> Result<usize> {
    array(bytes, at).map(|bytes| usize::from(u16::from_be_bytes(bytes)))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    array(bytes, at).map(u32::from_be_bytes)
}

#[inline]
fn varint(bytes: &[u8], at: &mut usize) -> Result<u64> {
    if let Some(&byte) = bytes.get(*at)
        && byte < 0x80
    {
        *at += 1;
        return Ok(byte.into());
    }
    long_varint(bytes, at)
}

#[inline(never)]
fn long_varint(bytes: &[u8], at: &mut usize) -> Result<u64> {
    let mut value = 0;
    for count in 1..=9 {
        let byte = *bytes.get(*at).ok_or(Failure::Malformed)?;
        *at += 1;
        if count == 9 {
            return Ok(value << 8 | u64::from(byte));
        }
        value = value << 7 | u64::from(byte & 0x7F);
        if byte < 0x80 {
            break;
        }
    }
    Ok(value)
}

fn varint_len(bytes: &[u8], at: &mut usize) -> Result<usize> {
    usize::try_from(varint(bytes, at)?).map_err(|_| Failure::Malformed)
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    kind: usize,
    start: usize,
    len: usize,
}

pub(crate) struct Row<'r> {
    rowid: Option<(usize, i64)>,
    payload: &'r [u8],
    cells: &'r [Cell],
    encoding: Encoding,
    work: &'r Work,
}

impl<'r> Row<'r> {
    fn cell(&self, column: usize) -> Option<(usize, &'r [u8])> {
        let cell = self.cells.get(column)?;
        let bytes = self.payload.get(cell.start..cell.start + cell.len)?;
        Some((cell.kind, bytes))
    }

    pub(crate) fn int(&self, column: usize) -> Option<i64> {
        if let Some((alias, rowid)) = self.rowid
            && alias == column
        {
            return Some(rowid);
        }
        match self.cell(column)? {
            (8, _) => Some(0),
            (9, _) => Some(1),
            (1..=6, bytes) => {
                let sign = if bytes.first()? & 0x80 == 0 { 0 } else { -1 };
                let push = |value: i64, byte: &u8| value << 8 | i64::from(*byte);
                Some(bytes.iter().fold(sign, push))
            }
            _ => None,
        }
    }

    /// The text of a column, or no text when the value has a different type.
    pub(crate) fn text(&self, column: usize) -> Result<Option<Cow<'r, str>>> {
        let bytes = match self.cell(column) {
            Some((kind, bytes)) if kind >= 13 && kind % 2 == 1 => bytes,
            _ => return Ok(None),
        };
        let units = match self.encoding {
            Encoding::Utf8 if bytes.is_ascii() => UNITS_PER_ASCII_BYTE,
            Encoding::Utf8 => UNITS_PER_UTF8_BYTE,
            Encoding::Utf16Le | Encoding::Utf16Be => UNITS_PER_UTF16_BYTE,
        };
        self.work.spend(bytes.len(), units)?;
        let utf16 = |unit: fn([u8; 2]) -> u16| {
            let (pairs, _) = bytes.as_chunks();
            let mut text = String::new();
            if !has_room(text.try_reserve_exact(pairs.len() * MAX_CHAR)) {
                return Err(Failure::Limit);
            }
            let chars = char::decode_utf16(pairs.iter().map(|&pair| unit(pair)));
            text.extend(chars.map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)));
            Ok(Cow::Owned(text))
        };
        Ok(Some(match self.encoding {
            Encoding::Utf8 => match std::str::from_utf8(bytes) {
                Ok(text) => text.into(),
                Err(_) => {
                    self.work.spend(bytes.len(), UNITS_PER_WRONG_BYTE)?;
                    if !can_hold(bytes.len() * MEMORY_PER_WRONG_BYTE) {
                        return Err(Failure::Limit);
                    }
                    String::from_utf8_lossy(bytes)
                }
            },
            Encoding::Utf16Le => utf16(u16::from_le_bytes)?,
            Encoding::Utf16Be => utf16(u16::from_be_bytes)?,
        }))
    }
}

impl<'a> Database<'a> {
    pub(crate) fn open(bytes: &'a [u8], work: &Work) -> Result<Self> {
        if !bytes.starts_with(MAGIC) {
            return Err(Failure::Malformed);
        }
        let page_len = match u16_at(bytes, 16)? {
            1 => 1 << 16,
            len => len,
        };
        let reserved = usize::from(array::<1>(bytes, 20)?[0]);
        // The format gives these smallest sizes.
        if page_len < 512 || !page_len.is_power_of_two() || page_len - reserved < 480 {
            return Err(Failure::Malformed);
        }
        let encoding = match u32_at(bytes, 56)? {
            0 | 1 => Encoding::Utf8,
            2 => Encoding::Utf16Le,
            3 => Encoding::Utf16Be,
            _ => return Err(Failure::Malformed),
        };
        Ok(Database {
            bytes,
            page_len,
            usable: page_len - reserved,
            encoding,
            work: work.clone(),
        })
    }

    fn page(&self, number: u32) -> Result<&'a [u8]> {
        let index = (number as usize).checked_sub(1);
        let start = index.and_then(|index| index.checked_mul(self.page_len));
        let page = start.and_then(|start| self.bytes.get(start..)?.get(..self.usable));
        page.ok_or(Failure::Malformed)
    }

    pub(crate) fn table(&self, name: &str) -> Result<Option<Table>> {
        let schema = Table {
            root: 1,
            columns: Columns {
                names: Vec::new(),
                rowid: None,
                has_rowid: true,
            },
        };
        let mut found = None;
        let mut objects_left = MAX_OBJECTS;
        self.walk(&schema, MAX_SCHEMA_BYTES, &mut |row| {
            spend(&mut objects_left, 1)?;
            let is = |column: usize, text: &str| -> Result<bool> {
                let value = row.text(column)?;
                Ok(value.is_some_and(|value| value.eq_ignore_ascii_case(text)))
            };
            if found.is_none() && is(0, "table")? && is(1, name)? {
                let root = row.int(3).and_then(|root| u32::try_from(root).ok());
                let statement = row.text(4)?.ok_or(Failure::Malformed)?;
                if statement.len() > MAX_STATEMENT_BYTES {
                    return Err(Failure::Limit);
                }
                found = Some(Table {
                    root: root.ok_or(Failure::Malformed)?,
                    columns: schema::columns(&statement)?,
                });
            }
            Ok(())
        })?;
        Ok(found)
    }

    /// Gives each row of `table` to `visit`, in the order of its key.
    pub(crate) fn rows(
        &self,
        table: &Table,
        visit: &mut dyn FnMut(&Row<'_>) -> Result<()>,
    ) -> Result<()> {
        self.walk(table, self.bytes.len(), visit)
    }

    /// The number of rows of `table`, from the heads of its pages.
    pub(crate) fn count(&self, table: &Table) -> Result<usize> {
        let mut walk = Walk::new(self, table, 0);
        let mut rows = 0;
        let mut pages = vec![table.root];
        while let Some(number) = pages.pop() {
            let page = walk.open_page(number)?;
            let head = walk.head(number, page)?;
            if head.is_interior {
                for cell in 0..head.cells {
                    let cell = u16_at(page, head.pointers + 2 * cell)?;
                    pages.push(u32_at(page, cell)?);
                }
                pages.push(u32_at(page, head.pointers - 4)?);
            }
            if head.has_rows {
                rows += head.cells;
            }
        }
        Ok(rows)
    }

    fn walk(
        &self,
        table: &Table,
        max_payload: usize,
        visit: &mut dyn FnMut(&Row<'_>) -> Result<()>,
    ) -> Result<()> {
        Walk::new(self, table, max_payload).page(table.root, 0, visit)
    }
}

struct Walk<'w, 'a> {
    db: &'w Database<'a>,
    columns: &'w Columns,
    /// The pages of the walk. A page has one parent, so a second visit is a
    /// cycle or a shared page.
    seen: Vec<bool>,
    /// The bytes that the payloads of the other cells can have together.
    payload_left: usize,
    cells: Vec<Cell>,
}

/// The head of a page of a table.
struct Head {
    is_interior: bool,
    /// The cells of a page hold rows, but not the cells of an interior page of
    /// a table with a row number.
    has_rows: bool,
    cells: usize,
    /// The place of the pointers to the cells.
    pointers: usize,
}

impl<'w, 'a> Walk<'w, 'a> {
    fn new(db: &'w Database<'a>, table: &'w Table, payload_left: usize) -> Self {
        Walk {
            db,
            columns: &table.columns,
            seen: vec![false; db.bytes.len() / db.page_len + 1],
            payload_left,
            cells: Vec::new(),
        }
    }

    fn head(&self, number: u32, page: &[u8]) -> Result<Head> {
        let head = if number == 1 { FILE_HEADER_LEN } else { 0 };
        let kind = array::<1>(page, head)?[0];
        let is_interior = match (kind, self.columns.has_rowid) {
            (TABLE_INTERIOR, true) | (INDEX_INTERIOR, false) => true,
            (TABLE_LEAF, true) | (INDEX_LEAF, false) => false,
            _ => return Err(Failure::Malformed),
        };
        Ok(Head {
            is_interior,
            has_rows: kind != TABLE_INTERIOR,
            cells: u16_at(page, head + 3)?,
            pointers: head + if is_interior { 12 } else { 8 },
        })
    }

    fn open_page(&mut self, number: u32) -> Result<&'a [u8]> {
        self.db.work.spend(1, UNITS_PER_PAGE)?;
        let page = self.db.page(number)?;
        let seen = self.seen.get_mut(number as usize);
        if std::mem::replace(seen.ok_or(Failure::Malformed)?, true) {
            return Err(Failure::Malformed);
        }
        Ok(page)
    }

    fn page(
        &mut self,
        number: u32,
        level: usize,
        visit: &mut dyn FnMut(&Row<'_>) -> Result<()>,
    ) -> Result<()> {
        if level == MAX_LEVELS {
            return Err(Failure::Malformed);
        }
        let page = self.open_page(number)?;
        let head = self.head(number, page)?;
        // Two cells cannot share bytes, so the cells together cannot be larger
        // than the page.
        let mut cell_bytes = page.len();
        for cell in 0..head.cells {
            let mut at = u16_at(page, head.pointers + 2 * cell)?;
            if head.is_interior {
                self.page(u32_at(page, at)?, level + 1, visit)?;
                at += 4;
            }
            if head.has_rows {
                spend(&mut cell_bytes, self.cell(page, at, visit)?)?;
            }
        }
        if head.is_interior {
            self.page(u32_at(page, head.pointers - 4)?, level + 1, visit)?;
        }
        Ok(())
    }

    /// Gives the length of the cell in its page, without its page numbers.
    fn cell(
        &mut self,
        page: &'a [u8],
        cell: usize,
        visit: &mut dyn FnMut(&Row<'_>) -> Result<()>,
    ) -> Result<usize> {
        let usable = self.db.usable;
        let mut at = cell;
        let len = varint_len(page, &mut at)?;
        let (rowid, max) = if self.columns.has_rowid {
            let rowid = varint(page, &mut at)?.cast_signed();
            (
                self.columns.rowid.map(|column| (column, rowid)),
                table_leaf_max(usable),
            )
        } else {
            (None, (usable - 12) * 64 / 255 - 23)
        };
        if len > self.db.bytes.len() {
            return Err(Failure::Malformed);
        }
        spend(&mut self.payload_left, len)?;
        let local = local_len(usable, max, len);
        let start = page.get(at..at + local).ok_or(Failure::Malformed)?;
        let payload = if local == len {
            Cow::Borrowed(start)
        } else {
            let first = u32_at(page, at + local)?;
            Cow::Owned(self.overflow(start, first, len)?)
        };
        self.record(&payload)?;
        visit(&Row {
            rowid,
            payload: &payload,
            cells: &self.cells,
            encoding: self.db.encoding,
            work: &self.db.work,
        })?;
        Ok(at + local - cell)
    }

    fn overflow(&mut self, start: &[u8], first: u32, len: usize) -> Result<Vec<u8>> {
        let mut payload = start.to_vec();
        let mut next = first;
        while payload.len() < len {
            let page = self.open_page(next)?;
            next = u32_at(page, 0)?;
            let content = page.get(4..).unwrap_or_default();
            let count = content.len().min(len - payload.len());
            grow(&mut payload, count, len)?;
            payload.extend_from_slice(content.get(..count).unwrap_or_default());
        }
        check_fuel(len as u64 * UNITS_PER_OVERFLOW_BYTE)?;
        Ok(payload)
    }

    fn record(&mut self, payload: &[u8]) -> Result<()> {
        self.cells.clear();
        let mut at = 0;
        let mut start = varint_len(payload, &mut at)?;
        let head = payload.get(..start).ok_or(Failure::Malformed)?;
        self.db.work.spend(1, UNITS_PER_ROW)?;
        self.db.work.spend(head.len(), UNITS_PER_HEADER_BYTE)?;
        while at < head.len() {
            let kind = varint_len(head, &mut at)?;
            let len = match kind {
                0 | 8 | 9 => 0,
                1..=4 => kind,
                5 => 6,
                6 | 7 => 8,
                10 | 11 => return Err(Failure::Malformed),
                _ => (kind - 12) / 2,
            };
            if self.cells.len() == MAX_COLUMNS {
                return Err(Failure::Limit);
            }
            self.cells.push(Cell { kind, start, len });
            if len > payload.len() - start {
                return Err(Failure::Malformed);
            }
            start += len;
        }
        Ok(())
    }
}
