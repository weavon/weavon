//! Open fonts with the advance widths of the Office fonts that Word files
//! name. `weavon setup --fonts office` installs them, and a Word to PDF
//! conversion uses the open font of each named font that is not installed.
//! `tools/fonts/README.md` gives the measured widths of each pair.

use std::sync::OnceLock;

use super::FontPackSpec;

/// An open font with the advance widths of one Office font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OfficeFont {
    /// The family name that a Word file names, for example `Calibri`.
    pub office: &'static str,
    /// The family name of the open font, for example `Carlito`.
    pub open: &'static str,
    /// The Regular face.
    pub regular: FontPackSpec,
    /// The Bold face.
    pub bold: FontPackSpec,
    /// The Italic and Bold Italic faces, when the open font has them.
    pub italics: &'static [FontPackSpec],
}

impl OfficeFont {
    /// Each file of the font: Regular, Bold, then the italic faces.
    pub fn files(&self) -> impl Iterator<Item = &FontPackSpec> {
        [&self.regular, &self.bold]
            .into_iter()
            .chain(self.italics.iter())
    }
}

/// The value of `weavon setup --fonts` that installs [`office_fonts`].
pub const OFFICE_GROUP: &str = "office";

/// The SPDX licence expression of the pack [`OFFICE_GROUP`]. It names each
/// licence of [`office_fonts`] once, in alphabetical order, joined with `AND`.
pub const OFFICE_PACK_LICENSE: &str = "Apache-2.0 AND OFL-1.1";

/// Returns the open font for the Office family `family`, compared without
/// case. Aptos has no open font with its widths, so it has no entry.
pub fn office_font(family: &str) -> Option<&'static OfficeFont> {
    let family = family.trim();
    office_fonts()
        .iter()
        .find(|font| font.office.eq_ignore_ascii_case(family))
}

const DESCRIPTION: &str = "an open font in place of an Office font";

/// The open fonts of `weavon setup --fonts office`.
pub fn office_fonts() -> &'static [OfficeFont] {
    static FONTS: OnceLock<Vec<OfficeFont>> = OnceLock::new();
    FONTS.get_or_init(|| {
        struct Pending {
            office: &'static str,
            open: &'static str,
            regular: Option<FontPackSpec>,
            bold: Option<FontPackSpec>,
            italics: Vec<FontPackSpec>,
        }
        let mut pending: Vec<Pending> = Vec::new();
        for line in crate::blob::text(crate::blob::OFFICE_FONTS).lines() {
            let mut cols = line.split('\t');
            let (
                Some(office),
                Some(open),
                Some(role),
                Some(filename),
                Some(url),
                Some(sha256),
                Some(license),
            ) = (
                cols.next(),
                cols.next(),
                cols.next(),
                cols.next(),
                cols.next(),
                cols.next(),
                cols.next(),
            )
            else {
                continue;
            };
            let member = cols.next();
            let spec = FontPackSpec {
                id: OFFICE_GROUP,
                filename,
                url,
                sha256,
                license,
                description: DESCRIPTION,
                member,
            };
            let entry = match pending.last_mut() {
                Some(last) if last.office == office => last,
                _ => {
                    pending.push(Pending {
                        office,
                        open,
                        regular: None,
                        bold: None,
                        italics: Vec::new(),
                    });
                    let idx = pending.len() - 1;
                    &mut pending[idx]
                }
            };
            match role {
                "r" => entry.regular = Some(spec),
                "b" => entry.bold = Some(spec),
                _ => entry.italics.push(spec),
            }
        }
        pending
            .into_iter()
            .filter_map(|p| {
                let italics: &'static [FontPackSpec] = if p.italics.is_empty() {
                    &[]
                } else {
                    p.italics.leak()
                };
                Some(OfficeFont {
                    office: p.office,
                    open: p.open,
                    regular: p.regular?,
                    bold: p.bold?,
                    italics,
                })
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_office_font_file_is_pinned_and_open() {
        let mut names = Vec::new();
        let mut licenses = Vec::new();
        for font in office_fonts() {
            for file in font.files() {
                assert_eq!(file.id, OFFICE_GROUP);
                assert_eq!(file.sha256.len(), 64, "{}", file.filename);
                assert!(file.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
                assert!(file.url.starts_with("https://"), "{}", file.url);
                licenses.push(file.license);
                let named_by_url = file.url.ends_with(file.filename);
                assert_eq!(named_by_url, file.member.is_none(), "{}", file.filename);
                assert!(!names.contains(&file.filename), "{}", file.filename);
                names.push(file.filename);
            }
        }
        assert_eq!(names.len(), 26);
        licenses.sort_unstable();
        licenses.dedup();
        assert_eq!(licenses.join(" AND "), OFFICE_PACK_LICENSE);
    }

    #[test]
    fn the_office_family_finds_its_open_font() {
        let open = |family| office_font(family).map(|font| font.open);
        assert_eq!(open("calibri"), Some("Carlito"));
        assert_eq!(open(" Times New Roman "), Some("Liberation Serif"));
        assert_eq!(open("Segoe UI"), Some("Selawik"));
        assert_eq!(open("Aptos"), None);
        assert_eq!(open("Carlito"), None);
    }
}
