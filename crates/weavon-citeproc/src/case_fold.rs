//! Full Unicode case folding, packed in `weavon_data::cold::CITEPROC_CASE_FOLD`.

use crate::gather::Put as _;
use std::sync::OnceLock;

/// The full case fold of a text, as `Data.Text.toCaseFold` gives it. Each
/// character folds alone: a final sigma folds as each other sigma.
pub(crate) fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
            continue;
        }
        let code = u32::from(c);
        if (0x13A0..=0x13F5).contains(&code) {
            out.push(c);
            continue;
        }
        let table = table();
        let index = table.binary_search_by_key(&code, |&(k, _)| k);
        match index.ok().and_then(|index| table.get(index)) {
            Some(&(_, s)) => out.push_str(s),
            None => out.extend(c.to_lowercase()),
        }
    }
    out
}

#[inline(never)]
fn table() -> &'static [(u32, &'static str)] {
    static TABLE: OnceLock<Vec<(u32, &'static str)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut entries = Vec::new();
        for line in weavon_data::cold::get(weavon_data::cold::CITEPROC_CASE_FOLD).lines() {
            if let Some((hex, val)) = line.split_once('\t')
                && let Ok(code) = u32::from_str_radix(hex, 16)
            {
                entries.put((code, val));
            }
        }
        entries
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_table_matches_pre_pack_fingerprint() {
        let entries = table();
        assert!(entries.windows(2).all(|pair| pair[0].0 < pair[1].0));
        let mut all: Vec<(u32, String)> = entries
            .iter()
            .map(|&(k, v)| (k, v.to_owned()))
            .chain((0x13A0u32..=0x13F5).filter_map(|c| Some((c, char::from_u32(c)?.to_string()))))
            .collect();
        all.sort_by_key(|&(k, _)| k);
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        for (code, expected) in &all {
            let c = char::from_u32(*code).expect("valid scalar");
            assert_eq!(fold(&c.to_string()), *expected);
            for byte in code.to_le_bytes().into_iter().chain([0xFF]) {
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
            for byte in expected.bytes().chain([0xFF]) {
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(fp, 0x205e_7a00_4d71_e356);
        assert_eq!(fold("ABC"), "abc");
        assert_eq!(fold("\u{00DF}"), "ss");
    }
}
