use super::writer::tlv;
use super::{DerError, OCTET_STRING, Reader, Result};

const INDEFINITE: u8 = 0x80;
const END: [u8; 2] = [0, 0];
const CONSTRUCTED: u8 = 0x20;
const MAX_DEPTH: usize = 16;

/// Some signers write a CMS value with indefinite lengths (ITU-T X.690,
/// 8.1.3.6). The function changes only these values. The others keep their
/// bytes, because a signature covers them.
pub(crate) fn definite(bytes: &[u8]) -> Result<(Vec<u8>, usize)> {
    value(bytes, 0)
}

fn value(bytes: &[u8], depth: usize) -> Result<(Vec<u8>, usize)> {
    let &[tag, INDEFINITE, ref rest @ ..] = bytes else {
        let whole = Reader::new(bytes).any()?.whole;
        return Ok((whole.to_vec(), whole.len()));
    };
    if tag & CONSTRUCTED == 0 || depth == MAX_DEPTH {
        return Err(DerError("a length has an indefinite or a large form"));
    }
    let is_string = tag == OCTET_STRING | CONSTRUCTED;
    let mut parts = Vec::new();
    let mut at = 0;
    while !rest[at..].starts_with(&END) {
        let (part, len) = value(&rest[at..], depth + 1)?;
        match is_string {
            true => parts.extend_from_slice(Reader::new(&part).expect(OCTET_STRING)?.value),
            false => parts.extend_from_slice(&part),
        }
        at += len;
    }
    let tag = if is_string { OCTET_STRING } else { tag };
    Ok((tlv(tag, &parts), 2 + at + END.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_indefinite_value_gets_its_length() {
        let bytes = [
            0x30, 0x80, 2, 1, 5, 0x24, 0x80, 4, 1, 7, 4, 2, 8, 9, 0, 0, 0, 0, 0xFF,
        ];
        let expected = vec![0x30, 8, 2, 1, 5, 4, 3, 7, 8, 9];
        assert_eq!(definite(&bytes), Ok((expected, 18)));
        for end in 0..18 {
            assert!(definite(&bytes[..end]).is_err(), "{end}");
        }
    }

    #[test]
    fn a_definite_value_keeps_its_bytes() {
        let bytes = [0x30, 3, 1, 1, 0x11, 0, 0];
        assert_eq!(definite(&bytes), Ok((bytes[..5].to_vec(), 5)));
    }

    #[test]
    fn a_deep_value_is_an_error() {
        let deep = [0x30, 0x80].repeat(100_000);
        assert!(definite(&deep).is_err());
        assert!(definite(&[4, 0x80, 0, 0]).is_err());
    }
}
