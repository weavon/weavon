use std::collections::HashSet;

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

        let name = self.opt_table(self.idx.name);
        let (Some(count), Some(storage)) = (u16_at(name, 2), u16_at(name, 4)) else {
            return Vec::new();
        };
        let count = usize::from(count);
        let storage = usize::from(storage);
        let mut out = Vec::new();
        let mut seen: HashSet<(u16, String)> = HashSet::new();
        let mut decoded_bytes = 0usize;
        for i in 0..count {
            if out.len() >= MAX_LOOKUP_NAMES || decoded_bytes >= MAX_LOOKUP_NAME_BYTES {
                break;
            }
            let r = 6 + 12 * i;
            let (Some(p), Some(e), Some(nid), Some(len), Some(off)) = (
                u16_at(name, r),
                u16_at(name, r + 2),
                u16_at(name, r + 6),
                u16_at(name, r + 8),
                u16_at(name, r + 10),
            ) else {
                break;
            };
            if !matches!(nid, 1 | 4 | 6 | 16) {
                continue;
            }
            let utf16 = match (p, e) {
                (3, 1 | 10) | (0, _) => true,
                (1, 0) => false,
                _ => continue,
            };
            let Some(bytes) = slice(name, storage + usize::from(off), usize::from(len)) else {
                continue;
            };
            if bytes.is_empty() {
                continue;
            }
            let remaining = MAX_LOOKUP_NAME_BYTES - decoded_bytes;
            if bytes.len() > remaining {
                continue;
            }
            let text: String = if utf16 {
                let units = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&pair| u16::from_be_bytes(pair));
                char::decode_utf16(units)
                    .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .collect()
            } else {
                bytes
                    .iter()
                    .map(|&b| if b < 0x80 { char::from(b) } else { '?' })
                    .collect()
            };
            decoded_bytes = decoded_bytes.saturating_add(bytes.len().max(text.len()));
            if text.is_empty() || text.len() > remaining {
                continue;
            }
            let key = (nid, text);
            if !seen.contains(&key) {
                out.push(key.clone());
                seen.insert(key);
            }
        }
        out
    }

    /// Returns the text of a `name` ID, for example the name of an axis or of
    /// a named instance. An English record has priority.
    pub fn name_string(&self, id: u16) -> Option<String> {
        let name = self.opt_table(self.idx.name);
        let count = usize::from(u16_at(name, 2)?);
        let storage = usize::from(u16_at(name, 4)?);
        let mut best: Option<(u8, &[u8], bool)> = None;
        for i in 0..count {
            let r = 6 + 12 * i;
            let (Some(p), Some(e), Some(lang), Some(nid), Some(len), Some(off)) = (
                u16_at(name, r),
                u16_at(name, r + 2),
                u16_at(name, r + 4),
                u16_at(name, r + 6),
                u16_at(name, r + 8),
                u16_at(name, r + 10),
            ) else {
                break;
            };
            if nid != id {
                continue;
            }
            let (score, utf16) = match (p, e) {
                (3, 1 | 10) if lang == 0x409 => (4, true),
                (3, 1 | 10) => (3, true),
                (0, _) => (2, true),
                (1, 0) if lang == 0 => (1, false),
                _ => continue,
            };
            let Some(bytes) = slice(name, storage + usize::from(off), usize::from(len)) else {
                continue;
            };
            if best.is_none_or(|(s, _, _)| score > s) {
                best = Some((score, bytes, utf16));
            }
        }
        let (_, bytes, utf16) = best?;
        let text: String = if utf16 {
            let units = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_be_bytes(pair));
            char::decode_utf16(units)
                .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect()
        } else {
            bytes
                .iter()
                .map(|&b| if b < 0x80 { char::from(b) } else { '?' })
                .collect()
        };
        if text.is_empty() { None } else { Some(text) }
    }
}
