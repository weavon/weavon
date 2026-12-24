const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const SKIP: u8 = u8::MAX;
const LINE_WIDTH: usize = 76;

static DECODED: [u8; 256] = {
    let mut values = [SKIP; 256];
    let mut value = 0;
    while value < ALPHABET.len() {
        values[ALPHABET[value] as usize] = value as u8;
        value += 1;
    }
    values
};

pub(crate) fn decode_lenient(text: &str, limit: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((text.len() / 4 * 3 + 3).min(limit));
    let mut rest = text.as_bytes();
    let (mut pending, mut bits) = (0u32, 0);
    while let Some((&first, tail)) = rest.split_first() {
        if bits == 0
            && let Some((group, tail)) = rest.split_first_chunk::<4>()
        {
            let values = group.map(|byte| u32::from(DECODED[usize::from(byte)]));
            let [a, b, c, d] = values;
            if (a | b | c | d) < 64 && limit - out.len() >= 3 {
                let [_, bytes @ ..] = (a << 18 | b << 12 | c << 6 | d).to_be_bytes();
                out.extend_from_slice(&bytes);
                rest = tail;
                continue;
            }
        }
        rest = tail;
        let value = DECODED[usize::from(first)];
        if value == SKIP {
            continue;
        }
        pending = (pending << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            if out.len() == limit {
                return None;
            }
            bits -= 8;
            out.push((pending >> bits) as u8);
            pending &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub(crate) fn encode_lines(bytes: &[u8]) -> String {
    let size = bytes.len().div_ceil(3).saturating_mul(4);
    let mut out = Vec::with_capacity(size.saturating_add(size.div_ceil(LINE_WIDTH)));
    for line in bytes.chunks(LINE_WIDTH / 4 * 3) {
        for group in line.chunks(3) {
            let (a, b, c) = match *group {
                [a, b, c] => (a, b, c),
                [a, b] => (a, b, 0),
                [a] => (a, 0, 0),
                _ => continue,
            };
            let word = u32::from_be_bytes([0, a, b, c]);
            let mut text = [18, 12, 6, 0].map(|shift| ALPHABET[(word >> shift & 63) as usize]);
            for (place, byte) in text.iter_mut().enumerate() {
                if place > group.len() {
                    *byte = b'=';
                }
            }
            out.extend_from_slice(&text);
        }
        out.push(b'\n');
    }
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_archive::media::{base64_decode_lenient, base64_encode};

    #[test]
    fn decode_agrees_with_the_lenient_decoder_for_each_limit() {
        for text in [
            "",
            "A",
            "QQ",
            "QQ==",
            "aGk=",
            "!!aG???k=!!",
            "YWJj\nZGVm\r\nZ2hp",
            "Y\nWJjZGVmZ2hpamts=YWJjZA",
            "éYWJjZGVm",
        ] {
            for limit in 0..16 {
                assert_eq!(
                    decode_lenient(text, limit),
                    base64_decode_lenient(text, limit),
                    "{text:?} {limit}"
                );
            }
        }
    }

    #[test]
    fn encode_lines_breaks_after_76_characters() {
        let bytes: Vec<u8> = (0..=255).collect();
        for size in [0, 1, 2, 3, 56, 57, 58, 114, 256] {
            let text = encode_lines(&bytes[..size]);
            assert_eq!(text.replace('\n', ""), base64_encode(&bytes[..size]));
            assert!(text.is_empty() || text.ends_with('\n'));
            let mut lines = text.lines().rev();
            assert!(lines.next().is_none_or(|last| last.len() <= 76));
            assert!(lines.all(|line| line.len() == 76));
        }
    }
}
