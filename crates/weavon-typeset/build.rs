//! Builds the hyphenation and font coverage data.

use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::{env, fs};

use weavon_buildutil::zlib;

#[path = "build/char_classes.rs"]
mod char_classes;
#[path = "data/font_names.rs"]
mod font_names;
#[path = "build/hyphen.rs"]
mod hyphen;

const PATTERNS: &str = "src/hyphen_data/patterns.bin";
const COVERAGE: &str = "data/pack_coverage.tsv";
const SCRIPTS: &str = "data/scripts.tsv";
const CHAR_CLASSES: &str = "data/char_classes.tsv";

const COLD_TEXTS: &[(&str, &str)] = &[
    (
        "SUPPORTED_PACKAGES",
        "amsmath amssymb amsfonts amsthm mathtools hyperref graphicx xcolor color booktabs fontenc inputenc geometry lmodern iftex unicode-math fontspec bookmark xurl url upquote microtype parskip longtable array calc babel polyglossia csquotes textcomp",
    ),
    (
        "MATH_TAG_IGNORED",
        "The embedded PDF engine does not show the equation {} {} of the formula {}.",
    ),
    (
        "MATH_TAG_HELP",
        "Write the number as a part of the formula, for example \\qquad (1), or use an external engine, for example --pdf-engine=lualatex.",
    ),
    (
        "MATH_FALLBACK",
        "The embedded PDF engine cannot typeset the formula {}: {}. The PDF shows its text form.",
    ),
    (
        "RAW_LATEX_UNSUPPORTED",
        "The embedded PDF engine does not support this raw LaTeX and skips it: {}{}.",
    ),
    (
        "RAW_LATEX_FRAGMENTS_HELP",
        "Use --pdf-fallback=document or an external engine, for example --pdf-engine=lualatex, to typeset the whole document.",
    ),
    (
        "RAW_LATEX_HELP",
        "Use --pdf-fallback=fragment to compile it with an external LaTeX engine, --pdf-fallback=document or --pdf-engine=lualatex to typeset the whole document with one.",
    ),
    (
        "FRAGMENT_FAILED",
        "The raw LaTeX fragment did not compile, so the PDF skips it: {}.",
    ),
    (
        "FRAGMENT_HELP",
        "Install lualatex, xelatex, or pdflatex, or fix the LaTeX of the fragment.",
    ),
    (
        "PACKAGE_UNSUPPORTED",
        "The embedded PDF engine does not support the LaTeX package {} and skips it.",
    ),
    (
        "PACKAGE_HELP",
        "Use --pdf-fallback={} or an external engine, for example --pdf-engine=lualatex.",
    ),
    (
        "MATH_ALPHABET_FALLBACK",
        "The PDF shows some mathematical letters or digits in plain form, for example {} for {}.",
    ),
    (
        "RAW_HTML_IGNORED",
        "The embedded PDF engine does not show this raw HTML: {}{}.",
    ),
    (
        "RAW_HTML_HELP",
        "Use Markdown, or the supported inline tags such as <sup>, <sub>, <mark> and <span style>.",
    ),
    (
        "NOTES_INVALID",
        "The embedded PDF engine does not recognize the pdf-notes value '{}' and puts the notes at the foot of each page.",
    ),
    (
        "FOOTNOTE_MOVED",
        "The page is too small for the start of footnote {} under its call, so the note starts on a later page.",
    ),
    (
        "FOOTNOTE_HELP",
        "Use a larger page, smaller margins or -V pdf-notes=endnotes.",
    ),
    (
        "COUNTER_UNCONVERGED",
        "CSS target-counter page numbers did not stabilize after {} layout passes; some page references may be approximate.",
    ),
    (
        "TABLE_OVERFLOW",
        "Table with {} columns exceeds the available width ({}pt); columns were wrapped or split across horizontal bands.",
    ),
    (
        "TABLE_OVERFLOW_HELP",
        "Use landscape orientation (-V geometry:landscape) or fewer columns for wide tables.",
    ),
    (
        "FONT_BITMAP_ONLY_HELP",
        "Use a TrueType (`glyf`) or OpenType (`CFF`) vector font, or render with an external engine such as `--pdf-engine=lualatex` or `--pdf-engine=weasyprint`.",
    ),
    (
        "FONT_SANDBOX_HELP",
        "With --sandbox, only the font files that the command line names with -V or -M load, for example `-V mainfont=/path/font.ttc`.",
    ),
    (
        "FONT_FILE_HELP",
        "Give the path of a TrueType or OpenType font file or collection (.ttf, .otf, .ttc, .otc). Add `#N` to select face N of a collection.",
    ),
    (
        "FONT_FILE_UNAVAILABLE",
        "The embedded PDF engine cannot load the font file {} ({}). It uses the core fonts.",
    ),
    (
        "FONT_PACK_UNAVAILABLE",
        "The embedded PDF engine cannot load the font pack {} ({}).",
    ),
    (
        "FONT_PACK_HELP",
        "Check the file permissions or reinstall the font pack with `weavon setup --fonts`.",
    ),
    (
        "FONT_NOT_EMBEDDABLE",
        "The font '{}' is bitmap-only (sbix/CBDT/CBLC) without embeddable vector outlines (glyf/CFF) and cannot be embedded in PDF.",
    ),
    (
        "FONT_FAMILY_LIMIT",
        "The embedded PDF engine loads at most {} font-family names in {} bytes. It does not load {}.",
    ),
    (
        "FONT_FAMILY_HELP",
        "Name fewer installed families in the font-family lists of the style sheet.",
    ),
    (
        "FONT_FILE_BITMAP_ONLY",
        "The font file {} is a bitmap-only color/bitmap font (sbix/CBDT/CBLC) without embeddable vector outlines (glyf/CFF) and cannot be embedded in PDF.",
    ),
    (
        "FONT_FILE_BITMAP_HELP",
        "Use a TrueType (`glyf`) or OpenType (`CFF`) vector font for PDF embedding.",
    ),
    (
        "FONT_OUTLINED",
        "The license of the font {} does not permit embedding, so the PDF draws its text as outlines.",
    ),
    (
        "FONT_OUTLINED_HELP",
        "Use a font that permits embedding to make the PDF smaller.",
    ),
    (
        "SHAPER_MISSING",
        "The embedded PDF engine has no complex shaper for {} text. Rendered glyphs appear without reordering or conjuncts.",
    ),
    (
        "SHAPER_HELP",
        "Use an external engine, for example --pdf-engine=lualatex, for this script.",
    ),
    (
        "GLYPH_MISSING",
        "No embedded font has a glyph for {} distinct {} {} ({}{}); missing font: {}. The PDF shows `?`.",
    ),
    (
        "SCRIPT_PACK_HELP",
        "Run `weavon setup --fonts {}`, set `pdf-font` metadata to a local TTF/OTF/TTC, or use `--pdf-engine=lualatex`.",
    ),
    (
        "JAMO_HELP",
        "Modern decomposed Hangul composes automatically to syllables. For standalone or archaic Hangul Jamo, set `pdf-font` metadata to a local TTF/OTF/TTC with jamo glyphs, or use `--pdf-engine=lualatex`.",
    ),
    (
        "SCRIPT_HELP",
        "Set `pdf-font` metadata to a local TTF/OTF/TTC with these characters, or use `--pdf-engine=lualatex`.",
    ),
    (
        "OFFICE_FONT_HELP",
        "Run `weavon setup --fonts office` to use {}, an open font in place of {}.",
    ),
    (
        "ONE_COLUMN_LOST",
        "The Word section has 1 column, and the PDF lays it out in 2.",
    ),
    (
        "COLUMNS_LOST",
        "The Word section has {} columns, and the PDF lays it out in {}.",
    ),
    (
        "FAMILY_LISTS_LIMIT",
        "The document has too many different font-family lists.",
    ),
    (
        "HTML_NESTING",
        "The raw HTML nests deeper than the nesting limit of the document.",
    ),
    (
        "CORE_FONTS_DAMAGED",
        "The core fonts of the embedded PDF engine are damaged.",
    ),
    (
        "TEXT_STYLES_LIMIT",
        "The document has too many different text styles.",
    ),
];

