//! Writes the bidi data of `unicode-bidi` as compact tables for `src/bidi.rs`.

#[path = "src/bidi/classes.rs"]
mod classes;

use std::fmt::Write as _;
use std::{env, fs, io, path::PathBuf};

use unicode_bidi::{BidiDataSource, HardcodedBidiData};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/bidi/classes.rs");
    let (mut runs, mut brackets) = (String::new(), String::new());
    let (mut run_count, mut bracket_count, mut last) = (0, 0, None);
    let mut blocks = Vec::new();
    for c in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
        let code = u32::from(c);
        // Store the block number once for each group of 2048 code points.
        // The remaining 11 bits and the class number fit in a single u16.
        while blocks.len() <= (code >> classes::BLOCK_BITS) as usize {
            blocks.push(u16::try_from(run_count).map_err(io::Error::other)?);
        }
        let class = HardcodedBidiData.bidi_class(c);
        let number = classes::BY_NUMBER
            .iter()
            .position(|&known| known == class)
            .and_then(|number| u32::try_from(number).ok())
            .ok_or_else(|| {
                io::Error::other(format!("U+{code:04X} has a bidi class with no number"))
            })?;
        if last != Some(number) {
            let run = ((code & classes::BLOCK_MASK) << classes::NUMBER_BITS) | number;
            writeln!(runs, "    {run:#06X},").map_err(io::Error::other)?;
            run_count += 1;
            last = Some(number);
        }
        if let Some(bracket) = HardcodedBidiData.bidi_matched_opening_bracket(c) {
            let c = u16::try_from(code).map_err(io::Error::other)?;
            let opening = u16::try_from(u32::from(bracket.opening)).map_err(io::Error::other)?;
            let is_open = bracket.is_open;
            writeln!(brackets, "    ({c:?}, {opening:?}, {is_open}),").map_err(io::Error::other)?;
            bracket_count += 1;
        }
    }
    blocks.push(u16::try_from(run_count).map_err(io::Error::other)?);
    let out = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    fs::write(
        out.join("bidi.rs"),
        format!(
            "static BLOCKS: &[u16] = &{blocks:?};\nstatic RUNS: [u16; {run_count}] = [\n{runs}];\n\
             static BRACKETS: [(u16, u16, bool); {bracket_count}] = [\n{brackets}];\n"
        ),
    )
}
