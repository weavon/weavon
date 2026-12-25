//! Re-exports server cold static texts from `weavon_data::cold` and local
//! BWT-packed preview script and cold messages decoded via `weavon_core::decompress_bwt`.

use std::sync::OnceLock;

pub(crate) use weavon_data::cold::{get, lookup};
pub(crate) const CSL_DEFAULT_STYLE: usize = weavon_data::cold::SRV_CSL_DEFAULT_STYLE;
pub(crate) const CSL_ENGLISH: usize = weavon_data::cold::SRV_CSL_ENGLISH;
pub(crate) const LSP_X_OPTIONS: usize = weavon_data::cold::SRV_LSP_X_OPTIONS;
pub(crate) const MCP_INSTRUCTIONS: usize = weavon_data::cold::SRV_MCP_INSTRUCTIONS;
pub(crate) const MCP_TOOLS: usize = weavon_data::cold::SRV_MCP_TOOLS;
pub(crate) const PREVIEW_PAGE: usize = weavon_data::cold::SRV_PREVIEW_PAGE;

static COLD_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/server_cold.bwt"));
const MESSAGES: &[&str] = include!(concat!(env!("OUT_DIR"), "/messages.rs"));

struct Unpacked {
    text: String,
    starts: Vec<u32>,
}

#[inline(never)]
fn unpacked(index: usize) -> &'static str {
    static TABLE: OnceLock<Unpacked> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let text = weavon_core::decompress_bwt(COLD_BLOB)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default();
        let mut starts = Vec::new();
        if !text.is_empty()
            && let Ok(end) = u32::try_from(text.len().saturating_add(1))
        {
            starts.reserve(MESSAGES.len() + 2);
            starts.push(0);
            for (i, &byte) in text.as_bytes().iter().enumerate() {
                if byte == 0x0c {
                    starts.push((i + 1) as u32);
                }
            }
            starts.push(end);
        }
        Unpacked { text, starts }
    });
    let Some(&start) = table.starts.get(index) else {
        return "";
    };
    let Some(&next) = table.starts.get(index + 1) else {
        return "";
    };
    table
        .text
        .get(start as usize..(next as usize).saturating_sub(1))
        .unwrap_or_default()
}

#[cold]
#[inline(never)]
pub(crate) fn preview_client_js() -> &'static str {
    unpacked(0)
}

#[derive(Clone, Copy)]
pub(crate) struct MessageId(u16);

#[inline]
pub(crate) const fn message_id(text: &str, values: usize) -> MessageId {
    let target = text.as_bytes();
    let (mut idx, mut slots) = (0, 0);
    while idx + 1 < target.len() {
        if target[idx] == b'{' && target[idx + 1] == b'}' {
            slots += 1;
        }
        idx += 1;
    }
    assert!(slots == values, "each {{}} needs one value");

    let mut lo = 0;
    let mut hi = MESSAGES.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let cand = MESSAGES[mid].as_bytes();
        let mut i = 0;
        let mut less = cand.len() < target.len();
        while i < cand.len() && i < target.len() {
            if cand[i] != target[i] {
                less = cand[i] < target[i];
                break;
            }
            i += 1;
        }
        if less {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    assert!(lo < MESSAGES.len(), "build.rs did not find this text");
    let found = MESSAGES[lo].as_bytes();
    assert!(
        found.len() == target.len(),
        "build.rs did not find this text"
    );
    let mut k = 0;
    while k < target.len() {
        assert!(found[k] == target[k], "build.rs did not find this text");
        k += 1;
    }
    assert!(lo < u16::MAX as usize);
    MessageId((lo + 1) as u16)
}

#[inline(never)]
pub(crate) fn message(id: MessageId) -> &'static str {
    unpacked(usize::from(id.0))
}

#[inline(never)]
pub(crate) fn format_template(id: MessageId, values: &[&str]) -> String {
    let mut rest = message(id);
    let mut extra = 0usize;
    for v in values {
        extra += v.len();
    }
    let mut out = String::with_capacity(rest.len() + extra);
    for value in values {
        match rest.split_once("{}") {
            Some((head, tail)) => {
                out.push_str(head);
                out.push_str(value);
                rest = tail;
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

macro_rules! cold {
    ($text:literal) => {
        $crate::cold_text::message(const { $crate::cold_text::message_id($text, 0) })
    };
}

macro_rules! say {
    ($text:literal, $($value:expr),+ $(,)?) => {
        $crate::cold_text::format_template(
            const { $crate::cold_text::message_id($text, [$(stringify!($value)),+].len()) },
            &[$($value),+],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_client_js_and_messages_match_source() {
        let expected_js = include_str!("preview/client.js").replace("\r\n", "\n");
        assert_eq!(preview_client_js(), expected_js);
        for (i, text) in MESSAGES.iter().enumerate() {
            assert_eq!(message(MessageId((i + 1) as u16)), *text);
        }
        assert_eq!(unpacked(usize::MAX), "");
    }
}
