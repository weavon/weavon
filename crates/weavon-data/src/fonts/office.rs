//! Open fonts with the advance widths of the Office fonts that Word files
//! name. `weavon setup --fonts office` installs them, and a Word to PDF
//! conversion uses the open font of each named font that is not installed.
//! `tools/fonts/README.md` gives the measured widths of each pair.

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

/// The value of `weavon setup --fonts` that installs [`OFFICE_FONTS`].
pub const OFFICE_GROUP: &str = "office";

/// The SPDX licence expression of the pack [`OFFICE_GROUP`]. It names each
/// licence of [`OFFICE_FONTS`] once, in alphabetical order, joined with `AND`.
pub const OFFICE_PACK_LICENSE: &str = "Apache-2.0 AND OFL-1.1";

/// Returns the open font for the Office family `family`, compared without
/// case. Aptos has no open font with its widths, so it has no entry.
pub fn office_font(family: &str) -> Option<&'static OfficeFont> {
    let family = family.trim();
    OFFICE_FONTS
        .iter()
        .find(|font| font.office.eq_ignore_ascii_case(family))
}

const DESCRIPTION: &str = "an open font in place of an Office font";

/// The open fonts of `weavon setup --fonts office`.
pub const OFFICE_FONTS: &[OfficeFont] = &[
    OfficeFont {
        office: "Calibri",
        open: "Carlito",
        regular: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "Carlito-Regular.ttf",
            url: "https://raw.githubusercontent.com/google/fonts/605c9f29dd5770762bd7ee8ea8ac4ae7664b2b7b/ofl/carlito/Carlito-Regular.ttf",
            sha256: "f6418f708baede9789daef5d458c0f53d2a888af9820e8062934e504fedc6595",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: None,
        },
        bold: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "Carlito-Bold.ttf",
            url: "https://raw.githubusercontent.com/google/fonts/605c9f29dd5770762bd7ee8ea8ac4ae7664b2b7b/ofl/carlito/Carlito-Bold.ttf",
            sha256: "bb5d20f79b82599ec72983597437373a80f2d2085fa91fc144fd74e876a594db",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: None,
        },
        italics: &[
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "Carlito-Italic.ttf",
                url: "https://raw.githubusercontent.com/google/fonts/605c9f29dd5770762bd7ee8ea8ac4ae7664b2b7b/ofl/carlito/Carlito-Italic.ttf",
                sha256: "0b019225e58d702bfedcbd35c21696769f8ee115cb6343f84c2f240312450d1c",
                license: "OFL-1.1",
                description: DESCRIPTION,
                member: None,
            },
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "Carlito-BoldItalic.ttf",
                url: "https://raw.githubusercontent.com/google/fonts/605c9f29dd5770762bd7ee8ea8ac4ae7664b2b7b/ofl/carlito/Carlito-BoldItalic.ttf",
                sha256: "b32928186c119599e03ca6a1ffc680fdcb7fac95772f4b95d989cf6cd3861517",
                license: "OFL-1.1",
                description: DESCRIPTION,
                member: None,
            },
        ],
    },
    OfficeFont {
        office: "Cambria",
        open: "Caladea",
        regular: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "Caladea-Regular.ttf",
            url: "https://commondatastorage.googleapis.com/chromeos-localmirror/distfiles/crosextrafonts-20130214.tar.gz",
            sha256: "d2f6cad33f191e65b68bd74e6d4f7708080a41b32db635866109df3090265d91",
            license: "Apache-2.0",
            description: DESCRIPTION,
            member: Some("crosextrafonts-20130214/Caladea-Regular.ttf"),
        },
        bold: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "Caladea-Bold.ttf",
            url: "https://commondatastorage.googleapis.com/chromeos-localmirror/distfiles/crosextrafonts-20130214.tar.gz",
            sha256: "74eda4fc5ffba0d8dc4aa76d41499f5ab76168d9ed6141c6417064c6244db9b6",
            license: "Apache-2.0",
            description: DESCRIPTION,
            member: Some("crosextrafonts-20130214/Caladea-Bold.ttf"),
        },
        italics: &[
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "Caladea-Italic.ttf",
                url: "https://commondatastorage.googleapis.com/chromeos-localmirror/distfiles/crosextrafonts-20130214.tar.gz",
                sha256: "9c968bf60ba1e851cdfea77c71e3540c57792f77482dd241acc29d1425569c4e",
                license: "Apache-2.0",
                description: DESCRIPTION,
                member: Some("crosextrafonts-20130214/Caladea-Italic.ttf"),
            },
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "Caladea-BoldItalic.ttf",
                url: "https://commondatastorage.googleapis.com/chromeos-localmirror/distfiles/crosextrafonts-20130214.tar.gz",
                sha256: "f47a35ad6cd0efa9914d93f9d03c93e30c55da43674bccfabac73b3c0d522c01",
                license: "Apache-2.0",
                description: DESCRIPTION,
                member: Some("crosextrafonts-20130214/Caladea-BoldItalic.ttf"),
            },
        ],
    },
    OfficeFont {
        office: "Arial",
        open: "Liberation Sans",
        regular: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "LiberationSans-Regular.ttf",
            url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
            sha256: "76d04c18ea243f426b7de1f3ad208e927008f961dc5945e5aad352d0dfde8ee8",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: Some("liberation-fonts-ttf-2.1.5/LiberationSans-Regular.ttf"),
        },
        bold: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "LiberationSans-Bold.ttf",
            url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
            sha256: "788abee4c806d660e8aee46689dd8540cd4bb98da03dcc9d171ce3efd99a9173",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: Some("liberation-fonts-ttf-2.1.5/LiberationSans-Bold.ttf"),
        },
        italics: &[
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "LiberationSans-Italic.ttf",
                url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
                sha256: "e5bae5c4cde31f22142753855f4f8fb86da6ff39955ed3c0a11248b0d16948b0",
                license: "OFL-1.1",
                description: DESCRIPTION,
                member: Some("liberation-fonts-ttf-2.1.5/LiberationSans-Italic.ttf"),
            },
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "LiberationSans-BoldItalic.ttf",
                url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
                sha256: "698da70fc191cc5f33ad4d6d3fe830fe4624b898ea2e3169955928b7c491f1ee",
                license: "OFL-1.1",
                description: DESCRIPTION,
                member: Some("liberation-fonts-ttf-2.1.5/LiberationSans-BoldItalic.ttf"),
            },
        ],
    },
    OfficeFont {
        office: "Times New Roman",
        open: "Liberation Serif",
        regular: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "LiberationSerif-Regular.ttf",
            url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
            sha256: "058ea80864aef09a23f45cbec2bb5400bc3dfbdea01c3f10538a21fcb497fb74",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: Some("liberation-fonts-ttf-2.1.5/LiberationSerif-Regular.ttf"),
        },
        bold: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "LiberationSerif-Bold.ttf",
            url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
            sha256: "d754ba427cfe0bca54ae052384baa8f842da5bd6550ad4da024ac441e7a7d5ce",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: Some("liberation-fonts-ttf-2.1.5/LiberationSerif-Bold.ttf"),
        },
        italics: &[
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "LiberationSerif-Italic.ttf",
                url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
                sha256: "0e3dea9f8d613e006ccfa62201f33e265d19167bd0907725c3e145368b04fc2e",
                license: "OFL-1.1",
                description: DESCRIPTION,
                member: Some("liberation-fonts-ttf-2.1.5/LiberationSerif-Italic.ttf"),
            },
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "LiberationSerif-BoldItalic.ttf",
                url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
                sha256: "f17db8af71e24d2066b587546021d4f0b296be389512b658dec3c09affeb11a7",
                license: "OFL-1.1",
                description: DESCRIPTION,
                member: Some("liberation-fonts-ttf-2.1.5/LiberationSerif-BoldItalic.ttf"),
            },
        ],
    },
    OfficeFont {
        office: "Courier New",
        open: "Liberation Mono",
        regular: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "LiberationMono-Regular.ttf",
            url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
            sha256: "f2b83c763e8afd21709333370bed4774337fae82267937e2b5aea7e2fbd922c1",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: Some("liberation-fonts-ttf-2.1.5/LiberationMono-Regular.ttf"),
        },
        bold: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "LiberationMono-Bold.ttf",
            url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
            sha256: "bd62a0672d0b9b6710b01df434c80ad54fa5f0835207eb7b17b7a761463067bb",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: Some("liberation-fonts-ttf-2.1.5/LiberationMono-Bold.ttf"),
        },
        italics: &[
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "LiberationMono-Italic.ttf",
                url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
                sha256: "605c01c711b44480a7508d349dfbf3264e81fa43d69e61cfa7d10b86e764c4d1",
                license: "OFL-1.1",
                description: DESCRIPTION,
                member: Some("liberation-fonts-ttf-2.1.5/LiberationMono-Italic.ttf"),
            },
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "LiberationMono-BoldItalic.ttf",
                url: "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz",
                sha256: "79451f3c09fe25116098853b7a2ca6e2436220ccc11af022979adbcf195be130",
                license: "OFL-1.1",
                description: DESCRIPTION,
                member: Some("liberation-fonts-ttf-2.1.5/LiberationMono-BoldItalic.ttf"),
            },
        ],
    },
    OfficeFont {
        office: "Georgia",
        open: "Gelasio",
        regular: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "Gelasio-Regular.ttf",
            url: "https://raw.githubusercontent.com/SorkinType/Gelasio/7ab20e7e5c42791e603b9ee3201a0b49849cfdb2/fonts/ttf/Gelasio-Regular.ttf",
            sha256: "48c797fbe0e07c48a18cb962e7bdfa23f19618327dddf54093265328dc9eb39d",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: None,
        },
        bold: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "Gelasio-Bold.ttf",
            url: "https://raw.githubusercontent.com/SorkinType/Gelasio/7ab20e7e5c42791e603b9ee3201a0b49849cfdb2/fonts/ttf/Gelasio-Bold.ttf",
            sha256: "e0ef3addf1acf35f5c6aef2be00d0a2c01363bf70a5950e16650976051a0c462",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: None,
        },
        italics: &[
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "Gelasio-Italic.ttf",
                url: "https://raw.githubusercontent.com/SorkinType/Gelasio/7ab20e7e5c42791e603b9ee3201a0b49849cfdb2/fonts/ttf/Gelasio-Italic.ttf",
                sha256: "1d8bda4ff258bb8251eae4f7d7500c8d97d084136192bb264bc2305168765d1b",
                license: "OFL-1.1",
                description: DESCRIPTION,
                member: None,
            },
            FontPackSpec {
                id: OFFICE_GROUP,
                filename: "Gelasio-BoldItalic.ttf",
                url: "https://raw.githubusercontent.com/SorkinType/Gelasio/7ab20e7e5c42791e603b9ee3201a0b49849cfdb2/fonts/ttf/Gelasio-BoldItalic.ttf",
                sha256: "aa87e21b46aef3dcb50a68dc6e1946f0c0a9819d067e4be6a98a6daa8f5b3c16",
                license: "OFL-1.1",
                description: DESCRIPTION,
                member: None,
            },
        ],
    },
    OfficeFont {
        office: "Segoe UI",
        open: "Selawik",
        regular: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "selawk.ttf",
            url: "https://github.com/microsoft/Selawik/releases/download/1.01/Selawik_Release.zip",
            sha256: "e9d98518d8ac2817782a9a382430463a2e0793ea68350b695bb727d9a830ee1c",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: Some("selawk.ttf"),
        },
        bold: FontPackSpec {
            id: OFFICE_GROUP,
            filename: "selawkb.ttf",
            url: "https://github.com/microsoft/Selawik/releases/download/1.01/Selawik_Release.zip",
            sha256: "f0db5e174a90e0956ad7d2844bdca1d5e6da92ec65b2c04e57ba9b180668c904",
            license: "OFL-1.1",
            description: DESCRIPTION,
            member: Some("selawkb.ttf"),
        },
        italics: &[],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_office_font_file_is_pinned_and_open() {
        let mut names = Vec::new();
        let mut licenses = Vec::new();
        for font in OFFICE_FONTS {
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
