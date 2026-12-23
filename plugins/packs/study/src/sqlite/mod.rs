//! The part of the `SQLite` database format that an Anki collection uses. The
//! reader gives the rows of a table by name. The writer makes a database with
//! ordinary tables.
//!
//! The format is at <https://sqlite.org/fileformat2.html>.

mod read;
mod schema;
mod write;

pub(crate) use read::{Database, Table};
pub(crate) use write::{Put, Writer};

const MAGIC: &[u8; 16] = b"SQLite format 3\0";
const FILE_HEADER_LEN: usize = 100;

const INDEX_INTERIOR: u8 = 0x02;
const TABLE_INTERIOR: u8 = 0x05;
const INDEX_LEAF: u8 = 0x0A;
const TABLE_LEAF: u8 = 0x0D;

/// The largest payload that a leaf cell of a table keeps in its page.
const fn table_leaf_max(usable: usize) -> usize {
    usable - 35
}

/// The bytes that a cell keeps in its page when its payload of `len` bytes
/// is larger than `max`. The other bytes are in overflow pages.
const fn local_len(usable: usize, max: usize, len: usize) -> usize {
    if len <= max {
        return len;
    }
    let min = (usable - 12) * 32 / 255 - 23;
    let local = min + (len - min) % (usable - 4);
    if local <= max { local } else { min }
}
