//! The embedded core fonts, the sRGB ICC profile and the optional font packs.
//!
//! The core fonts are subsets of the Croscore fonts Arimo (regular and bold)
//! and Cousine (regular) under the Apache-2.0 licence. Together they cover
//! WGL4, Latin Extended-B, Latin Extended Additional (including Vietnamese),
//! Combining Diacritical Marks, Greek and polytonic Greek Extended, Cyrillic,
//! Hebrew, and common math symbols without hinting. `weavon-font` made them
//! with its own subsetter (the `croscore_subset` example). The ICC profile
//! comes from `tools/icc_gen.py` (MIT).
//!
//! The build compresses the files in one bundle. The crate decompresses and
//! caches the bundle on the first request.

use std::sync::OnceLock;

mod office;
mod truetype;
pub use office::{OFFICE_FONTS, OFFICE_GROUP, OFFICE_PACK_LICENSE, OfficeFont, office_font};

static FONTS_BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fonts-bundle.lzma"));

fn bundle() -> &'static [Vec<u8>; 4] {
    static CELL: OnceLock<[Vec<u8>; 4]> = OnceLock::new();
    CELL.get_or_init(|| {
        crate::lzma_decompress_prefix(FONTS_BUNDLE, usize::MAX)
            .and_then(|bundle| truetype::unpack(&bundle))
            .unwrap_or_default()
    })
}

fn slice_at(index: usize) -> &'static [u8] {
    bundle().get(index).map_or(&[], Vec::as_slice)
}

/// Returns the Arimo Regular subset (TrueType, Apache-2.0).
pub fn arimo_regular() -> &'static [u8] {
    slice_at(0)
}

/// Returns the Arimo Bold subset (TrueType, Apache-2.0).
pub fn arimo_bold() -> &'static [u8] {
    slice_at(1)
}

/// Returns the Cousine Regular subset (monospaced TrueType, Apache-2.0).
pub fn cousine_regular() -> &'static [u8] {
    slice_at(2)
}

/// Returns the ICC v2.1 sRGB display profile (MIT).
pub fn srgb_v2_icc() -> &'static [u8] {
    slice_at(3)
}

/// Returns the compressed size in bytes of the three core fonts and the
/// ICC profile together, as the binary embeds them.
pub fn compressed_size() -> usize {
    FONTS_BUNDLE.len()
}

/// A font pack that the program can download on demand.
///
/// The URL names an exact commit, so its content does not change. A
/// download must have the SHA-256 digest `sha256`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontPackSpec {
    /// The pack name, for example `cjk`.
    pub id: &'static str,
    /// The file name of the font.
    pub filename: &'static str,
    /// The download URL at a fixed commit.
    pub url: &'static str,
    /// The SHA-256 digest of the file in lowercase hexadecimal.
    pub sha256: &'static str,
    /// The SPDX licence identifier.
    pub license: &'static str,
    /// What the pack covers.
    pub description: &'static str,
    /// The path of the font file in the archive at `url`, or `None` when
    /// `url` is the font file. `sha256` is the digest of the font file.
    pub member: Option<&'static str>,
}

/// The font packs for scripts that the core fonts do not cover, in the
/// default fallback order of the embedded PDF engine. The engine moves the
/// pack of the document's CJK language first.
///
/// Each file is a static TrueType or name-keyed OpenType font, because the
/// engine cannot embed CID-keyed CFF fonts and the default instance of a
/// variable CJK font is often its thinnest weight.
pub const FONT_PACKS: &[FontPackSpec] = &[
    FontPackSpec {
        id: "japanese",
        filename: "Kosugi-Regular.ttf",
        url: "https://raw.githubusercontent.com/google/fonts/9fc4eac722cec1cbb58b3c85c2f687bc39eda180/apache/kosugi/Kosugi-Regular.ttf",
        sha256: "f5e81d6a6b865d9b88c54d2d3c16bcaa3b239dfcefaf2a62976ac9dc7574bab7",
        license: "Apache-2.0",
        description: "Kosugi Regular: Japanese kana and JIS kanji",
        member: None,
    },
    FontPackSpec {
        id: "chinese",
        filename: "ChocolateClassicalSans-Regular.ttf",
        url: "https://raw.githubusercontent.com/google/fonts/4662aa00aa3cbe69de11428b65ead922c2ab9683/ofl/chocolateclassicalsans/ChocolateClassicalSans-Regular.ttf",
        sha256: "e6345f3d92c7a9b7044c31a87d9b61f50220b08c0f1dcc2736e94c2aa587ce03",
        license: "OFL-1.1",
        description: "Chocolate Classical Sans Regular: Simplified and Traditional Chinese (GB 2312 and Big5 ideographs)",
        member: None,
    },
    FontPackSpec {
        id: "korean",
        filename: "NanumGothic-Regular.ttf",
        url: "https://raw.githubusercontent.com/google/fonts/4662aa00aa3cbe69de11428b65ead922c2ab9683/ofl/nanumgothic/NanumGothic-Regular.ttf",
        sha256: "76f45ef4a6bcff344c837c95a7dcc26e017e38b5846d5ae0cdcb5b86be2e2d31",
        license: "OFL-1.1",
        description: "Nanum Gothic Regular: Korean Hangul (all 11,172 syllables)",
        member: None,
    },
    FontPackSpec {
        id: "arabic",
        filename: "DroidNaskh-Regular.ttf",
        url: "https://raw.githubusercontent.com/google/fonts/90abd17b4f97671435798b6147b698aa9087612f/apache/droidarabicnaskh/DroidNaskh-Regular.ttf",
        sha256: "5f8a99466db9566c5248677741870b3d15c678d9c6e53bf803bc908063f0848b",
        license: "Apache-2.0",
        description: "Droid Naskh Regular: Arabic script",
        member: None,
    },
    FontPackSpec {
        id: "math",
        filename: "STIXTwoMath-Regular.otf",
        url: "https://raw.githubusercontent.com/stipub/stixfonts/744a22a4dd626cd14d75728aef34fc8ad7c85db0/fonts/static_otf/STIXTwoMath-Regular.otf",
        sha256: "3a5f3f26f40d5698b3c62dd085d48d6663696a3f80825aab8b553d5097518e8c",
        license: "OFL-1.1",
        description: "STIX Two Math: OpenType MATH font with CFF outlines",
        member: None,
    },
];

