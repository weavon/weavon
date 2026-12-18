//! The embedded texts and their cache.

use std::io::{self, Read};
use std::sync::OnceLock;

static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/data.lzma"));

include!(concat!(env!("OUT_DIR"), "/data-index.rs"));

/// Decompresses the first zlib stream in `bytes`.
///
/// # Errors
///
/// Returns an input or output error if the decoder cannot read the stream.
pub fn inflate_zlib(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(bytes).read_to_end(&mut data)?;
    Ok(data)
}

/// Returns the text at `slot`, or an empty string if the slot is invalid.
pub(crate) fn text(slot: usize) -> &'static str {
    static CACHE: OnceLock<Box<[OnceLock<String>]>> = OnceLock::new();
    let Some(&end) = SLOTS.get(slot) else {
        return "";
    };
    let group = GROUPS.partition_point(|&(_, _, _, end_slot)| usize::from(end_slot) <= slot);
    let group_first_slot = group
        .checked_sub(1)
        .and_then(|prev| GROUPS.get(prev))
        .map_or(0, |&(_, _, _, end_slot)| usize::from(end_slot));
    let start = if slot == group_first_slot {
        0
    } else {
        SLOTS.get(slot - 1).copied().unwrap_or(0)
    };
    let cache = CACHE.get_or_init(|| (0..GROUPS.len()).map(|_| OnceLock::new()).collect());
    let load = || {
        let &(first, last, len, _) = GROUPS.get(group)?;
        let cell = cache.get(group)?;
        let text = cell.get_or_init(|| {
            BLOB.get(first as usize..last as usize)
                .and_then(|stream| crate::lzma_decompress_prefix(stream, len as usize))
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .unwrap_or_default()
        });
        text.get(start as usize..end as usize)
    };
    load().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_file_decompresses_to_its_source() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
        let private = [
            ("babel_aliases.tsv", BABEL_ALIASES),
            ("csl/locales.tsv", CSL_LOCALES),
            ("csl/weavon-author-date.csl", CSL_STYLE),
        ];
        let files = FILES
            .iter()
            .map(|&(span, slot)| (index_text(span), usize::from(slot)))
            .chain(private);
        let mut count = 0;
        for (path, slot) in files {
            let source = std::fs::read_to_string(data.join(path)).unwrap_or_default();
            assert!(!source.is_empty(), "{path}");
            assert_eq!(text(slot), source, "{path}");
            count += 1;
        }
        // The other texts are the label table (see `terms.rs`).
        assert_eq!(count + TERM_TAGS.len(), COUNT);
        assert!(
            TERM_TAGS
                .iter()
                .all(|&(_, slot)| usize::from(slot) >= count && usize::from(slot) < COUNT)
        );
        assert_eq!(text(COUNT), "");
    }
}