/// Returns the columns of each row of a data file.
fn rows(input: &str) -> impl Iterator<Item = Vec<&str>> {
    let lines = input.lines().filter(|line| !line.starts_with('#'));
    lines.map(|line| line.split('\t').collect())
}

/// Writes the classes of the characters, and returns the text of the scripts
/// without their code points. `ranges` gets the numbers of the tables.
fn pack_classes(out: &Path, ranges: &mut String) -> io::Result<String> {
    let invalid = |row: &[&str]| io::Error::other(format!("Invalid row {row:?}"));
    let mut classes = char_classes::CharClasses::default();
    for row in rows(&fs::read_to_string(CHAR_CLASSES)?) {
        let &[table, class, points] = row.as_slice() else {
            return Err(invalid(&row));
        };
        classes.add(table, class.parse().map_err(io::Error::other)?, points)?;
    }
    // The class of a code point is the row of its script.
    let mut scripts = String::new();
    for (class, row) in (0..).zip(rows(&fs::read_to_string(SCRIPTS)?)) {
        let &[name, fonts, pack, points] = row.as_slice() else {
            return Err(invalid(&row));
        };
        writeln!(scripts, "{name}\t{fonts}\t{pack}").map_err(io::Error::other)?;
        classes.add("SCRIPT_POINTS", class, points)?;
    }
    fs::write(out.join("classes.bin"), classes.pack()?)?;
    let first_pack = classes.tables.len();
    for row in rows(&fs::read_to_string(COVERAGE)?) {
        let &[pack, start, end] = row.as_slice() else {
            return Err(invalid(&row));
        };
        classes.add(&pack.to_uppercase(), 0, &format!("{start}-{end}"))?;
    }
    fs::write(out.join("packs.bin"), classes.pack()?)?;
    for (number, table) in classes.tables.iter().enumerate() {
        writeln!(ranges, "pub(crate) const {table}: u32 = {};", number << 24)
            .map_err(io::Error::other)?;
    }
    writeln!(
        ranges,
        "const FIRST_PACK: u32 = {};\nconst CLASS_MODEL_SIZE: u32 = {};",
        first_pack << 24,
        char_classes::SIZE
    )
    .map_err(io::Error::other)?;
    Ok(scripts)
}

fn pack_cold_tables(out: &Path) -> io::Result<(Vec<u8>, String)> {
    let mut ranges = String::new();
    let scripts = pack_classes(out, &mut ranges)?;
    let mut raw = Vec::new();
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
    push_slice("SCRIPTS", scripts.as_bytes())?;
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
    println!("cargo:rerun-if-changed=build/char_classes.rs");
    println!("cargo:rerun-if-changed=build/hyphen.rs");
    println!("cargo:rerun-if-changed=src/hyphen/trie.rs");
    for data in [COVERAGE, SCRIPTS, CHAR_CLASSES] {
        println!("cargo:rerun-if-changed={data}");
    }
    let out =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Missing OUT_DIR"))?);
    let (patterns, languages) = hyphen::pack_languages(&fs::read(PATTERNS)?)?;
    fs::write(out.join("patterns.bin"), patterns)?;
    fs::write(out.join("patterns.rs"), languages)?;
    let (data, ranges) = pack_cold_tables(&out)?;
    fs::write(out.join("cold_tables.zlib"), data)?;
    fs::write(out.join("cold_tables.rs"), ranges)
}
