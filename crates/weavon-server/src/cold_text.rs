//! Re-exports server cold static texts from `weavon_data::cold` and local
//! packed preview script and cold messages.

use std::sync::OnceLock;

pub(crate) use weavon_data::cold::{get, lookup};
pub(crate) const CSL_DEFAULT_STYLE: usize = weavon_data::cold::SRV_CSL_DEFAULT_STYLE;
pub(crate) const CSL_ENGLISH: usize = weavon_data::cold::SRV_CSL_ENGLISH;
pub(crate) const LSP_X_OPTIONS: usize = weavon_data::cold::SRV_LSP_X_OPTIONS;
pub(crate) const MCP_INSTRUCTIONS: usize = weavon_data::cold::SRV_MCP_INSTRUCTIONS;
pub(crate) const MCP_TOOLS: usize = weavon_data::cold::SRV_MCP_TOOLS;
pub(crate) const PREVIEW_PAGE: usize = weavon_data::cold::SRV_PREVIEW_PAGE;

#[cold]
#[inline(never)]
pub(crate) fn preview_client_js() -> &'static str {
    static SCRIPT: OnceLock<String> = OnceLock::new();
    let blob = include_bytes!(concat!(env!("OUT_DIR"), "/client.js.lzma"));
    weavon_data::lzma_str_once(&SCRIPT, blob, usize::MAX)
}

weavon_data::cold_messages!(str);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_packed_script_is_the_source() {
        let source = include_str!("preview/client.js").replace("\r\n", "\n");
        assert_eq!(preview_client_js(), source);
    }
}
