//! Packs the typst symbol and emoji names, the TeX of characters and the messages.

#![forbid(unsafe_code)]

use std::{env, fs, io, path::PathBuf};

use weavon_buildutil::messages;

#[path = "data/symbols.rs"]
mod table;

fn push_varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 128 {
        out.push((value as u8 & 0x7F) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn push_sdelta(out: &mut Vec<u8>, prev: &mut u32, value: u32) {
    let delta = i64::from(value) - i64::from(*prev);
    let zigzag = ((delta << 1) ^ (delta >> 63)) as u32;
    push_varint(out, zigzag);
    *prev = value;
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=data/symbols.rs");
    println!("cargo:rerun-if-changed=data/characters.txt");
    let out =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Missing OUT_DIR"))?);
    let text = table::SYMBOL_TEXT;
    let mut names_col = Vec::new();
    let mut cp_lens = Vec::new();
    let mut cp_deltas = Vec::new();
    let mut prev_name = "";
    let mut prev_cp = 0u32;
    let mut total_text_len = 0usize;
    for &((a, b), (c, d)) in &table::SYMBOLS {
        let name = text
            .get(usize::from(a)..usize::from(b))
            .ok_or_else(|| io::Error::other("invalid symbol name span"))?;
        let sym = text
            .get(usize::from(c)..usize::from(d))
            .ok_or_else(|| io::Error::other("invalid symbol value span"))?;
        if name.contains('\0') {
            return Err(io::Error::other("symbol name contains NUL"));
        }
        let lcp = prev_name
            .bytes()
            .zip(name.bytes())
            .take(255)
            .take_while(|(x, y)| x == y)
            .count();
        names_col.push(lcp as u8);
        names_col.extend_from_slice(&name.as_bytes()[lcp..]);
        names_col.push(0);
        prev_name = name;

        let cp_count = sym.chars().count();
        cp_lens.push(u8::try_from(cp_count).map_err(io::Error::other)?);
        for ch in sym.chars() {
            push_sdelta(&mut cp_deltas, &mut prev_cp, u32::from(ch));
        }
        total_text_len += name.len() + sym.len();
    }
    let _ = u16::try_from(total_text_len).map_err(io::Error::other)?;
    let count = u16::try_from(table::SYMBOLS.len()).map_err(io::Error::other)?;
    let mut packed = Vec::with_capacity(2 + names_col.len() + cp_lens.len() + cp_deltas.len());
    packed.extend_from_slice(&count.to_le_bytes());
    packed.extend_from_slice(&names_col);
    packed.extend_from_slice(&cp_lens);
    packed.extend_from_slice(&cp_deltas);
    packed.extend(fs::read("data/characters.txt")?);
    fs::write(
        out.join("symbols.lzma"),
        weavon_buildutil::lzma_compress(&packed)?,
    )?;
    messages::pack(&["cold!("])
}
