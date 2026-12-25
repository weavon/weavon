//! Reads the collation columns that the build script packs.

use weavon_ast::SortCold as _;

use super::{Element, Node, Table, child_key};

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
    lengths: Column<'a>,
    starts: Column<'a>,
    tails: Column<'a>,
    /// The first level of a single element, as a difference.
    primary: Column<'a>,
    /// The first level of each element of a longer list.
    expanded: Column<'a>,
    secondary: Column<'a>,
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
            lengths: Column::take_column(data)?,
            starts: Column::take_column(data)?,
            tails: Column::take_column(data)?,
            primary: Column::take_column(data)?,
            expanded: Column::take_column(data)?,
            secondary: Column::take_column(data)?,
            tertiary: Column::take_column(data)?,
            prev_start: 0,
            prev_primary: 0,
        })
    }

    fn read(&mut self, elements: &mut Vec<Element>) -> Option<Entry> {
        let length = self.lengths.byte()?;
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

pub(super) struct Tables<'a> {
    /// One line of language tags for each tailoring.
    pub(super) tags: &'a str,
    /// The number of entries of the root table and of each tailoring.
    counts: Column<'a>,
    entries: Entries<'a>,
}

impl<'a> Tables<'a> {
    pub(super) fn read(mut data: &'a [u8]) -> Option<Self> {
        Some(Self {
            tags: std::str::from_utf8(Column::take_column(&mut data)?.0).ok()?,
            counts: Column::take_column(&mut data)?,
            entries: Entries::take(&mut data)?,
        })
    }

    /// The root table.
    pub(super) fn root(mut self) -> Option<Table> {
        let mut table = Table {
            nodes: vec![Node::default()],
            ..Table::default()
        };
        let mut sorted = false;
        for _ in 0..self.counts.varint()? {
            let entry = self.entries.read(&mut table.elements)?;
            let node = if let &[cp] = entry.sequence() {
                table
                    .children
                    .push((child_key(0, cp), table.nodes.len() as u32));
                table.nodes.push(Node::default());
                table.nodes.len() - 1
            } else {
                // The packed table has each single code point first.
                if !sorted {
                    table.children.sort_cold_by_key(|&(key, _)| key);
                    sorted = true;
                }
                table.node_of(entry.sequence())
            };
            table.nodes.get_mut(node)?.value = Some(entry.value);
        }
        if !sorted {
            table.children.sort_cold_by_key(|&(key, _)| key);
        }
        Some(table)
    }

    /// Puts the entries of the tailoring on line `index` into `table`.
    pub(super) fn apply(mut self, index: usize, table: &mut Table) -> Option<()> {
        let mut elements = Vec::new();
        for _ in 0..=index {
            for _ in 0..self.counts.varint()? {
                self.entries.read(&mut elements)?;
                elements.clear();
            }
        }
        for _ in 0..self.counts.varint()? {
            elements.clear();
            let entry = self.entries.read(&mut elements)?;
            table.tailor(entry.sequence(), &elements);
        }
        Some(())
    }
}
