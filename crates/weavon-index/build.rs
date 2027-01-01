//! Packs the fixed files of a search vault and the cold messages.

#![forbid(unsafe_code)]

use std::{fs, io};

use weavon_buildutil::messages;

#[path = "src/vault/pages.rs"]
mod pages;

const SCRIPT: &str = "src/vault/vault.js";

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/vault/pages.rs");
    println!("cargo:rerun-if-changed={SCRIPT}");
    messages::pack(&["cold!("])?;
    let script = fs::read_to_string(SCRIPT)?;
    let joined = [script.as_str(), pages::HEAD, pages::SEARCH].join("\0");
    fs::write(
        messages::folder("OUT_DIR")?.join("vault.lzma"),
        weavon_buildutil::lzma_compress(joined.as_bytes())?,
    )
}
