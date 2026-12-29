use weavon_archive::media::base64_encode;

const LINE_WIDTH: usize = 76;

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
