//! The lists of a document. A paragraph names a list override, and the
//! override names the list with the format and the start of each level.

use std::collections::BTreeMap;

use weavon_ast::{ListNumberDelim, ListNumberStyle};
use weavon_plugin_kit::work::{Kept, push};
use weavon_plugin_sdk::proceed;

use crate::bytes::{Cursor, i32_at, index, units};
use crate::flow::{Item, Marker};

use super::fib::{Fib, Part};
use super::styles::ListPlace;

const LEVELS: usize = 9;

#[derive(Debug, Clone, Copy)]
struct Level {
    start: i32,
    marker: Option<Marker>,
}

#[derive(Debug)]
struct List {
    id: i32,
    levels: Vec<Level>,
}

#[derive(Debug, Default)]
struct Override {
    list: Option<usize>,
    starts: [Option<i32>; LEVELS],
    levels: [Option<Level>; LEVELS],
}

#[derive(Debug, Default)]
pub(super) struct Lists {
    lists: Kept<Vec<List>>,
    overrides: Vec<Override>,
    counters: Kept<BTreeMap<u32, [Option<i64>; LEVELS]>>,
}

impl Lists {
    pub(super) fn read(fib: &Fib<'_>, table: &[u8]) -> Self {
        let mut lists = Lists::default();
        // The levels of the lists are after the list structures, and the size
        // of the part does not count them.
        let place = fib.place(Part::Lists).filter(|(_, len)| *len > 0);
        if let Some((at, _)) = place {
            let bytes = table.get(at..).unwrap_or_default();
            let _: Option<()> = read_lists(bytes, &mut lists.lists);
        }
        let bytes = fib.part(table, Part::ListOverrides);
        let _: Option<()> = lists.read_overrides(bytes);
        lists
    }

    fn read_overrides(&mut self, bytes: &[u8]) -> Option<()> {
        const OVERRIDE: usize = 16;
        const OVERRIDE_LEVELS: usize = 12;
        const LEVEL_NUMBER: u32 = 0xF;
        const HAS_START: u32 = 1 << 4;
        const HAS_LEVEL: u32 = 1 << 5;
        let mut cursor = Cursor(bytes);
        let count = index(cursor.u32()?);
        let headers = cursor.take(count.checked_mul(OVERRIDE)?)?;
        let (headers, _) = headers.as_chunks::<OVERRIDE>();
        let mut numbers: Kept<BTreeMap<i32, usize>> = Kept::default();
        for (number, list) in self.lists.iter().enumerate() {
            proceed(0).then_some(())?;
            numbers.entry(list.id).or_insert(number);
        }
        for header in headers {
            proceed(0).then_some(())?;
            let item = Override {
                list: numbers.get(&i32_at(header, 0)?).copied(),
                ..Override::default()
            };
            push(&mut self.overrides, item).ok()?;
        }
        for (header, item) in headers.iter().zip(&mut self.overrides) {
            proceed(0).then_some(())?;
            cursor.u32()?;
            for _ in 0..*header.get(OVERRIDE_LEVELS)? {
                let start = cursor.u32()?.cast_signed();
                let flags = cursor.u32()?;
                let level = usize::try_from(flags & LEVEL_NUMBER).ok()?;
                if flags & HAS_LEVEL != 0 {
                    let new = read_level(&mut cursor)?;
                    *item.levels.get_mut(level)? = Some(new);
                    if flags & HAS_START != 0 {
                        *item.starts.get_mut(level)? = Some(new.start);
                    }
                } else if flags & HAS_START != 0 {
                    *item.starts.get_mut(level)? = Some(start);
                }
            }
        }
        Some(())
    }

    pub(super) fn count(&mut self, place: ListPlace) -> Option<Item> {
        const OWN_COUNTERS: u32 = 1 << 31;
        let number = usize::from(place.list).checked_sub(1)?;
        let item = self.overrides.get(number)?;
        let list = item.list?;
        let depth = usize::from(place.level);
        let level = self.lists.get(list)?.levels.get(depth);
        let level = item
            .levels
            .get(depth)
            .copied()
            .flatten()
            .or(level.copied())?;
        let start = item.starts.get(depth).copied().flatten();
        let id = if item.starts.iter().any(Option::is_some) {
            u32::from(place.list) | OWN_COUNTERS
        } else {
            u32::try_from(list).ok()?
        };
        let counters = self.counters.entry(id).or_default();
        let (counter, deeper) = counters.get_mut(depth..)?.split_first_mut()?;
        let first = i64::from(start.unwrap_or(level.start));
        let number = counter.map_or(first, |last| last.saturating_add(1));
        *counter = Some(number);
        deeper.fill(None);
        Some(Item {
            list: id,
            level: place.level,
            marker: level.marker?,
            number,
        })
    }
}

fn read_lists(bytes: &[u8], lists: &mut Vec<List>) -> Option<()> {
    const LIST: usize = 28;
    const FLAGS: usize = 26;
    const SIMPLE: u8 = 1;
    let mut cursor = Cursor(bytes);
    let count = usize::from(cursor.u16()?);
    let (headers, _) = cursor.take(count * LIST)?.as_chunks::<LIST>();
    for header in headers {
        proceed(0).then_some(())?;
        let count = if header.get(FLAGS)? & SIMPLE == 0 {
            LEVELS
        } else {
            1
        };
        let levels: Option<Vec<Level>> = (0..count).map(|_| read_level(&mut cursor)).collect();
        let list = List {
            id: i32_at(header, 0)?,
            levels: levels?,
        };
        push(lists, list).ok()?;
    }
    Some(())
}

/// Reads an `LVL` structure.
fn read_level(cursor: &mut Cursor<'_>) -> Option<Level> {
    const HEADER: usize = 28;
    const UNITS_PER_CHARACTER: u64 = 40;
    let header = cursor.take(HEADER)?;
    let format = *header.get(4)?;
    let characters = usize::from(*header.get(24)?);
    let paragraph = usize::from(*header.get(25)?);
    cursor.take(characters + paragraph)?;
    let len = usize::from(cursor.u16()?);
    let text = cursor.take(len * 2)?;
    proceed(len as u64 * UNITS_PER_CHARACTER).then_some(())?;
    Some(Level {
        start: i32_at(header, 0)?,
        marker: marker(format, text),
    })
}

/// The marker of a level from its number format and the text of its number.
/// The text has the code of a level in place of the number of that level.
fn marker(format: u8, text: &[u8]) -> Option<Marker> {
    const NO_NUMBER: u8 = 255;
    const LAST_LEVEL: u16 = 8;
    let style = match format {
        0 => ListNumberStyle::Decimal,
        1 => ListNumberStyle::UpperRoman,
        2 => ListNumberStyle::LowerRoman,
        3 => ListNumberStyle::UpperAlpha,
        4 => ListNumberStyle::LowerAlpha,
        23 => return Some(Marker::Bullet),
        NO_NUMBER => return None,
        _ => ListNumberStyle::DefaultStyle,
    };
    let text: Vec<u16> = units(text).collect();
    let number = text.iter().rposition(|&unit| unit <= LAST_LEVEL)?;
    let opens = text.first() == Some(&u16::from(b'('));
    let delim = match text.get(number + 1).copied().map(char_of) {
        Some(')') if opens => ListNumberDelim::TwoParens,
        Some(')') => ListNumberDelim::OneParen,
        Some('.') => ListNumberDelim::Period,
        _ => ListNumberDelim::DefaultDelim,
    };
    Some(Marker::Number(style, delim))
}

fn char_of(unit: u16) -> char {
    char::from_u32(unit.into()).unwrap_or(char::REPLACEMENT_CHARACTER)
}
