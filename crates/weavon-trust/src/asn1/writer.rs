use weavon_core::SortCold as _;

use super::{INTEGER, NULL, OCTET_STRING, OID, SEQUENCE, SET};

pub(crate) fn tlv(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    match u8::try_from(value.len()) {
        Ok(len) if len < 0x80 => out.push(len),
        _ => {
            let digits = value.len().to_be_bytes();
            let digits = strip_zeros(&digits);
            out.push(0x80 | digits.len() as u8);
            out.extend_from_slice(digits);
        }
    }
    out.extend_from_slice(value);
    out
}

pub(crate) fn sequence(parts: &[&[u8]]) -> Vec<u8> {
    tlv(SEQUENCE, &parts.concat())
}

/// Writes a SET OF, whose values DER sorts by their bytes.
pub(crate) fn set_of(mut parts: Vec<Vec<u8>>) -> Vec<u8> {
    parts.sort_cold();
    tlv(SET, &parts.concat())
}

pub(crate) fn oid(bytes: &[u8]) -> Vec<u8> {
    tlv(OID, bytes)
}

pub(crate) fn octets(bytes: &[u8]) -> Vec<u8> {
    tlv(OCTET_STRING, bytes)
}

pub(crate) fn null() -> Vec<u8> {
    vec![NULL, 0]
}

pub(crate) fn small_integer(value: u8) -> Vec<u8> {
    let positive = [0, value];
    tlv(
        INTEGER,
        if value < 0x80 {
            &positive[1..]
        } else {
            &positive
        },
    )
}

fn strip_zeros(bytes: &[u8]) -> &[u8] {
    let first = bytes
        .iter()
        .position(|&byte| byte != 0)
        .unwrap_or(bytes.len());
    &bytes[first..]
}
