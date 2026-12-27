//! Single property modifiers. Each one has a code and an operand, and
//! changes one property of a paragraph, of a run, or of a table row.

use weavon_plugin_sdk::proceed;

use crate::bytes::{Cursor, index, slice, u16_at, u32_at};

/// The codes of MS-DOC section 2.6 that the reader uses.
pub(super) mod code {
    pub(in crate::doc) const DELETED: u16 = 0x0800;
    pub(in crate::doc) const BOLD: u16 = 0x0835;
    pub(in crate::doc) const ITALIC: u16 = 0x0836;
    pub(in crate::doc) const STRIKE: u16 = 0x0837;
    pub(in crate::doc) const HIDDEN: u16 = 0x083C;
    pub(in crate::doc) const SPECIAL: u16 = 0x0855;
    pub(in crate::doc) const IN_TABLE: u16 = 0x2416;
    pub(in crate::doc) const ROW_END: u16 = 0x2417;
    pub(in crate::doc) const INNER_CELL: u16 = 0x244B;
    pub(in crate::doc) const INNER_ROW_END: u16 = 0x244C;
    pub(in crate::doc) const LIST_LEVEL: u16 = 0x260A;
    pub(in crate::doc) const PLAIN: u16 = 0x2A33;
    pub(in crate::doc) const UNDERLINE: u16 = 0x2A3E;
    pub(in crate::doc) const SCRIPT: u16 = 0x2A48;
    pub(in crate::doc) const DOUBLE_STRIKE: u16 = 0x2A53;
    pub(in crate::doc) const HEADER_ROW: u16 = 0x3404;
    pub(in crate::doc) const PARAGRAPH_STYLE: u16 = 0x4600;
    pub(in crate::doc) const LIST: u16 = 0x460B;
    pub(in crate::doc) const CHARACTER_STYLE: u16 = 0x4A30;
    pub(in crate::doc) const FONT: u16 = 0x4A4F;
    pub(in crate::doc) const MERGE_CELLS: u16 = 0x5624;
    pub(in crate::doc) const SPLIT_CELLS: u16 = 0x5625;
    pub(in crate::doc) const MORE_SPRMS: u16 = 0x6646;
    pub(in crate::doc) const TABLE_DEPTH: u16 = 0x6649;
    pub(in crate::doc) const TABLE_DEPTH_CHANGE: u16 = 0x664A;
    pub(in crate::doc) const SYMBOL: u16 = 0x6A09;
    pub(in crate::doc) const TABLE_LOOK: u16 = 0x740A;
    pub(in crate::doc) const TAB_STOPS: u16 = 0xC615;
    pub(in crate::doc) const VERTICAL_MERGE: u16 = 0xD62B;
    pub(in crate::doc) const TABLE_DEFINITION: u16 = 0xD608;
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Sprm<'a> {
    pub(super) code: u16,
    pub(super) operand: &'a [u8],
}

impl Sprm<'_> {
    pub(super) fn u8(&self) -> u8 {
        self.operand.first().copied().unwrap_or_default()
    }

    pub(super) fn u16(&self) -> u16 {
        u16_at(self.operand, 0).unwrap_or_default()
    }

    pub(super) fn u32(&self) -> u32 {
        u32_at(self.operand, 0).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Sprms<'a>(Cursor<'a>);

impl<'a> Sprms<'a> {
    /// The modifiers of `grpprl`, or none of them when the run does not have the fuel to
    /// apply them.
    pub(super) fn new(grpprl: &'a [u8]) -> Self {
        const UNITS_PER_BYTE: u64 = 60;
        let has_fuel = grpprl.is_empty() || proceed(grpprl.len() as u64 * UNITS_PER_BYTE);
        Sprms(Cursor(if has_fuel { grpprl } else { &[] }))
    }
}

impl<'a> Iterator for Sprms<'a> {
    type Item = Sprm<'a>;

    fn next(&mut self) -> Option<Sprm<'a>> {
        let cursor = &mut self.0;
        let code = cursor.u16()?;
        let len = match code >> 13 {
            0 | 1 => 1,
            2 | 4 | 5 => 2,
            3 => 4,
            7 => 3,
            _ if code == code::TABLE_DEFINITION => usize::from(cursor.u16()?).checked_sub(1)?,
            _ => match cursor.u8()? {
                u8::MAX if code == code::TAB_STOPS => tab_stops_len(cursor.0)?,
                len => len.into(),
            },
        };
        let operand = cursor.take(len)?;
        Some(Sprm { code, operand })
    }
}

/// The size of a `PChgTabsOperand` that does not fit in the size byte. It
/// has a list of deleted tab stops and a list of added tab stops.
fn tab_stops_len(operand: &[u8]) -> Option<usize> {
    let deleted = 1 + usize::from(*operand.first()?) * 4;
    Some(deleted + 1 + usize::from(*operand.get(deleted)?) * 3)
}

/// Returns the modifiers of the `PrcData` structure at `offset` of the
/// `Data` stream. A large paragraph has its modifiers there.
pub(super) fn from_data(data: &[u8], offset: u32) -> &[u8] {
    let at = index(offset);
    u16_at(data, at)
        .and_then(|len| slice(data, at.checked_add(2)?, len.into()))
        .unwrap_or_default()
}
