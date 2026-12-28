use weavon_plugin_sdk::Failure;

use super::{FILE_HEADER_LEN, MAGIC, TABLE_INTERIOR, TABLE_LEAF, local_len, table_leaf_max};

const PAGE_LEN: usize = 4_096;
/// A cell of an interior page has a page number, the longest possible row
/// identifier, and a pointer, so this number of children always fits in a page.
const MAX_CHILDREN: usize = 256;
/// The version of `SQLite` that the header names. It is the first version
/// with the format of the `WITHOUT ROWID` tables, 3.8.2.
const LIBRARY_VERSION: u32 = 3_008_002;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Put<'a> {
    /// The value of an `INTEGER PRIMARY KEY` column.
    Null,
    Int(i64),
    Text(&'a str),
}

fn varint(value: u64) -> Vec<u8> {
    if value >> 56 != 0 {
        let mut bytes: Vec<u8> = (0..8)
            .map(|at| (value >> (8 + 7 * (7 - at))) as u8 | 0x80)
            .collect();
        bytes.push(value as u8);
        return bytes;
    }
    let bits = 64 - value.leading_zeros();
    let len = bits.div_ceil(7).max(1);
    let byte = |at: u32| (value >> (7 * at)) as u8 & 0x7F | if at == 0 { 0 } else { 0x80 };
    (0..len).rev().map(byte).collect()
}

