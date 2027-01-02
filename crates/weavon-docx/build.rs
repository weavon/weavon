//! Packs the cold texts of `data/cold_slots.txt`.

#![forbid(unsafe_code)]

use std::io;

const SLOTS: &str = "data/cold_slots.txt";

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={SLOTS}");
    let source = std::fs::read_to_string(SLOTS)?;
    let slots: io::Result<Vec<_>> = source
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| slot(line).ok_or_else(|| io::Error::other(format!("{SLOTS}: {line:?}"))))
        .collect();
    weavon_buildutil::messages::pack_named(&slots?)
}

/// Reads a name and its text, which a tab separates.
fn slot(line: &str) -> Option<(String, String)> {
    let (name, encoded) = line.split_once('\t')?;
    let mut text = String::with_capacity(encoded.len());
    let mut chars = encoded.chars();
    while let Some(next) = chars.next() {
        text.push(match next {
            '\\' => match chars.next()? {
                '\\' => '\\',
                '0' => '\0',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                _ => return None,
            },
            plain => plain,
        });
    }
    Some((name.to_owned(), text))
}
