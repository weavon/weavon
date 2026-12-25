use crate::Result;
use std::borrow::Cow;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::Error;
use weavon_core::shared::{IntoText, has_byte};

pub(crate) fn to_text(bytes: &[u8]) -> Result<Cow<'_, str>> {
    let text = std::str::from_utf8(bytes).map_err(|error| {
        let byte = bytes.copy_at(error.valid_up_to());
        Error::Io(
            format!("Cannot decode byte '\\x{byte:02x}': Data.Text.Encoding: Invalid UTF-8 stream")
                .into_text(),
        )
    })?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    Ok(if has_byte(text, b'\r') {
        Cow::Owned(text.replace('\r', ""))
    } else {
        Cow::Borrowed(text)
    })
}

pub(crate) fn data_uri(mime: &str, bytes: &[u8]) -> Result<String> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let is_text = mime.starts_with("text/");
    let capacity = mime.len() + 32 + bytes.len() + bytes.len() / 2;
    let mut uri = Vec::with_capacity(capacity);
    uri.extend_from_slice(b"data:");
    uri.extend_from_slice(mime.as_bytes());
    if is_text {
        if !mime.contains(';') {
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
        base64(bytes, &mut uri);
    }
    Ok(String::from_utf8(uri).unwrap_or_default())
}

fn base64(bytes: &[u8], out: &mut Vec<u8>) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digit = |bits: u8| ALPHABET[usize::from(bits & 63)];
    let encode = |&[a, b, c]: &[u8; 3], out: &mut [u8; 4]| {
        out[0] = digit(a >> 2);
        out[1] = digit(a << 4 | b >> 4);
        out[2] = digit(b << 2 | c >> 6);
        out[3] = digit(c);
    };
    let start = out.len();
    out.resize(start + bytes.len().div_ceil(3) * 4, b'=');
    let (groups, _) = out.at_mut(start..).as_chunks_mut::<4>();
    let mut groups = groups.iter_mut();
    let (triples, rest) = bytes.as_chunks::<3>();
    for (triple, group) in triples.iter().zip(&mut groups) {
        encode(triple, group);
    }
    if let (Some(&first), Some(group)) = (rest.first(), groups.next()) {
        let second = rest.get(1).copied();
        encode(&[first, second.unwrap_or_default(), 0], group);
        group[3] = b'=';
        if second.is_none() {
            group[2] = b'=';
        }
    }
}
