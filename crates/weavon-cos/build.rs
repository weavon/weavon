//! Packs the lookup tables of `data` and the cold messages.

#![forbid(unsafe_code)]

#[cfg(feature = "document")]
fn main() -> std::io::Result<()> {
    use weavon_buildutil::messages;

    const TABLES: [(&str, &str); 9] = [
        ("NAMES_SYNTAX", " "),
        ("XMP_SCHEMAS", "\n"),
        ("XMP_STRUCTURES", "\n"),
        ("XMP_VALUE_TYPES", " "),
        ("GLYPH_TEXT", ""),
        ("CMAP_SYNTAX", " "),
        ("INFLECTION_SUFFIXES", " "),
        ("COMPOUND_PAIRS", " "),
        ("COMPOUND_PREFIXES", " "),
    ];
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data");
    let mut texts = Vec::new();
    for (name, separator) in TABLES {
        let path = format!("data/{}.txt", name.to_ascii_lowercase());
        let source = std::fs::read_to_string(path)?;
        let rows = source
            .lines()
            .filter(|row| !row.is_empty() && !row.starts_with('#'));
        texts.push((name.to_owned(), rows.collect::<Vec<_>>().join(separator)));
    }
    messages::pack_named(&texts)?;
    messages::pack(&["cold!(", "say!("])
}

#[cfg(not(feature = "document"))]
fn main() {}
