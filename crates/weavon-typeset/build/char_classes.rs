use std::io;

use super::hyphen::{Encoder, trie::Model};

/// The binary logarithm of the slots of the model.
pub(crate) const SIZE: u32 = 10;

/// The code points of each table of `cold_tables::class`. A code point has the
/// number of its table in the upper 8 bits.
#[derive(Default)]
pub(crate) struct CharClasses {
    pub(crate) tables: Vec<String>,
    runs: Vec<(u32, u32, u8)>,
}

impl CharClasses {
    pub(crate) fn add(&mut self, table: &str, class: u8, points: &str) -> io::Result<()> {
        let number = self.tables.iter().position(|name| name == table);
        let number = number.unwrap_or_else(|| {
            self.tables.push(table.to_owned());
            self.tables.len() - 1
        });
        let key = |text| u32::from_str_radix(text, 16).map(|code| code | (number as u32) << 24);
        for range in points.split_whitespace() {
            let (start, end) = range.split_once('-').unwrap_or((range, range));
            let start = key(start).map_err(io::Error::other)?;
            let end = key(end).map_err(io::Error::other)?;
            self.runs.push((start, end, class));
        }
        Ok(())
    }

    /// Packs the added code points as the distance from the end of the range
    /// before, the length, and the class of each range. A distance of 0 is the end.
    pub(crate) fn pack(&mut self) -> io::Result<Vec<u8>> {
        self.runs.sort_unstable();
        let mut model = Model::new(Encoder::new(), SIZE);
        let mut previous_end = 0;
        for (start, end, class) in self.runs.drain(..) {
            if start <= previous_end || end < start {
                return Err(io::Error::other(format!("Invalid code points {start:X}")));
            }
            model.number(0, start - previous_end);
            model.number(1, end - start);
            model.number(2, class.into());
            previous_end = end;
        }
        model.number(0, 0);
        Ok(model.coder.finish())
    }
}
