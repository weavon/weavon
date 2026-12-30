//! Compresses the symbol, accent, function, entity, and Unicode name tables into `tables.zlib`.

use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=src/symbols/names.txt");
    println!("cargo:rerun-if-changed=src/symbols/tables.tsv");

    let names = fs::read_to_string("src/symbols/names.txt")?;
    let tables = fs::read_to_string("src/symbols/tables.tsv")?;
    let mut payload = String::with_capacity(names.len() + tables.len() + 1);
    payload.push_str(&names);
    payload.push('\x1e');
    payload.push_str(&tables);

    let compressed = weavon_buildutil::zlib(payload.as_bytes())?;
    let out = PathBuf::from(env::var("OUT_DIR")?).join("tables.zlib");
    fs::write(out, compressed)?;
    Ok(())
}
