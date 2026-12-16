#![allow(
    clippy::expect_used,
    reason = "a test cannot run without the tools that it finds on the PATH"
)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Returns a `PATH` with `fakes` first, then each folder of the `PATH` of
/// the test that holds one of `tools`.
#[allow(dead_code, reason = "only some test programs build a PATH")]
pub(super) fn with_tools(fakes: &Path, tools: &[&str]) -> OsString {
    let outer = std::env::var_os("PATH").unwrap_or_default();
    let mut folders = vec![fakes.to_path_buf()];
    for tool in tools {
        let found = std::env::split_paths(&outer).find(|folder| folder.join(tool).is_file());
        if let Some(folder) = found.filter(|folder| !folders.contains(folder)) {
            folders.push(folder);
        }
    }
    std::env::join_paths(folders).expect("the folders form a PATH")
}

pub(super) fn sh_script(body: &str) -> String {
    format!("#!{}\n{body}", sh().display())
}

/// A Nix build sandbox can have no `sh` outside the `PATH`. A `#!` line ends
/// at a space, so an `sh` with a space in its path does not count.
pub(super) fn sh() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|folder| folder.join("sh"))
        .find(|sh| sh.is_file() && !sh.to_string_lossy().contains(char::is_whitespace))
        .expect("the PATH of the test has an sh")
}
