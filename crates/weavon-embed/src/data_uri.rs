use crate::Result;
use std::borrow::Cow;
use weavon_archive::media::base64_encode_into;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::Error;
use weavon_core::shared::{IntoText, has_byte};

pub(crate) fn to_text(bytes: &[u8]) -> Result<Cow<'_, str>> {
    let text = std::str::from_utf8(bytes).map_err(|error| {
        let byte = bytes.copy_at(error.valid_up_to());
        let mut msg = String::from("Cannot decode byte '\\x");
        weavon_data::push_hex(&mut msg, u64::from(byte), 2, false);
        msg.push_str("': Data.Text.Encoding: Invalid UTF-8 stream");
        Error::Io(msg.into_text())
    })?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    Ok(if has_byte(text, b'\r') {
        Cow::Owned(text.replace('\r', ""))
    } else {
        Cow::Borrowed(text)
    })
}

#[inline(never)]
pub(crate) fn is_safe_mime_header(mime: &str) -> bool {
    !mime.is_empty()
        && mime.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'/' | b'-' | b'.' | b'+' | b';' | b'=' | b'_' | b' ')
        })
}

pub(crate) fn data_uri(mime: &str, bytes: &[u8]) -> Result<String> {
    data_uri_checked(mime, bytes, true)
}

#[inline(never)]
pub(crate) fn data_uri_checked(mime: &str, bytes: &[u8], strict_mime: bool) -> Result<String> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mime = if strict_mime && !mime.is_empty() && !is_safe_mime_header(mime) {
        "application/octet-stream"
    } else {
        mime
    };
    let is_text = mime.starts_with("text/");
    let capacity = mime.len() + 32 + bytes.len() + bytes.len() / 2;
    let mut uri = Vec::with_capacity(capacity);
    uri.extend_from_slice(b"data:");
    uri.extend_from_slice(mime.as_bytes());
    if is_text {
        if !mime.as_bytes().contains(&b';') {
            uri.extend_from_slice(b";charset=utf-8");
        }
        uri.push(b',');
        for &byte in to_text(bytes)?.as_bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                uri.push(byte);
            } else {
                uri.extend_from_slice(&[
                    b'%',
                    HEX[usize::from(byte >> 4)],
                    HEX[usize::from(byte & 15)],
                ]);
            }
        }
    } else {
        uri.extend_from_slice(b";base64,");
        base64_encode_into(bytes, &mut uri);
    }
    Ok(String::from_utf8(uri).unwrap_or_default())
}
