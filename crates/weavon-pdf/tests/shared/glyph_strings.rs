/// Writes each literal string of glyph codes in a page content as a hex string,
/// so that a test can read the content as text. The other bytes stay.
pub(crate) fn with_hex_codes(data: Vec<u8>) -> Vec<u8> {
    if !data.windows(4).any(|part| part == b" Tf ") {
        return data;
    }
    let mut out = Vec::with_capacity(2 * data.len());
    let mut rest = &data[..];
    while let Some((&byte, after)) = rest.split_first() {
        let string = (byte == b'(').then(|| literal(after)).flatten();
        if let Some((codes, len)) = string
            && codes.iter().any(u8::is_ascii_control)
        {
            let digits: String = codes.iter().map(|code| format!("{code:02X}")).collect();
            out.extend_from_slice(format!("<{digits}>").as_bytes());
            rest = &after[len..];
            continue;
        }
        out.push(byte);
        rest = after;
    }
    out
}

/// The bytes of the literal string that starts after its parenthesis, and its
/// length in the file.
fn literal(rest: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut codes = Vec::new();
    let mut bytes = rest.iter().copied().enumerate();
    loop {
        match bytes.next()? {
            (at, b')') => return Some((codes, at + 1)),
            (_, b'(') => return None,
            (_, b'\\') => codes.push(match bytes.next()?.1 {
                b'r' => b'\r',
                byte @ (b'(' | b')' | b'\\') => byte,
                _ => return None,
            }),
            (_, byte) => codes.push(byte),
        }
    }
}
