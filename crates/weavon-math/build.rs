//! Compresses the math symbol tables.
//!
//! Each column is its length in bytes and its data. The data is a list of
//! words with a NUL byte between two words, a list of numbers, or a list of
//! class tags. A number is the difference from the number before it, in
//! zigzag and variable-length encoding.

#![forbid(unsafe_code)]

use std::{env, io, path::PathBuf};

#[path = "src/class.rs"]
mod class;
#[path = "data/format_symbols.rs"]
mod format_symbols;
#[path = "data/symbols.rs"]
mod table;
#[expect(dead_code, reason = "only the parser uses the enum")]
#[path = "src/parse/tokens.rs"]
mod tokens;
#[path = "data/unprintable.rs"]
mod unprintable;

type Span = (u16, u16);

fn write_varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(((value as u8) & 0x7F) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn write_column(out: &mut Vec<u8>, data: &[u8]) -> io::Result<()> {
    write_varint(out, u32::try_from(data.len()).map_err(io::Error::other)?);
    out.extend_from_slice(data);
    Ok(())
}

fn write_words<'a>(out: &mut Vec<u8>, words: impl Iterator<Item = &'a str>) -> io::Result<()> {
    let words: Vec<&str> = words.collect();
    if words.iter().any(|word| word.contains('\0')) {
        return Err(io::Error::other("NUL byte in a math symbol"));
    }
    write_column(out, words.join("\0").as_bytes())
}

fn write_numbers(out: &mut Vec<u8>, numbers: impl Iterator<Item = u32>) -> io::Result<()> {
    let mut data = Vec::new();
    let mut previous = 0;
    for number in numbers {
        let delta =
            i32::try_from(i64::from(number) - i64::from(previous)).map_err(io::Error::other)?;
        write_varint(&mut data, ((delta << 1) ^ (delta >> 31)) as u32);
        previous = number;
    }
    write_column(out, &data)
}

fn write_classes(out: &mut Vec<u8>, classes: impl Iterator<Item = class::Class>) -> io::Result<()> {
    let tag = |class| {
        class::Class::ALL
            .iter()
            .position(|&kind| kind == class)
            .and_then(|position| u8::try_from(position).ok())
            .ok_or_else(|| io::Error::other("Invalid math symbol class"))
    };
    write_column(out, &classes.map(tag).collect::<io::Result<Vec<u8>>>()?)
}

fn text((start, end): Span) -> &'static str {
    &table::SYMBOL_TEXT[usize::from(start)..usize::from(end)]
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/format_symbols.rs");
    println!("cargo:rerun-if-changed=data/symbols.rs");
    println!("cargo:rerun-if-changed=data/unprintable.rs");
    println!("cargo:rerun-if-changed=src/class.rs");
    println!("cargo:rerun-if-changed=src/parse/tokens.rs");
    let out =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Missing OUT_DIR"))?);
    let mut raw = Vec::new();

    let symbols = table::SYMBOLS.iter();
    write_words(&mut raw, symbols.clone().map(|row| text(row.0)))?;
    write_classes(&mut raw, symbols.clone().map(|row| row.1))?;
    write_words(&mut raw, symbols.clone().map(|row| text(row.2)))?;
    // An empty inline text is the MathML text.
    if symbols
        .clone()
        .any(|row| text(row.3).is_empty() && !text(row.2).is_empty())
    {
        return Err(io::Error::other("empty inline text of a math symbol"));
    }
    let own_inline = |row: &(Span, class::Class, Span, Span)| {
        let inline = text(row.3);
        if inline == text(row.2) { "" } else { inline }
    };
    write_words(&mut raw, symbols.map(own_inline))?;

    write_numbers(&mut raw, table::CHARS.iter().map(|row| row.0.into()))?;
    write_classes(&mut raw, table::CHARS.iter().map(|row| row.1))?;

    write_words(&mut raw, table::VARIANTS.iter().map(|row| text(row.0)))?;
    let ends = table::VARIANTS.iter().map(|row| row.1.1);
    let starts = table::VARIANTS.iter().map(|row| row.1.0);
    if !starts.eq(std::iter::once(0)
        .chain(ends.clone())
        .take(table::VARIANTS.len()))
    {
        return Err(io::Error::other("a gap between two math variants"));
    }
    write_numbers(&mut raw, ends.map(u32::from))?;
    write_numbers(
        &mut raw,
        table::VARIANT_CHARS.iter().map(|row| row.0.into()),
    )?;
    write_numbers(
        &mut raw,
        table::VARIANT_CHARS.iter().map(|row| row.1.into()),
    )?;

    write_words(&mut raw, table::NEGATIONS.iter().map(|row| text(row.0)))?;
    write_words(&mut raw, table::NEGATIONS.iter().map(|row| text(row.1)))?;
    write_words(
        &mut raw,
        table::ACCENT_SYMBOLS.iter().map(|&span| text(span)),
    )?;
    write_words(&mut raw, table::DELIMITERS.iter().map(|&span| text(span)))?;
    write_words(&mut raw, table::SIZED.iter().map(|&span| text(span)))?;

    let ranges = unprintable::UNPRINTABLE.iter();
    write_numbers(&mut raw, ranges.flat_map(|&(start, end)| [start, end]))?;

    for rows in [
        format_symbols::TYPST,
        format_symbols::EQN,
        format_symbols::STARMATH,
    ] {
        let mut rows = rows.to_vec();
        rows.sort_by_key(|row| row.0);
        write_words(&mut raw, rows.iter().map(|row| row.0))?;
        write_words(&mut raw, rows.iter().map(|row| row.1))?;
    }

    write_words(&mut raw, tokens::TEMPLATES.into_iter())?;

    std::fs::write(out.join("symbols.zlib"), weavon_buildutil::zlib(&raw)?)
}
