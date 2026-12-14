//! Re-exports server cold static texts from `weavon_data::cold`.
pub(crate) use weavon_data::cold::{get, lookup};
pub(crate) const CSL_DEFAULT_STYLE: usize = weavon_data::cold::SRV_CSL_DEFAULT_STYLE;
pub(crate) const CSL_ENGLISH: usize = weavon_data::cold::SRV_CSL_ENGLISH;
pub(crate) const LSP_X_OPTIONS: usize = weavon_data::cold::SRV_LSP_X_OPTIONS;
pub(crate) const MCP_INSTRUCTIONS: usize = weavon_data::cold::SRV_MCP_INSTRUCTIONS;
pub(crate) const MCP_TOOLS: usize = weavon_data::cold::SRV_MCP_TOOLS;
pub(crate) const PREVIEW_PAGE: usize = weavon_data::cold::SRV_PREVIEW_PAGE;
pub(crate) const PREVIEW_SCRIPT: usize = weavon_data::cold::SRV_PREVIEW_SCRIPT;
