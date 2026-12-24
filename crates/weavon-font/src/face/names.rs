use super::Face;
use crate::reader::{slice, u16_at};

impl<'a> Face<'a> {
    /// Returns the PostScript name (`name` ID 6).
    pub fn postscript_name(&self) -> Option<String> {
        self.name_string(6)
    }

    /// Returns the family name (`name` ID 16, else ID 1).
    pub fn family_name(&self) -> Option<String> {
        self.name_string(16).or_else(|| self.name_string(1))
    }

    /// Returns the legacy family name (`name` ID 1).
    pub fn legacy_family_name(&self) -> Option<String> {
        self.name_string(1)
    }

    /// Returns the full font name (`name` ID 4).
    pub fn full_name(&self) -> Option<String> {
        self.name_string(4)
    }

    /// Returns all decodable names of `name` IDs 16, 1, 4, and 6 across
    /// Unicode and Mac Roman records (for example English and localized family
    /// names in a font collection).
    pub fn lookup_names(&self) -> Vec<(u16, String)> {
        const MAX_LOOKUP_NAMES: usize = 64;
        const MAX_LOOKUP_NAME_BYTES: usize = 64 * 1024;

        let mut out: Vec<(u16, String)> = Vec::new();
        let mut decoded_bytes = 0usize;
        for record in self.name_records() {
            if out.len() >= MAX_LOOKUP_NAMES || decoded_bytes >= MAX_LOOKUP_NAME_BYTES {
                break;
            }
            let (Some(encoding), 1 | 4 | 6 | 16) = (record.encoding, record.id) else {
                continue;
            };
            let remaining = MAX_LOOKUP_NAME_BYTES - decoded_bytes;
            let bytes = record
                .bytes
                .filter(|bytes| (1..=remaining).contains(&bytes.len()));
            let Some(bytes) = bytes else { continue };
            let text = encoding.decode(bytes);
            decoded_bytes = decoded_bytes.saturating_add(bytes.len().max(text.len()));
            if text.is_empty() || text.len() > remaining {
                continue;
            }
            let name = (record.id, text);
            if !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }

    /// Returns the text of a `name` ID, for example the name of an axis or of
    /// a named instance. An English record has priority.
    pub fn name_string(&self, id: u16) -> Option<String> {
        let mut best: Option<(u8, Encoding, &[u8])> = None;
        for record in self.name_records().filter(|record| record.id == id) {
            let (score, encoding) = match (record.platform, record.encoding) {
                (3, Some(encoding)) if record.language == 0x409 => (4, encoding),
                (3, Some(encoding)) => (3, encoding),
                (0, Some(encoding)) => (2, encoding),
                (1, Some(encoding)) if record.language == 0 => (1, encoding),
                _ => continue,
            };
            if let Some(bytes) = record.bytes
                && best.is_none_or(|(best, ..)| score > best)
            {
                best = Some((score, encoding, bytes));
            }
        }
        let (_, encoding, bytes) = best?;
        Some(encoding.decode(bytes)).filter(|text| !text.is_empty())
    }

    /// Returns the complete records of the `name` table.
    fn name_records(&self) -> impl Iterator<Item = NameRecord<'a>> + use<'a> {
        let name = self.opt_table(self.idx.name);
        let header = u16_at(name, 2).zip(u16_at(name, 4));
        let (count, storage) = header.unwrap_or_default();
        (0..usize::from(count)).map_while(move |index| {
            let record = slice(name, 6 + 12 * index, 12)?;
            let field = |at: usize| u16_at(record, at);
            let platform = field(0)?;
            let start = usize::from(storage) + usize::from(field(10)?);
            Some(NameRecord {
                platform,
                encoding: match (platform, field(2)?) {
                    (3, 1 | 10) | (0, _) => Some(Encoding::Utf16),
                    (1, 0) => Some(Encoding::MacRoman),
                    _ => None,
                },
                language: field(4)?,
                id: field(6)?,
                bytes: slice(name, start, usize::from(field(8)?)),
            })
        })
    }
}

struct NameRecord<'a> {
    platform: u16,
    /// The encoding of the text, or `None` for an encoding that the reader
    /// does not know.
    encoding: Option<Encoding>,
    language: u16,
    id: u16,
    /// The text, or `None` when the record points outside the table.
    bytes: Option<&'a [u8]>,
}

#[derive(Clone, Copy)]
enum Encoding {
    Utf16,
    MacRoman,
}

impl Encoding {
    fn decode(self, bytes: &[u8]) -> String {
        match self {
            Self::Utf16 => {
                let pairs = bytes.as_chunks::<2>().0;
                let units = pairs.iter().map(|&pair| u16::from_be_bytes(pair));
                char::decode_utf16(units)
                    .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .collect()
            }
            Self::MacRoman => bytes
                .iter()
                .map(|&b| if b < 0x80 { char::from(b) } else { '?' })
                .collect(),
        }
    }
}
