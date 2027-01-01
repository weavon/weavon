//! Compression for embedded data in Weavon build scripts.

#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::num::NonZeroU64;

pub mod cli_spec;
mod lzma;
pub use lzma::lzma_compress;
pub mod messages;

/// Compresses a zlib stream. Release builds with `WEAVON_ZOPFLI=1` use fifteen
/// Zopfli iterations; source installs (`cargo install`) use `flate2` best so
/// build scripts stay fast when `zopfli` is compiled unoptimized.
pub fn zlib(raw: &[u8]) -> io::Result<Vec<u8>> {
    println!("cargo:rerun-if-env-changed=WEAVON_ZOPFLI");
    let use_zopfli = std::env::var("WEAVON_ZOPFLI")
        .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    if use_zopfli && std::env::var("OPT_LEVEL").is_ok_and(|level| level != "0") {
        let options = zopfli::Options {
            iteration_count: NonZeroU64::MIN.saturating_add(14),
            ..Default::default()
        };
        let mut out = Vec::new();
        zopfli::compress(options, zopfli::Format::Zlib, raw, &mut out)?;
        Ok(out)
    } else {
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        encoder.write_all(raw)?;
        encoder.finish()
    }
}
