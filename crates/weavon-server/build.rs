//! Packs the cold messages and the script of the preview.

#![forbid(unsafe_code)]

use std::io;

use weavon_buildutil::messages;

const SCRIPT: &str = "src/preview/client.js";

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    messages::pack(&["text_id!(", "cold!(", "say!("])?;
    let script = std::fs::read_to_string(SCRIPT)?.replace("\r\n", "\n");
    std::fs::write(
        messages::folder("OUT_DIR")?.join("client.js.lzma"),
        weavon_buildutil::lzma_compress(script.as_bytes())?,
    )
}
