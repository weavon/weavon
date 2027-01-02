//! Collects and packs the message texts that the macros of a crate name.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

/// Separates the packed messages.
const SEPARATOR: &str = "\u{c}";

/// Returns the folder that the environment variable `name` of a build script names.
pub fn folder(name: &str) -> io::Result<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other(format!("{name} is missing")))
}

/// Collects the texts of `macros` and packs them to `$OUT_DIR/messages.zlib`.
///
/// A command that succeeds can also name a message, so the pool is a zlib
/// stream, which unpacks much faster than an LZMA stream.
pub fn pack(macros: &[&str]) -> io::Result<()> {
    let texts = collect("messages", macros)?.join(SEPARATOR);
    std::fs::write(
        folder("OUT_DIR")?.join("messages.zlib"),
        crate::zlib(texts.as_bytes())?,
    )
}

/// Packs `texts` to `$OUT_DIR/named_texts.zlib`, and writes the index of each text
/// to `$OUT_DIR/named_texts.rs` as a constant with its name. A name that starts
/// with `_` gets no constant.
pub fn pack_named(texts: &[(String, String)]) -> io::Result<()> {
    let mut constants = String::new();
    for (index, (name, text)) in texts.iter().enumerate() {
        if text.contains(SEPARATOR) {
            return Err(io::Error::other(format!("{name} has a reserved separator")));
        }
        if !name.starts_with('_') {
            constants.push_str(&format!("pub(crate) const {name}: usize = {index};\n"));
        }
    }
    let texts: Vec<&str> = texts.iter().map(|(_, text)| text.as_str()).collect();
    let out = folder("OUT_DIR")?;
    std::fs::write(out.join("named_texts.rs"), constants)?;
    std::fs::write(
        out.join("named_texts.zlib"),
        crate::zlib(texts.join(SEPARATOR).as_bytes())?,
    )
}

/// Writes the texts of `macros` in `src` to `$OUT_DIR/{table}.rs` as a sorted
/// slice, and returns them in that order.
///
/// The text of a macro is its first string literal, before which only other
/// plain arguments can be. A macro with a computed text is not a message.
pub fn collect(table: &str, macros: &[&str]) -> io::Result<Vec<String>> {
    println!("cargo:rerun-if-changed=src");
    let mut texts = BTreeSet::new();
    scan(
        &folder("CARGO_MANIFEST_DIR")?.join("src"),
        macros,
        &mut texts,
    )?;
    let texts: Vec<String> = texts.into_iter().collect();
    if texts.iter().any(|text| text.contains(SEPARATOR)) {
        return Err(io::Error::other("a message has a reserved separator"));
    }
    std::fs::write(
        folder("OUT_DIR")?.join(format!("{table}.rs")),
        format!("&{texts:?}"),
    )?;
    Ok(texts)
}

fn scan(path: &Path, macros: &[&str], texts: &mut BTreeSet<String>) -> io::Result<()> {
    if path.is_dir() {
        for entry in std::fs::read_dir(path)? {
            scan(&entry?.path(), macros, texts)?;
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        let source = std::fs::read_to_string(path)?.replace("\r\n", "\n");
        for name in macros {
            for (at, _) in source.match_indices(name) {
                let Some((before, literal)) = source[at + name.len()..].split_once('"') else {
                    continue;
                };
                if before.contains([')', ';', '$']) {
                    continue;
                }
                let hashes = before.trim_start_matches(|c| c != '#');
                let text = if before.ends_with(&format!("r{hashes}")) {
                    literal
                        .split_once(&format!("\"{hashes}"))
                        .map(|(text, _)| text.to_owned())
                } else {
                    string_value(literal)
                };
                texts.insert(text.ok_or_else(|| {
                    io::Error::other(format!("{}: bad text after {name}", path.display()))
                })?);
            }
        }
    }
    Ok(())
}

/// Returns the value of a string literal from after its first quote.
fn string_value(literal: &str) -> Option<String> {
    let mut value = String::new();
    let mut rest = literal.chars();
    loop {
        match rest.next()? {
            '"' => return Some(value),
            '\\' => match rest.next()? {
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                '0' => value.push('\0'),
                'x' => {
                    let digits: String = rest.by_ref().take(2).collect();
                    value.push(char::from(u8::from_str_radix(&digits, 16).ok()?));
                }
                'u' => {
                    let (digits, after) = rest.as_str().strip_prefix('{')?.split_once('}')?;
                    value.push(char::from_u32(u32::from_str_radix(digits, 16).ok()?)?);
                    rest = after.chars();
                }
                '\n' => rest = rest.as_str().trim_start().chars(),
                same @ ('"' | '\\' | '\'') => value.push(same),
                _ => return None,
            },
            same => value.push(same),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_literal_gives_the_value_that_the_compiler_gives() {
        for (literal, value) in [
            (r#"plain {} text" tail"#, "plain {} text"),
            (r#"a\n\r\t\\\"\'b""#, "a\n\r\t\\\"'b"),
            (r#"\x41\u{2014}\u{e9}""#, "A\u{2014}\u{e9}"),
            ("two \\\n      lines\"", "two lines"),
        ] {
            assert_eq!(string_value(literal).as_deref(), Some(value), "{literal}");
        }
        assert_eq!(string_value("no end"), None);
        assert_eq!(string_value(r#"\q""#), None);
    }

    #[test]
    fn a_scan_finds_plain_raw_and_later_texts() {
        let folder = std::env::temp_dir().join(format!("weavon-messages-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let source = concat!(
            "cold!(\"one\"); cold!(\n    \"two\"\n); cold!(r#\"<a b=\"c\">\"#); ",
            "fmt_cold!(f, \"three\"); cold!(name); other!(\"four\"); ",
            "macro_rules! m { ($t:literal) => { cold!($t) }; (\"five\") => {} }",
        );
        std::fs::write(folder.join("a.rs"), source).expect("a source");
        let mut texts = BTreeSet::new();
        let result = scan(&folder, &["cold!("], &mut texts);
        std::fs::remove_dir_all(&folder).expect("no folder");
        result.expect("a scan");
        assert_eq!(
            texts.into_iter().collect::<Vec<_>>(),
            ["<a b=\"c\">", "one", "three", "two"]
        );
    }
}
