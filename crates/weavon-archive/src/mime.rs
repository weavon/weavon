//! The MIME type of each file extension that Pandoc knows.
//!
//! `tools/mime-table/probe.py` writes the table, `data/mime.tsv`, from the
//! declared Pandoc oracle.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Returns the MIME type for an extension without its leading dot.
///
/// Matches ASCII letters without regard to case. Returns `None` for an
/// extension that Pandoc does not know. For `gz`, remove that suffix and use the
/// extension of the remaining file name. Decompress `gz` and `svgz` in the
/// fetch layer.
pub fn by_extension(ext: &str) -> Option<&'static str> {
    static TABLE: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    let table = TABLE.get_or_init(|| rows().collect());
    table.get(ext.to_ascii_lowercase().as_str()).copied()
}

/// Returns the MIME type for the extension of a file path: the text after
/// the last dot of the file name, also when the dot is its first character.
pub fn by_path(path: &str) -> Option<&'static str> {
    let name = std::path::Path::new(path).file_name()?.to_str()?;
    by_extension(name.rsplit_once('.')?.1)
}

/// Returns the file extension that Pandoc gives a MIME type: the last
/// extension of the type in the table, or the exception that the oracle
/// shows for it, for example `jpg` for `image/jpeg` and `so` for
/// `application/octet-stream`.
pub fn preferred_extension(mime: &str) -> Option<&'static str> {
    let mime = mime.split(';').next()?;
    let mut parts = crate::cold_tables::get(crate::cold_tables::MIME_EXCEPTIONS).split('\0');
    while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
        if k == mime {
            return Some(v);
        }
    }
    let line = lines().find(|line| line.split('\t').next() == Some(mime))?;
    extensions(line).last()
}

/// The lines of the table. `build.rs` writes one for each MIME type: the type
/// and its extensions.
fn lines() -> impl Iterator<Item = &'static str> {
    crate::cold_tables::get(crate::cold_tables::MIME_TYPES).lines()
}

/// The extensions of a line, in their order. An empty one is the last part of
/// the type.
fn extensions(line: &'static str) -> impl Iterator<Item = &'static str> {
    let mut parts = line.split('\t');
    let mime = parts.next().unwrap_or_default();
    let own = mime.rsplit(['/', '.', '-']).next().unwrap_or_default();
    parts.map(move |ext| if ext.is_empty() { own } else { ext })
}

/// Each extension with its MIME type.
fn rows() -> impl Iterator<Item = (&'static str, &'static str)> {
    lines().flat_map(|line| {
        let mime = line.split('\t').next().unwrap_or_default();
        extensions(line).map(move |ext| (ext, mime))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cold_table_is_the_data_file() {
        let rows: Vec<_> = include_str!("../data/mime.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once('\t'))
            .collect();
        assert!(rows.len() > 1000);
        let mut entries: Vec<_> = super::rows().collect();
        entries.sort_unstable();
        assert_eq!(entries, rows);
    }

    #[test]
    fn lookup_accepts_ascii_case_variants() {
        for (extension, mime) in rows() {
            assert_eq!(by_extension(extension), Some(mime));
            assert_eq!(by_extension(&extension.to_ascii_uppercase()), Some(mime));
            assert_eq!(by_extension(&format!("{extension}\0")), None);
        }
        assert_eq!(by_path("assets/diagram.SvGz"), Some("image/svg+xml"));
        assert_eq!(by_path("assets/image.PNG"), Some("image/png"));
    }

    #[test]
    fn the_table_holds_each_extension_that_pandoc_knows_and_no_other() {
        assert_eq!(by_extension("pem"), Some("application/x-x509-ca-cert"));
        assert_eq!(by_extension("bak"), Some("application/x-trash"));
        assert_eq!(by_extension("key"), Some("application/pgp-keys"));
        assert_eq!(preferred_extension("application/x-trash"), Some("sik"));
        assert_eq!(by_extension("yaml"), None);
        assert_eq!(by_extension("heic"), None);
    }

    #[test]
    fn a_name_that_starts_with_a_dot_is_an_extension() {
        assert_eq!(by_path(".png"), Some("image/png"));
        assert_eq!(by_path("assets/.png"), Some("image/png"));
    }

    #[test]
    fn unknown_or_missing_extension_returns_none() {
        for path in ["diagram.svg.gz", "assets.v1/diagram", "name.unknown"] {
            assert_eq!(by_path(path), None);
        }
        assert_eq!(by_extension(".png"), None);
    }
}
