//! The MIME type of each file extension that Pandoc knows.
//!
//! `tools/mime-table/probe.py` writes the table, `data/mime.tsv`, from the
//! declared Pandoc oracle.

use std::sync::OnceLock;

/// Returns the MIME type for an extension without its leading dot.
///
/// Matches ASCII letters without regard to case. Returns `None` for an
/// extension that Pandoc does not know. For `gz`, remove that suffix and use the
/// extension of the remaining file name. Decompress `gz` and `svgz` in the
/// fetch layer.
pub fn by_extension(ext: &str) -> Option<&'static str> {
    let table = table();
    let index = table
        .rows
        .binary_search_by(|&(candidate, _)| {
            table
                .text(candidate)
                .bytes()
                .cmp(ext.bytes().map(|byte| byte.to_ascii_lowercase()))
        })
        .ok()?;
    table.rows.get(index).map(|&(_, mime)| table.text(mime))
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
    let table = table();
    table
        .rows
        .iter()
        .rfind(|&&(_, kind)| table.text(kind) == mime)
        .map(|&(ext, _)| table.text(ext))
}

/// Start and end byte offsets in the packed text.
type Span = (u16, u16);

#[derive(Default)]
struct Table {
    text: &'static str,
    rows: Vec<(Span, Span)>,
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| Table::load().unwrap_or_default())
}

impl Table {
    fn load() -> Option<Self> {
        let text = crate::cold_tables::get(crate::cold_tables::MIME_TYPES);
        let mut rows = Vec::new();
        let mut offset = 0usize;
        for line in text.split('\n') {
            if line.is_empty() {
                offset += 1;
                continue;
            }
            let tab = line.find('\t')?;
            let ext_start = u16::try_from(offset).ok()?;
            let ext_end = u16::try_from(offset + tab).ok()?;
            let mime_start = u16::try_from(offset + tab + 1).ok()?;
            let mime_end = u16::try_from(offset + line.len()).ok()?;
            rows.push(((ext_start, ext_end), (mime_start, mime_end)));
            offset += line.len() + 1;
        }
        Some(Self { text, rows })
    }

    fn text(&self, (start, end): Span) -> &'static str {
        self.text
            .get(usize::from(start)..usize::from(end))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> impl Iterator<Item = (&'static str, &'static str)> {
        let table = table();
        table
            .rows
            .iter()
            .map(move |&(extension, mime)| (table.text(extension), table.text(mime)))
    }

    #[test]
    fn the_cold_table_is_the_data_file() {
        let rows: Vec<(&str, &str)> = include_str!("../data/mime.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once('\t'))
            .collect();
        assert!(rows.len() > 1000);
        assert!(entries().eq(rows));
    }

    #[test]
    fn lookup_accepts_ascii_case_variants() {
        assert!(entries().zip(entries().skip(1)).all(|(a, b)| a.0 < b.0));
        for (extension, mime) in entries() {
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