/// The names that select more than one font pack, with the packs that
/// each one selects. `cjk` selects all packs for Chinese, Japanese and
/// Korean text.
pub const FONT_PACK_GROUPS: &[(&str, &[&str])] = &[
    ("cjk", &["japanese", "chinese", "korean"]),
    ("hangul", &["korean"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("data")
            .join(name);
        std::fs::read(path).unwrap_or_default()
    }

    #[test]
    fn each_blob_inflates_to_its_source() {
        type Getter = fn() -> &'static [u8];
        let cases: [(&str, Getter); 4] = [
            ("fonts/arimo-regular.ttf", arimo_regular),
            ("fonts/arimo-bold.ttf", arimo_bold),
            ("fonts/cousine-regular.ttf", cousine_regular),
            ("srgb_v2.icc", srgb_v2_icc),
        ];
        for (name, get) in cases {
            let expected = source(name);
            assert!(!expected.is_empty(), "{name}");
            assert_eq!(get(), expected.as_slice(), "{name}");
            // The second call gives the cached bytes.
            assert_eq!(get().as_ptr(), get().as_ptr(), "{name}");
        }
    }

    #[test]
    fn compressed_blobs_fit_the_size_budget() {
        let total = compressed_size();
        assert!(total <= 115_000, "{total}");
        assert!(total > 0);
    }

    #[test]
    fn fonts_are_truetype_files() {
        for font in [arimo_regular(), arimo_bold(), cousine_regular()] {
            assert_eq!(font.get(..4), Some(&[0, 1, 0, 0][..]));
        }
    }

    #[test]
    fn icc_profile_header_is_valid() {
        let icc = srgb_v2_icc();
        let size = icc
            .get(..4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        assert_eq!(size, u32::try_from(icc.len()).ok());
        assert_eq!(icc.get(8..12), Some(&[2, 0x10, 0, 0][..]));
        assert_eq!(icc.get(12..24), Some(&b"mntrRGB XYZ "[..]));
        assert_eq!(icc.get(36..40), Some(&b"acsp"[..]));
        assert!(icc.len() < 1024);
    }

    #[test]
    fn font_packs_are_pinned() {
        let ids: Vec<&str> = FONT_PACKS.iter().map(|p| p.id).collect();
        assert_eq!(ids, ["japanese", "chinese", "korean", "arabic", "math"]);
        for pack in FONT_PACKS {
            assert_eq!(pack.sha256.len(), 64, "{}", pack.id);
            assert!(
                pack.sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            );
            assert!(pack.url.starts_with("https://raw.githubusercontent.com/"));
            assert!(pack.url.ends_with(pack.filename), "{}", pack.id);
            // The URL has a full 40-digit commit after the owner and repository.
            let commit = pack.url.split('/').nth(5).unwrap_or_default();
            assert_eq!(commit.len(), 40, "{}", pack.id);
            assert!(commit.bytes().all(|b| b.is_ascii_hexdigit()));
            assert!(
                matches!(pack.license, "Apache-2.0" | "OFL-1.1"),
                "{}",
                pack.id
            );
        }
    }

    #[test]
    fn each_group_names_known_packs() {
        for (group, members) in FONT_PACK_GROUPS {
            assert!(!members.is_empty(), "{group}");
            assert!(FONT_PACKS.iter().all(|pack| pack.id != *group), "{group}");
            for member in *members {
                assert!(FONT_PACKS.iter().any(|pack| pack.id == *member), "{member}");
            }
        }
        let cjk = FONT_PACK_GROUPS.iter().find(|(name, _)| *name == "cjk");
        assert_eq!(
            cjk.map(|(_, members)| *members),
            Some(&["japanese", "chinese", "korean"][..])
        );
    }
}
