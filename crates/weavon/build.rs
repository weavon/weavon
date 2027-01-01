//! Packs the static string tables of `weavon` into one LZMA blob.

use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;

const SECTION_SEP: char = '\u{1C}';

const CONFIG_KNOWN_KEYS: &str = "from reader to writer standalone output-file output-dir title author chapters targets search pdf-preset pdf-standard pdf-fallback docx-live-fields columns wrap clean main-content base-url diagnostics filter-api jobs keep-going emit-llms-txt optimize-assets optimize_assets max-image-width max_image_width csl reference-doc bibliography filters lua-filters metadata variables profiles input-file input-files template toc table-of-contents toc-depth number-sections number-offset citeproc cite-method data-dir metadata-file metadata-files file-scope sandbox shift-heading-level-by indented-code-classes default-image-extension preserve-tabs tab-stop track-changes extract-media resource-path abbreviations include-in-header include-before-body include-after-body highlight-style syntax-highlighting syntax-definition syntax-definitions syntax_definitions html-math-method top-level-division eol dpi ascii self-contained embed-resources pdf-engine pdf-engine-opts verbosity log-file fail-if-warnings reference-links reference-location markdown-headings list-tables epub-cover-image epub-metadata epub-fonts epub-embed-font epub-chapter-level epub-subdirectory ipynb-output request-headers no-check-certificate strip-comments split-level chunk-template email-obfuscation identifier-prefix title-prefix section-divs html-q-tags css incremental slide-level lint";

const AUDIT_TARGET_RULES: &[&str] = &[
    "link-destination-dropped\0the \0 writer drops the link destination \0 and keeps only its text",
    "raw-block-degraded\0the \0 writer shows only a part of a raw \0 block: \0",
    "raw-inline-degraded\0the \0 writer shows only a part of raw \0 text: \0",
    "raw-block-dropped\0the \0 writer drops a raw \0 block: \0",
    "raw-inline-dropped\0the \0 writer drops raw \0 text: \0",
    "metadata-dropped\0the \0 writer drops the metadata field '\0'",
    "formatting-flattened\0the \0 writer flattens a code block to plain text",
    "definition-list-degraded\0the \0 writer has no definition lists: terms and definitions degrade to plain blocks",
    "figure-flattened\0the \0 writer has no figures: the caption becomes plain text and the figure attributes go",
    "math-degraded\0the \0 writer writes the TeX math \0 as text",
    "note-flattened\0the \0 writer has no footnotes: the note becomes text",
    "citation-flattened\0 as its source text in \0 (use --citeproc to format it)",
    "image-dropped\0the \0 writer drops the image \0 and keeps only its alternative text",
    "formatting-flattened\0the \0 writer has no \0 style: the text stays plain",
    "attributes-flattened\0the \0 writer drops the attributes {\0} of a \0; its content stays",
    "table-degraded\0the \0 writer has only simple tables, so the table structure degrades: \0",
    "nested-table-dropped\0the \0 writer drops the nested table and its contents",
    "media-missing\0the image file \0 is missing, so the output cannot show the image",
    "media-missing\0the local image file \0 was not found, though the \0 output keeps the image reference",
];

#[allow(dead_code, reason = "the patterns use only some kinds")]
#[path = "src/shield/intent/kind.rs"]
mod kind;

#[path = "data/shield/patterns.rs"]
mod patterns;

#[path = "data/shield/colors.rs"]
mod colors;

#[path = "src/shield/tables/format.rs"]
mod format;

use format::{PATTERN_END, STEP_END};

macro_rules! rules {
    ($($name:ident = $id:literal, $code:ident, $channel:ident, $subject:literal, $fix:literal;)*) => {
        const RULES: &[&str] = &[$($id, $subject, $fix),*];
    };
}

include!("data/shield/rules.rs");

macro_rules! messages {
    ($($name:ident = $text:literal;)*) => {
        const MESSAGES: &[&str] = &[$($text),*];
    };
}

include!("data/shield/messages.rs");

fn invalid(what: &str) -> io::Error {
    io::Error::other(format!("cannot pack {what}"))
}

fn pairs(rows: &[(&str, &str)]) -> io::Result<String> {
    let mut fields = Vec::with_capacity(rows.len() * 2);
    for &(first, second) in rows {
        if first.contains('\0') || second.contains('\0') {
            return Err(invalid(first));
        }
        fields.extend([first, second]);
    }
    Ok(fields.join("\0"))
}

fn pack_colors() -> io::Result<String> {
    let mut rows = colors::COLORS.to_vec();
    rows.sort_unstable();
    if rows.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(invalid("COLORS: a name is twice in the table"));
    }
    pairs(&rows)
}

fn pack_patterns() -> io::Result<String> {
    let mut out = String::new();
    for (pattern, language) in patterns::all() {
        if matches!(language, patterns::Language::English) {
            out.push('E');
        }
        if pattern.steps.is_empty() {
            return Err(invalid("PATTERNS: a pattern has no step"));
        }
        out.push_str(&format!("{} {}", pattern.kind as usize, pattern.gap));
        for step in pattern.steps {
            if step.is_empty()
                || step
                    .iter()
                    .any(|term| term.is_empty() || term.contains(['\0', STEP_END, PATTERN_END]))
            {
                return Err(invalid(
                    "PATTERNS: a step or a term is empty or has a separator",
                ));
            }
            out.push(STEP_END);
            out.push_str(&step.join("\0"));
        }
        out.push(PATTERN_END);
    }
    Ok(out)
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/shield");
    println!("cargo:rerun-if-changed=src/shield/intent/kind.rs");
    let out_dir = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    let fields = [RULES, MESSAGES].concat();
    if fields.iter().any(|field| field.contains('\0')) {
        return Err(invalid("shield text with a null byte"));
    }
    let sections = [
        fields.join("\0"),
        pack_colors()?,
        pack_patterns()?,
        CONFIG_KNOWN_KEYS.to_owned(),
        AUDIT_TARGET_RULES.join("\n"),
    ];
    if sections.iter().any(|section| section.contains(SECTION_SEP)) {
        return Err(invalid("table text with a section separator"));
    }
    let raw = sections.join(&SECTION_SEP.to_string());
    fs::write(
        out_dir.join("weavon_tables.lzma"),
        weavon_buildutil::lzma_compress(raw.as_bytes())?,
    )?;
    Ok(())
}
