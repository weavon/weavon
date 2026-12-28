//! Lossless local paths for the text fields of a conversion.
//!
//! A Unix argument and a file name cannot contain NUL. In a path field,
//! NUL followed by two hex digits stands for one non-UTF-8 byte. Separators
//! and all other ASCII bytes always stay literal.

use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::Path;

/// Keeps a valid UTF-8 path borrowed and preserves invalid Unix bytes.
pub fn encode(name: &OsStr) -> Cow<'_, str> {
    #[cfg(unix)]
    if name.to_str().is_none() {
        use std::fmt::Write as _;
        use std::os::unix::ffi::OsStrExt as _;
        let mut text = String::new();
        for chunk in name.as_bytes().utf8_chunks() {
            text.push_str(chunk.valid());
            for byte in chunk.invalid() {
                let _ = write!(text, "\0{byte:02x}");
            }
        }
        return Cow::Owned(text);
    }
    name.to_string_lossy()
}

/// Restores a path from a text field. Rejects noncanonical escapes by
/// leaving the NUL in place, so that the operating system refuses the name.
pub fn decode(text: &str) -> Cow<'_, Path> {
    #[cfg(unix)]
    if text.contains('\0') {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt as _;
        let mut bytes = Vec::with_capacity(text.len());
        let mut rest = text;
        while let Some((prefix, tail)) = rest.split_once('\0') {
            let Some((hex, suffix)) = tail.split_at_checked(2) else {
                return Cow::Borrowed(Path::new(text));
            };
            let Ok(byte @ 128..=255) = u8::from_str_radix(hex, 16) else {
                return Cow::Borrowed(Path::new(text));
            };
            bytes.extend_from_slice(prefix.as_bytes());
            bytes.push(byte);
            rest = suffix;
        }
        bytes.extend_from_slice(rest.as_bytes());
        let name = OsString::from_vec(bytes);
        if encode(&name) == text {
            return Cow::Owned(name.into());
        }
    }
    Cow::Borrowed(Path::new(text))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt as _;

    #[test]
    fn raw_bytes_and_literal_replacement_characters_are_distinct() {
        let raw = OsStr::from_bytes(b"\xff/ab-\xfe\xef\xbf\xbd.md");
        assert_eq!(decode(&encode(raw)).as_os_str(), raw);
        assert_ne!(encode(raw), raw.to_string_lossy());
        for invalid in ["\0", "\x002f", "\x002e", "\x00c3\x00a9"] {
            assert_eq!(decode(invalid).as_os_str(), invalid);
        }
    }
}