fn record(values: &[Put<'_>]) -> Vec<u8> {
    let mut kinds = Vec::new();
    let mut body = Vec::new();
    for value in values {
        let kind = match *value {
            Put::Null => 0,
            Put::Int(0) => 8,
            Put::Int(1) => 9,
            Put::Int(value) => {
                let widths = [(1, 1), (2, 2), (3, 3), (4, 4), (6, 5), (8, 6)];
                let fits = |bytes: usize| {
                    let shift = 64 - 8 * bytes;
                    value << shift >> shift == value
                };
                let found = widths.into_iter().find(|&(bytes, _)| fits(bytes));
                let (bytes, kind) = found.unwrap_or((8, 6));
                body.extend(value.to_be_bytes().iter().skip(8 - bytes));
                kind
            }
            Put::Text(text) => {
                body.extend_from_slice(text.as_bytes());
                13 + 2 * text.len() as u64
            }
        };
        kinds.extend(varint(kind));
    }
    // The length counts its own bytes.
    let mut len = kinds.len() + 1;
    while len != kinds.len() + varint(len as u64).len() {
        len += 1;
    }
    [varint(len as u64), kinds, body].concat()
}

struct Page {
    bytes: Vec<u8>,
    head: usize,
    cells: usize,
    end: usize,
}

impl Page {
    fn new(kind: u8, head: usize) -> Self {
        let mut bytes = vec![0; PAGE_LEN];
        if let Some(byte) = bytes.get_mut(head) {
            *byte = kind;
        }
        Page {
            bytes,
            head,
            cells: 0,
            end: PAGE_LEN,
        }
    }

    fn put(&mut self, at: usize, bytes: &[u8]) {
        let place = self.bytes.get_mut(at..at + bytes.len());
        if let Some(place) = place {
            place.copy_from_slice(bytes);
        }
    }

    fn pointers(&self) -> usize {
        let is_interior = self.bytes.get(self.head) == Some(&TABLE_INTERIOR);
        self.head + if is_interior { 12 } else { 8 }
    }

    fn add(&mut self, cell: &[u8]) -> bool {
        let pointer = self.pointers() + 2 * self.cells;
        if pointer + 2 + cell.len() > self.end {
            return false;
        }
        self.end -= cell.len();
        self.put(self.end, cell);
        self.put(pointer, &(self.end as u16).to_be_bytes());
        self.cells += 1;
        true
    }

    fn finish(mut self) -> Vec<u8> {
        self.put(self.head + 3, &(self.cells as u16).to_be_bytes());
        self.put(self.head + 5, &(self.end as u16).to_be_bytes());
        self.bytes
    }
}

pub(crate) struct Writer {
    /// Page 1 has the schema, so it comes last.
    pages: Vec<Vec<u8>>,
    schema: Page,
    tables: i64,
}

impl Writer {
    pub(crate) fn new() -> Self {
        Writer {
            pages: Vec::new(),
            schema: Page::new(TABLE_LEAF, FILE_HEADER_LEN),
            tables: 0,
        }
    }

    fn push(&mut self, page: Vec<u8>) -> u32 {
        self.pages.push(page);
        self.pages.len() as u32 + 1
    }

    fn leaf_cell(&mut self, rowid: i64, values: &[Put<'_>]) -> Vec<u8> {
        let payload = record(values);
        let local = local_len(PAGE_LEN, table_leaf_max(PAGE_LEN), payload.len());
        let (start, rest) = payload.split_at(local);
        let mut cell = varint(payload.len() as u64);
        cell.extend(varint(rowid.cast_unsigned()));
        cell.extend_from_slice(start);
        // Each overflow page names the page after it, so the last is first.
        let mut next = 0_u32;
        for part in rest.chunks(PAGE_LEN - 4).rev() {
            let mut page = [&next.to_be_bytes(), part].concat();
            page.resize(PAGE_LEN, 0);
            next = self.push(page);
        }
        if next != 0 {
            cell.extend(next.to_be_bytes());
        }
        cell
    }

    pub(crate) fn table<'v>(
        &mut self,
        name: &str,
        sql: &str,
        rows: impl IntoIterator<Item = (i64, Vec<Put<'v>>)>,
    ) -> Result<(), Failure> {
        let mut leaf = Page::new(TABLE_LEAF, 0);
        let mut last = None;
        let mut level = Vec::new();
        for (rowid, values) in rows {
            if last.is_some_and(|last| last >= rowid) {
                return Err(Failure::Malformed);
            }
            let cell = self.leaf_cell(rowid, &values);
            if !leaf.add(&cell) {
                let full = std::mem::replace(&mut leaf, Page::new(TABLE_LEAF, 0));
                level.push((self.push(full.finish()), last.unwrap_or_default()));
                leaf.add(&cell);
            }
            last = Some(rowid);
        }
        level.push((self.push(leaf.finish()), last.unwrap_or_default()));
        while level.len() > 1 {
            level = self.interior(&level);
        }
        let root = level.first().map_or(0, |&(page, _)| i64::from(page));
        self.tables += 1;
        let values = [
            Put::Text("table"),
            Put::Text(name),
            Put::Text(name),
            Put::Int(root),
            Put::Text(sql),
        ];
        let cell = self.leaf_cell(self.tables, &values);
        if self.schema.add(&cell) {
            Ok(())
        } else {
            Err(Failure::Limit)
        }
    }

    /// Makes the pages above `children`, with an even number of children for
    /// each page. Only the page of an empty table can have no cell.
    fn interior(&mut self, children: &[(u32, i64)]) -> Vec<(u32, i64)> {
        let pages = children.len().div_ceil(MAX_CHILDREN);
        let mut level = Vec::new();
        for at in 0..pages {
            let part = at * children.len() / pages..(at + 1) * children.len() / pages;
            let part = children.get(part).unwrap_or_default();
            let Some((&(last, max), first)) = part.split_last() else {
                continue;
            };
            let mut page = Page::new(TABLE_INTERIOR, 0);
            for (child, rowid) in first {
                page.add(&[&child.to_be_bytes()[..], &varint(rowid.cast_unsigned())].concat());
            }
            page.put(8, &last.to_be_bytes());
            level.push((self.push(page.finish()), max));
        }
        level
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        let count = self.pages.len() as u32 + 1;
        self.schema.put(0, MAGIC);
        self.schema.put(16, &(PAGE_LEN as u16).to_be_bytes());
        // The rollback journal, no reserved bytes, and the fixed fractions.
        self.schema.put(18, &[1, 1, 0, 64, 32, 32]);
        let numbers = [
            (24, 1),
            (28, count),
            (40, 1),
            (44, 4),
            (56, 1),
            (92, 1),
            (96, LIBRARY_VERSION),
        ];
        for (at, number) in numbers {
            self.schema.put(at, &u32::to_be_bytes(number));
        }
        let mut file = self.schema.finish();
        for page in self.pages {
            file.extend(page);
        }
        file
    }
}
