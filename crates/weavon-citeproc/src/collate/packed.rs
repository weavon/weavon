//! Reads the collation columns that the build script packs.

use weavon_ast::SortCold as _;

use super::{ENDS, Element, Node, Table, Tailoring, child_key};

struct Column<'a>(&'a [u8]);

impl<'a> Column<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (&head, tail) = self.0.split_first()?;
        self.0 = tail;
        Some(head)
    }

    fn varint(&mut self) -> Option<u32> {
        let mut value = 0;
        for shift in (0..=28).step_by(7) {
            let byte = self.byte()?;
            if shift == 28 && byte > 15 {
                return None;
            }
            value |= u32::from(byte & 127) << shift;
            if byte < 128 {
                return Some(value);
            }
        }
        None
    }

    fn signed_delta(&mut self, prev: &mut u32, offset: u32) -> Option<u32> {
        let value = self.varint()?;
        if value < offset {
            return Some(0);
        }
        let delta = value - offset;
        let magnitude = i32::try_from(delta >> 1).ok()?;
        let signed = if delta & 1 == 0 {
            magnitude
        } else {
            !magnitude
        };
        *prev = prev.checked_add_signed(signed)?;
        Some(*prev)
    }

    fn take_column(data: &mut &'a [u8]) -> Option<Self> {
        let (len, rest) = data.split_first_chunk::<4>()?;
        let (head, tail) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
        *data = tail;
        Some(Self(head))
    }
}

struct Entries<'a> {
    /// The first level of each element of a longer list.
    expanded: Column<'a>,
    /// The first level of a single element, as a difference.
    primary: Column<'a>,
    starts: Column<'a>,
    tails: Column<'a>,
    secondary: Column<'a>,
    lengths: Column<'a>,
    tertiary: Column<'a>,
    prev_start: u32,
    prev_primary: u32,
}

/// A code point sequence and the range of its weights in the element list.
struct Entry {
    code_points: [u32; 7],
    count: usize,
    value: (u32, u32),
}

impl Entry {
    fn sequence(&self) -> &[u32] {
        self.code_points.get(..self.count).unwrap_or_default()
    }
}

impl<'a> Entries<'a> {
    fn take(data: &mut &'a [u8]) -> Option<Self> {
        Some(Self {
            expanded: Column::take_column(data)?,
            primary: Column::take_column(data)?,
            starts: Column::take_column(data)?,
            tails: Column::take_column(data)?,
            secondary: Column::take_column(data)?,
            lengths: Column::take_column(data)?,
            tertiary: Column::take_column(data)?,
            prev_start: 0,
            prev_primary: 0,
        })
    }

    /// The next entry of the group. It puts the weights into `elements`.
    fn read(&mut self, elements: &mut Vec<Element>) -> Option<Entry> {
        let length = self.lengths.byte().filter(|&length| length != 0)?;
        let count = usize::from(length >> 5);
        let mut code_points = [0; 7];
        code_points[0] = self.starts.signed_delta(&mut self.prev_start, 0)?;
        for cp in code_points.get_mut(1..count)? {
            *cp = self.tails.varint()?;
        }
        let start = u32::try_from(elements.len()).ok()?;
        let weights = u32::from(length & 31);
        for _ in 0..weights {
            let l1 = if weights > 1 {
                u16::from_be_bytes([self.expanded.byte()?, self.expanded.byte()?])
            } else {
                u16::try_from(self.primary.signed_delta(&mut self.prev_primary, 1)?).ok()?
            };
            let l2 = u16::try_from(self.secondary.varint()?).ok()?;
            let l3 = self.tertiary.byte()?;
            elements.push(Element::from_weights(l1, l2, l3));
        }
        Some(Entry {
            code_points,
            count,
            value: (start, weights),
        })
    }
}

/// The parts of the root table up to `last`, with the changes of `tailoring`.
pub(super) fn table(tailoring: Option<Tailoring>, last: usize) -> Option<Table> {
    let packed = include_bytes!(concat!(env!("OUT_DIR"), "/collation.lzma"));
    // The changes are the second block.
    let block = last + usize::from(last > 0 || tailoring.is_some());
    let data = weavon_data::lzma_decompress_prefix(packed, *ENDS.get(block)?)?;
    let mut data = data.as_slice();
    let mut table = Table {
        nodes: vec![Node::default()],
        ..Table::default()
    };
    let mut root = Entries::take(&mut data)?;
    let changes = Entries::take(&mut data);
    let mut sequences = Vec::new();
    loop {
        while let Some(entry) = root.read(&mut table.elements) {
            if let &[cp] = entry.sequence() {
                let node = table.nodes.len() as u32;
                table.children.push((child_key(0, cp), node));
                table.nodes.push(Node {
                    value: Some(entry.value),
                });
            } else {
                sequences.push(entry);
            }
        }
        match Entries::take(&mut data) {
            Some(entries) => root = entries,
            None => break,
        }
    }
    table.children.sort_cold_by_key(|&(key, _)| key);
    for entry in sequences {
        let node = table.node_of(entry.sequence());
        table.nodes.get_mut(node)?.value = Some(entry.value);
    }
    if let Some(Tailoring(line)) = tailoring {
        #[cfg(feature = "cjk-collations")]
        if let Some(order) = super::TAGS
            .lines()
            .nth(line)
            .and_then(super::tailor::han::order)
        {
            table.push_han_order(&order);
        }
        let mut changes = changes?;
        let mut elements = Vec::new();
        for _ in 0..line {
            while changes.read(&mut elements).is_some() {}
        }
        loop {
            elements.clear();
            let Some(entry) = changes.read(&mut elements) else {
                break;
            };
            table.tailor(entry.sequence(), &elements);
        }
    }
    Some(table)
}
