use std::ops::Range;

/// Returns the parts of a JPEG file that can hold text. These are the
/// application and comment segments, each segment of an unknown kind, and
/// the bytes after the end of the image (ISO/IEC 10918-1, Annex B). Returns
/// `None` when the segments do not parse.
pub(crate) fn text_parts(data: &[u8]) -> Option<Vec<Range<usize>>> {
    if !data.starts_with(b"\xFF\xD8") {
        return None;
    }
    let mut parts = Vec::new();
    let mut at = 2;
    loop {
        let start = at;
        if *data.get(at)? != 0xFF {
            return None;
        }
        at += data[at..].iter().take_while(|&&byte| byte == 0xFF).count();
        let marker = *data.get(at)?;
        at += 1;
        match marker {
            0x00 | 0xD8 => return None,
            0x01 | 0xD0..=0xD7 => continue,
            0xD9 => {
                if at < data.len() {
                    parts.push(at..data.len());
                }
                return Some(parts);
            }
            _ => {}
        }
        let len = usize::from(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]));
        let body = data.get(at + 2..at + len)?;
        at += len;
        if !matches!(marker, 0xC0..=0xCF | 0xDA..=0xDF) && !is_header(marker, body) {
            parts.push(start..at);
        }
        if marker == 0xDA {
            at = scan_end(data, at)?;
        }
    }
}

/// The JFIF header and the Adobe header set how a reader shows the colors.
fn is_header(marker: u8, body: &[u8]) -> bool {
    (marker == 0xE0 && body.len() == 14 && body.starts_with(b"JFIF\0"))
        || (marker == 0xEE && body.len() == 12 && body.starts_with(b"Adobe"))
}

fn scan_end(data: &[u8], mut at: usize) -> Option<usize> {
    loop {
        at += data.get(at..)?.iter().position(|&byte| byte == 0xFF)?;
        match data.get(at + 1)? {
            0x00 | 0xD0..=0xD7 => at += 2,
            0xFF => at += 1,
            _ => return Some(at),
        }
    }
}
