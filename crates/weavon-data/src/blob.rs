//! The embedded texts and their cache.

use std::io::{self, Read};
use std::sync::OnceLock;

static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/texts.lzma"));

include!(concat!(env!("OUT_DIR"), "/texts.rs"));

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

/// Decompresses the first zlib stream in `bytes` to a text. `len` is the
/// expected length and only reserves memory. The text is empty if the decoder
/// cannot read the stream or the data is not UTF-8.
pub fn inflate_text(bytes: &[u8], len: usize) -> String {
    let mut text = String::with_capacity(len);
    match flate2::read::ZlibDecoder::new(bytes).read_to_string(&mut text) {
        Ok(_) => text,
        Err(_) => String::new(),
    }
}

struct Group {
    start: u32,
    text_len: u32,
    end_slot: u16,
}

static CACHE: [OnceLock<Vec<&str>>; GROUPS.len()] = [const { OnceLock::new() }; GROUPS.len()];

/// Returns the text at `slot`, or an empty string if the slot is invalid.
pub(crate) fn text(slot: usize) -> &'static str {
    let mut first = 0;
    for (texts, group) in CACHE.iter().zip(&GROUPS) {
        let end = usize::from(group.end_slot);
        if slot < end {
            let texts = texts.get_or_init(|| {
                let stream = BLOB.get(group.start as usize..).unwrap_or_default();
                let texts = crate::lzma_decompress_prefix(stream, group.text_len as usize)
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .unwrap_or_default()
                    .leak();
                texts.split(SEPARATOR).collect()
            });
            return texts.get(slot - first).copied().unwrap_or_default();
        }
        first = end;
    }
    ""
}

pub(crate) fn is_loaded_after(slot: usize) -> bool {
    let mut groups = CACHE.iter().zip(&GROUPS);
    groups.any(|(texts, group)| usize::from(group.end_slot) > slot && texts.get().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_text_decompresses_to_its_source() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
        let read = |path: &str| std::fs::read_to_string(data.join(path)).unwrap();
        for path in FILES.lines() {
            let path = path.replace(DEFAULT_TEMPLATE_MARK, "templates/default.");
            let source = read(&path);
            assert!(!source.is_empty(), "{path}");
            assert_eq!(crate::data_file(&path), Some(source.as_bytes()), "{path}");
        }
        let aliases = read("babel_aliases.tsv");
        assert_eq!(
            Some(text(BABEL_ALIASES)),
            aliases.strip_prefix("alias\ttag\n")
        );
        assert_eq!(text(CSL_STYLE), read("csl/weavon-author-date.csl"));
        assert_eq!(text(usize::MAX), "");
    }
}
