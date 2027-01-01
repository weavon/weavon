//! Packs the cold messages and the static string tables of `weavon`.

use std::fs;
use std::io;

use weavon_buildutil::messages;

const SECTION_SEP: char = '\u{1C}';

const CONFIG_KNOWN_KEYS: &str = "from reader to writer standalone output-file output-dir title author chapters targets search pdf-preset pdf-standard pdf-fallback docx-live-fields columns wrap clean main-content base-url diagnostics filter-api jobs keep-going emit-llms-txt optimize-assets optimize_assets max-image-width max_image_width csl reference-doc bibliography filters lua-filters metadata variables profiles input-file input-files template toc table-of-contents toc-depth number-sections number-offset citeproc cite-method data-dir metadata-file metadata-files file-scope sandbox shift-heading-level-by indented-code-classes default-image-extension preserve-tabs tab-stop track-changes extract-media resource-path abbreviations include-in-header include-before-body include-after-body highlight-style syntax-highlighting syntax-definition syntax-definitions syntax_definitions html-math-method top-level-division eol dpi ascii self-contained embed-resources pdf-engine pdf-engine-opts verbosity log-file fail-if-warnings reference-links reference-location markdown-headings list-tables epub-cover-image epub-metadata epub-fonts epub-embed-font epub-chapter-level epub-subdirectory ipynb-output request-headers no-check-certificate strip-comments split-level chunk-template email-obfuscation identifier-prefix title-prefix section-divs html-q-tags css incremental slide-level lint";

#[allow(dead_code, reason = "the patterns use only some kinds")]
#[path = "src/shield/intent/kind.rs"]
mod kind;

#[path = "data/shield/patterns.rs"]
mod patterns;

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
    let out_dir = messages::folder("OUT_DIR")?;
    messages::pack(&["text_id!(", "cold!(", "say!("])?;
    let fields = [RULES, MESSAGES].concat();
    if fields.iter().any(|field| field.contains('\0')) {
        return Err(invalid("shield text with a null byte"));
    }
    let sections = [
        fields.join("\0"),
        pack_patterns()?,
        CONFIG_KNOWN_KEYS.to_owned(),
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
