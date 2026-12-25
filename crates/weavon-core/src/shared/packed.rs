//! Packed string tables: `tools/rust_pack.py` writes them.
//!
//! A packed table keeps all its strings in one `&str` constant, the text of
//! the table. Each string of a row is a [`Span`] of that text. The rows hold
//! no pointers, so the loader does not rebase them at start.

/// A string of a packed table: its start and end byte offsets in the text of the table.
pub(super) type Span = (u16, u16);

/// Returns the string of `span` in `text`.
///
/// The tests of each table check that each span is a valid range of its text.
pub(super) fn text(text: &'static str, (start, end): Span) -> &'static str {
    text.get(usize::from(start)..usize::from(end))
        .unwrap_or_default()
}

/// Reads counts, varints, and byte slices from build-packed cold blobs.
pub(super) struct Reader<'a>(pub(super) &'a [u8]);

impl<'a> Reader<'a> {
    pub(super) fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }

    pub(super) fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(head)
    }

    pub(super) fn count(&mut self) -> Option<usize> {
        let (head, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        usize::try_from(u32::from_le_bytes(*head)).ok()
    }

    pub(super) fn varint(&mut self) -> Option<u32> {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let byte = self.byte()?;
            value |= u32::from(byte & 0x7F).checked_shl(shift)?;
            if byte < 0x80 {
                return Some(value);
            }
        }
        None
    }

    pub(super) fn char(&mut self) -> Option<char> {
        char::from_u32(self.varint()?)
    }
}

/// Returns `true` when `target` is in a sorted ASCII front-coded table where
/// each entry starts with `0x80 | prefix_len` followed by ASCII suffix bytes.
#[inline(never)]
pub(super) fn front_coded_contains(table: &[u8], target: &str, ignore_ascii_case: bool) -> bool {
    let target = target.as_bytes();
    if target.is_empty() || target.len() > 64 {
        return false;
    }
    let first = if ignore_ascii_case {
        target[0].to_ascii_lowercase()
    } else {
        target[0]
    };
    let mut cur = [0u8; 64];
    let mut i = 0;
    let mut in_bucket = false;
    while i < table.len() {
        let prefix = usize::from(table[i] & 0x7F);
        i += 1;
        if prefix == 0 {
            if in_bucket {
                return false;
            }
            let Some(&lead) = table.get(i) else {
                return false;
            };
            if lead > first {
                return false;
            }
            if lead < first {
                while i < table.len() && table[i] != 0x80 {
                    i += 1;
                }
                continue;
            }
            in_bucket = true;
        }
        let mut len = prefix;
        while i < table.len() && table[i] < 0x80 {
            if len < cur.len() {
                cur[len] = table[i];
                len += 1;
            }
            i += 1;
        }
        let entry = &cur[..len];
        let ord = if ignore_ascii_case {
            entry
                .iter()
                .copied()
                .cmp(target.iter().map(u8::to_ascii_lowercase))
        } else {
            entry.cmp(target)
        };
        match ord {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Greater => return false,
            std::cmp::Ordering::Less => {}
        }
    }
    false
}

/// Decodes every entry of a front-coded ASCII table for tests.
#[cfg(test)]
pub(super) fn front_coded_entries(table: &[u8]) -> Vec<String> {
    let mut entries = Vec::new();
    let mut cur = Vec::new();
    let mut i = 0;
    while i < table.len() {
        let prefix = usize::from(table[i] & 0x7F);
        i += 1;
        cur.truncate(prefix);
        while i < table.len() && table[i] < 0x80 {
            cur.push(table[i]);
            i += 1;
        }
        entries.push(String::from_utf8(cur.clone()).expect("ASCII entry"));
    }
    entries
}

/// FNV-1a 64 over each field of each row, in order, with 0xFF after each field.
///
/// The tests compare it with the fingerprint of the table before it was packed.
#[cfg(test)]
pub(super) fn fingerprint<'a>(fields: impl IntoIterator<Item = &'a str>) -> u64 {
    let mut value: u64 = 0xcbf2_9ce4_8422_2325;
    for field in fields {
        for byte in field.bytes().chain([0xFF]) {
            value = (value ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    value
}

/// Checks that each span of a table is a range of its text with whole characters.
#[cfg(test)]
pub(super) fn assert_valid(text: &str, spans: impl IntoIterator<Item = Span>) {
    for (start, end) in spans {
        assert!(
            text.get(usize::from(start)..usize::from(end)).is_some(),
            "span {start}..{end}"
        );
    }
}
