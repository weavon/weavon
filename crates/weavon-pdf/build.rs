//! Builds the hyphenation and font coverage data.

use std::fmt::Write as _;
use std::io::{self, Read};
use std::{env, fs, path::PathBuf};

use flate2::read::ZlibDecoder;
use weavon_buildutil::{bwt_compress, zlib};

#[path = "data/font_names.rs"]
mod font_names;

const PATTERNS: &str = "src/embedded/hyphen_data/patterns.bin";
const COVERAGE: &str = "data/pack_coverage.tsv";
const VP8_SRC: &str = "src/embedded/image_decode/vp8_tables_src.rs";
const ENC_SRC: &str = "src/reader/encoding_tables_src.rs";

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
    (
        "SUPPORTED_PACKAGES",
        "amsmath amssymb amsfonts amsthm mathtools hyperref graphicx xcolor color booktabs fontenc inputenc geometry lmodern iftex unicode-math fontspec bookmark xurl url upquote microtype parskip longtable array calc babel polyglossia csquotes textcomp",
    ),
];

mod enc_src {
    include!("src/reader/encoding_tables_src.rs");

    pub(crate) fn serialize() -> Vec<u8> {
        let mut raw = Vec::with_capacity(4096);
        for slice in [
            CP1252_HIGH.as_slice(),
            MAC_ROMAN_HIGH.as_slice(),
            STANDARD_HIGH.as_slice(),
            PDF_DOC_LOW.as_slice(),
            PDF_DOC_HIGH.as_slice(),
        ] {
            for &v in slice {
                raw.extend_from_slice(&v.to_le_bytes());
            }
        }
        for &(a, b) in &LIGATURES {
            raw.extend_from_slice(&a.0.to_le_bytes());
            raw.extend_from_slice(&a.1.to_le_bytes());
            raw.extend_from_slice(&b.0.to_le_bytes());
            raw.extend_from_slice(&b.1.to_le_bytes());
        }
        for &((s, e), ch) in &GLYPHS {
            raw.extend_from_slice(&s.to_le_bytes());
            raw.extend_from_slice(&e.to_le_bytes());
            raw.extend_from_slice(&(ch as u16).to_le_bytes());
        }
        raw.extend_from_slice(GLYPH_TEXT.as_bytes());
        raw
    }
}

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

/// The number of bytes to remove from the previous pattern also marks the
/// end of its suffix. Only the exception list retains its zero terminators.
fn pack_language(mut input: &[u8], out: &mut Vec<u8>) -> io::Result<()> {
    let invalid = || io::Error::other("Invalid hyphenation pattern");
    let mut previous = 0usize;
    loop {
        let (&prefix, rest) = input.split_first().ok_or_else(invalid)?;
        if prefix == 255 {
            out.extend_from_slice(input);
            return Ok(());
        }
        let prefix = usize::from(prefix);
        let remove = previous
            .checked_sub(prefix)
            .filter(|&n| n < 32)
            .ok_or_else(invalid)?;
        let end = rest.iter().position(|&b| b == 0).ok_or_else(invalid)?;
        let suffix = &rest[..end];
        if suffix.iter().any(|&b| !(32..255).contains(&b)) {
            return Err(invalid());
        }
        out.push(remove as u8);
        out.extend_from_slice(suffix);
        previous = prefix + suffix.len();
        input = &rest[end + 1..];
    }
}

fn pack_patterns(input: &[u8]) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::other("Invalid hyphenation data");
    let [b'W', b'V', b'H', b'Y', 1, count, _, _, ..] = input else {
        return Err(invalid());
    };
    let header_len = 8 + usize::from(*count) * 20;
    let header = input.get(..header_len).ok_or_else(invalid)?;

    let mut header_out = header.to_vec();
    header_out[4] = 4;
    let mut joined_raw = Vec::new();
    let (entries, _) = header[8..].as_chunks::<20>();
    let (entries_out, _) = header_out[8..].as_chunks_mut::<20>();
    for (entry, entry_out) in entries.iter().zip(entries_out) {
        let offset =
            u32::from_le_bytes(entry[12..16].try_into().map_err(io::Error::other)?) as usize;
        let len = u32::from_le_bytes(entry[16..20].try_into().map_err(io::Error::other)?) as usize;
        let end = offset.checked_add(len).ok_or_else(invalid)?;
        let stream = input.get(offset..end).ok_or_else(invalid)?;
        let raw_start = joined_raw.len();
        let mut raw = Vec::new();
        ZlibDecoder::new(stream).read_to_end(&mut raw)?;
        pack_language(&raw, &mut joined_raw)?;
        let raw_len = joined_raw.len() - raw_start;
        let new_offset = u32::try_from(raw_start).map_err(io::Error::other)?;
        let new_len = u32::try_from(raw_len).map_err(io::Error::other)?;
        entry_out[12..16].copy_from_slice(&new_offset.to_le_bytes());
        entry_out[16..20].copy_from_slice(&new_len.to_le_bytes());
    }
    let packed = bwt_compress(&joined_raw)?;
    header_out.extend_from_slice(&packed);
    Ok(header_out)
}

