//! Builds the word lists and the VP8 tables.

use std::fmt::Write as _;
use std::io;
use std::{env, fs, path::PathBuf};

use weavon_buildutil::zlib;

const VP8_SRC: &str = "src/embedded/image_decode/vp8_tables_src.rs";

const COLD_TEXTS: &[(&str, &str)] = &[
    (
        "PDFUA_EXTENSION",
        "<rdf:Description rdf:about=\"\" \
xmlns:pdfaExtension=\"http://www.aiim.org/pdfa/ns/extension/\" \
xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\" \
xmlns:pdfaProperty=\"http://www.aiim.org/pdfa/ns/property#\">\n\
<pdfaExtension:schemas><rdf:Bag><rdf:li rdf:parseType=\"Resource\">\
<pdfaSchema:schema>PDF/UA Universal Accessibility Schema</pdfaSchema:schema>\
<pdfaSchema:namespaceURI>http://www.aiim.org/pdfua/ns/id/</pdfaSchema:namespaceURI>\
<pdfaSchema:prefix>pdfuaid</pdfaSchema:prefix>\
<pdfaSchema:property><rdf:Seq><rdf:li rdf:parseType=\"Resource\">\
<pdfaProperty:name>part</pdfaProperty:name>\
<pdfaProperty:valueType>Integer</pdfaProperty:valueType>\
<pdfaProperty:category>internal</pdfaProperty:category>\
<pdfaProperty:description>Indicates, which part of ISO 14289 standard is followed</pdfaProperty:description>\
</rdf:li></rdf:Seq></pdfaSchema:property>\
</rdf:li></rdf:Bag></pdfaExtension:schemas>\n\
</rdf:Description>\n",
    ),
    (
        "INFLECTION_SUFFIXES",
        "ed er es ly ing ish ize ise ment ness tion sion ity ive ous ful less able ible al ic ism ist ary ory ery ate ify ant ent ance ence ple ples ply plied plier tude nym que cs",
    ),
    (
        "COMPOUND_PAIRS",
        "read-only write-only open-source long-term short-term full-text high-level low-level in-place run-time compile-time line-wrap half-width full-width plain-text two-column pre-release co-author built-in real-time real-world real-life multi-page multi-column multi-line multi-pass multi-byte multi-step multi-thread multi-part multi-level multi-platform multi-language multi-tenant multi-stage multi-user multi-word multi-cell multi-row multi-file multi-format single-byte single-line single-page single-pass single-column single-thread single-quoted double-quoted double-sided double-click double-check triple-quoted first-class first-party first-line second-class second-hand third-party left-align left-hand left-to right-align right-hand right-to anti-alias anti-pattern anti-virus anti-hero anti-war anti-lock anti-theft anti-spam anti-fraud anti-cheat anti-tamper anti-rollback anti-malware anti-phishing anti-corrupt anti-competit anti-social anti-aging anti-depress anti-histamin anti-bacteri anti-fungal anti-viral anti-climax anti-clockwise",
    ),
    (
        "COMPOUND_PREFIXES",
        "cross self well non twenty thirty forty fifty sixty seventy eighty ninety zero vice quasi pseudo utf pdf cmyk srgb ascii html css xml json api cli url",
    ),
    (
        "STANDARD_TAGS",
        "Annot Art Artifact Aside BibEntry BlockQuote Caption Code Div Document DocumentFragment Em FENote Figure Form Formula H H1 H2 H3 H4 H5 H6 Index L LBody LI Lbl Link NonStruct Note P Part Private Quote RB RP RT Reference Ruby Sect Span Strong Sub TBody TD TFoot TH THead TOC TOCI TR Table Title WP WT Warichu",
    ),
    (
        "INLINE_TAGS",
        "Annot Em Figure Formula Link Quote RB RP RT Reference Ruby Span Strong Sub WP WT Warichu",
    ),
    (
        "CONTAINER_TAGS",
        "Art Aside Document DocumentFragment Index NonStruct Part Private Sect TOC",
    ),
];

mod vp8_src {
    include!("src/embedded/image_decode/vp8_tables_src.rs");

    pub(crate) fn serialize() -> Vec<u8> {
        let mut raw = Vec::with_capacity(256 + 256 + 1056 + 1056 + 900);
        for v in VP8_DC_QLOOKUP {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        for v in VP8_AC_QLOOKUP {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        for a in VP8_DEFAULT_COEFF_PROBS {
            for b in a {
                for c in b {
                    raw.extend_from_slice(&c);
                }
            }
        }
        for a in VP8_COEFF_UPDATE_PROBS {
            for b in a {
                for c in b {
                    raw.extend_from_slice(&c);
                }
            }
        }
        for a in VP8_KF_BMODE_PROBS {
            for b in a {
                raw.extend_from_slice(&b);
            }
        }
        raw
    }
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed={VP8_SRC}");
    let vp8 = vp8_src::serialize();
    let mut raw = Vec::new();
    let mut ranges = String::new();
    for (name, bytes) in std::iter::once(("VP8_TABLES", vp8.as_slice())).chain(
        COLD_TEXTS
            .iter()
            .map(|(name, text)| (*name, text.as_bytes())),
    ) {
        let start = raw.len();
        raw.extend_from_slice(bytes);
        writeln!(
            ranges,
            "pub(crate) const {name}: std::ops::Range<usize> = {start}..{};",
            raw.len()
        )
        .map_err(io::Error::other)?;
    }
    let out =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Missing OUT_DIR"))?);
    fs::write(out.join("cold_tables.zlib"), zlib(&raw)?)?;
    fs::write(out.join("cold_tables.rs"), ranges)
}
