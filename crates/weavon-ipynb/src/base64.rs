use weavon_archive::media::base64_encode;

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
    let (mut pending, mut bits) = (0u32, 0);
    for byte in text.bytes() {
        let value = DECODED[usize::from(byte)];
        if value == SKIP {
            continue;
        }
        pending = pending << 6 | u32::from(value);
        bits += 6;
        if bits == 24 {
            let [_, bytes @ ..] = pending.to_be_bytes();
            out.extend_from_slice(&bytes);
            bits = 0;
            if out.len() > limit {
                return None;
            }
        }
    }
    pending <<= 24 - bits;
    let [_, bytes @ ..] = pending.to_be_bytes();
    out.extend(bytes.iter().take(bits / 8));
    (out.len() <= limit).then_some(out)
}

pub(crate) fn encode_lines(bytes: &[u8]) -> String {
    let lines = bytes.chunks(LINE_WIDTH / 4 * 3);
    let mut out = String::with_capacity(lines.len().saturating_mul(LINE_WIDTH + 1));
    for line in lines {
        out.push_str(&base64_encode(line));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_archive::media::base64_decode_lenient;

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
