//! Compresses the fixed files of a search vault. `src/vault/mod.rs` inflates them.

#![forbid(unsafe_code)]

use std::io::{self, Write as _};
use std::path::Path;
use std::{env, fs};

use flate2::Compression;
use flate2::write::ZlibEncoder;

/// The order is the order of `Asset` in `src/vault/mod.rs`.
const ASSETS: [&str; 3] = [
    "src/vault/vault.js",
    "src/vault/head.html",
    "src/vault/search.html",
];

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    let mut texts = Vec::new();
    for path in ASSETS {
        println!("cargo:rerun-if-changed={path}");
        texts.push(fs::read_to_string(path)?);
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(texts.join("\0").as_bytes())?;
    let out = env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("no OUT_DIR"))?;
    fs::write(Path::new(&out).join("vault.zlib"), encoder.finish()?)
}