fn write_varint(bytes: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        bytes.push((value as u8) | 0x80);
        value >>= 7;
    }
    bytes.push(value as u8);
}

fn pack_coverage(input: &str) -> io::Result<(Vec<u8>, String)> {
    let mut groups = [Vec::new(), Vec::new(), Vec::new()];
    let mut previous_end = [0; 3];
    for line in input.lines().filter(|line| !line.starts_with('#')) {
        let invalid = || io::Error::other(format!("Invalid font coverage row {line}"));
        let mut columns = line.split('\t');
        let (Some(pack), Some(start), Some(end), None) = (
            columns.next(),
            columns.next(),
            columns.next(),
            columns.next(),
        ) else {
            return Err(invalid());
        };
        let index = match pack {
            "cjk" => 0,
            "arabic" => 1,
            "math" => 2,
            _ => return Err(invalid()),
        };
        let start = u32::from_str_radix(start, 16).map_err(io::Error::other)?;
        let end = u32::from_str_radix(end, 16).map_err(io::Error::other)?;
        let gap = start.checked_sub(previous_end[index]).ok_or_else(invalid)?;
        let span = end.checked_sub(start).ok_or_else(invalid)?;
        write_varint(&mut groups[index], gap);
        write_varint(&mut groups[index], span);
        previous_end[index] = end;
    }
    let mut raw = Vec::new();
    let mut ranges = String::new();
    let mut push_slice = |name: &str, bytes: &[u8]| -> io::Result<()> {
        let start = raw.len();
        raw.extend_from_slice(bytes);
        writeln!(
            ranges,
            "pub(crate) const {name}: std::ops::Range<usize> = {start}..{};",
            raw.len()
        )
        .map_err(io::Error::other)
    };
    for (name, group) in ["CJK", "ARABIC", "MATH"].into_iter().zip(groups) {
        push_slice(name, &group)?;
    }
    push_slice("VP8_TABLES", &vp8_src::serialize())?;
    push_slice("ENC_TABLES", &enc_src::serialize())?;
    for &(name, text) in COLD_TEXTS {
        push_slice(name, text.as_bytes())?;
    }
    let mut names = Vec::new();
    for &(_, group) in font_names::LISTS {
        for name in group {
            names.extend_from_slice(name.as_bytes());
            names.push(0);
        }
    }
    push_slice("FONT_NAMES", &names)?;
    let mut start = 0;
    for &(key, group) in font_names::LISTS {
        let end = start + group.len();
        writeln!(
            ranges,
            "pub(crate) const FONT_{key}: FontList = FontList({start}..{end});"
        )
        .map_err(io::Error::other)?;
        start = end;
    }
    Ok((zlib(&raw)?, ranges))
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=data/font_names.rs");
    println!("cargo:rerun-if-changed={PATTERNS}");
    println!("cargo:rerun-if-changed={COVERAGE}");
    println!("cargo:rerun-if-changed={VP8_SRC}");
    println!("cargo:rerun-if-changed={ENC_SRC}");
    let out =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Missing OUT_DIR"))?);
    fs::write(
        out.join("patterns.bin"),
        pack_patterns(&fs::read(PATTERNS)?)?,
    )?;
    let (data, ranges) = pack_coverage(&fs::read_to_string(COVERAGE)?)?;
    fs::write(out.join("cold_tables.zlib"), data)?;
    fs::write(out.join("cold_tables.rs"), ranges)
}
