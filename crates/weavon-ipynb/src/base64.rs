use weavon_archive::media::base64_encode_into;

const LINE_WIDTH: usize = 76;

pub(crate) fn encode_lines(bytes: &[u8]) -> String {
    let lines = bytes.chunks(LINE_WIDTH / 4 * 3);
    let mut out = Vec::with_capacity(lines.len().saturating_mul(LINE_WIDTH + 1));
    for line in lines {
        base64_encode_into(line, &mut out);
        out.push(b'\n');
    }
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_archive::media::base64_encode;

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
