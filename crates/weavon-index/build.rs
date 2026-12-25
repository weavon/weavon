//! Compresses the fixed files of a search vault. `src/vault/mod.rs` inflates them.

#![forbid(unsafe_code)]

use std::io::{self, Write as _};
use std::path::Path;
use std::{env, fs};

use flate2::Compression;
use flate2::write::ZlibEncoder;

#[path = "src/vault/pages.rs"]
mod pages;

const SCRIPT: &str = "src/vault/vault.js";

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/vault/pages.rs");
    println!("cargo:rerun-if-changed={SCRIPT}");
    let assets = [&fs::read_to_string(SCRIPT)?, pages::HEAD, pages::SEARCH];
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(assets.join("\0").as_bytes())?;
    let out = env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("no OUT_DIR"))?;
    fs::write(Path::new(&out).join("vault.zlib"), encoder.finish()?)
}
