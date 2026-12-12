//! What each target format can hold, for the loss audit.

use weavon_ast::source::NodeKind;

pub(super) fn target_profile(target_spec: &str) -> (String, Profile) {
    let target = base_name(target_spec);
    let mut profile = profile(&target);
    apply_format_extensions(target_spec, &target, &mut profile);
    (target, profile)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MetadataSupport {
    All,
    StandardOnly,
    None,
}

/// The raw formats that a target keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RawSupport {
    /// The target keeps raw content of each format.
    Any,
    /// The target keeps raw content of these formats only.
    Only(&'static [&'static str]),
}

/// What a target format can hold. Each `false` or each listed kind is a
/// loss.
#[derive(Debug, Clone, Copy)]
pub(super) struct Profile {
    /// The tree of the target is the document tree, so nothing goes.
    pub(super) lossless: bool,
    pub(super) raw: RawSupport,
    /// The target drops the identifier, classes and attributes of a `Div`
    /// or a `Span`.
    pub(super) drops_attributes: bool,
    /// The target keeps only the `custom-style` attribute (DOCX).
    pub(super) keeps_custom_style: bool,
    /// The target has no merged cells, no second head row and no cell
    /// with blocks.
    pub(super) simple_tables: bool,
    /// The target preserves table captions (for example MediaWiki `|+`).
    pub(super) keeps_table_captions: bool,
    /// The target writes TeX math as text.
    pub(super) math_as_text: bool,
    /// The target writes notes as text at the end, not as notes.
    pub(super) flattens_notes: bool,
    /// The target has citation syntax of its own.
    pub(super) keeps_citations: bool,
    /// The target writes a figure as plain blocks.
    pub(super) flattens_figures: bool,
    /// The target writes an image as its alternative text.
    pub(super) drops_images: bool,
    /// The target drops link destination URLs and keeps only the link text.
    pub(super) drops_links: bool,
    /// The target flattens fenced/indented code blocks to plain text.
    pub(super) flattens_code_blocks: bool,
    /// The target degrades definition lists to plain blocks.
    pub(super) flattens_definition_lists: bool,
    /// How much document YAML metadata the target preserves.
    pub(super) metadata: MetadataSupport,
    /// Whether the target embeds local images (so a missing local file is dropped
    /// rather than preserved as an `<img src="...">` reference).
    pub(super) embeds_local_media: bool,
    /// The text styles that the target writes as plain text.
    pub(super) plain_styles: &'static [NodeKind],
}

const ALL_STYLES: &[NodeKind] = &[
    NodeKind::Strikeout,
    NodeKind::Underline,
    NodeKind::Superscript,
    NodeKind::Subscript,
    NodeKind::SmallCaps,
];

const PLAIN_STYLES: &[NodeKind] = &[
    NodeKind::Emph,
    NodeKind::Strong,
    NodeKind::Code,
    NodeKind::Strikeout,
    NodeKind::Underline,
    NodeKind::Superscript,
    NodeKind::Subscript,
    NodeKind::SmallCaps,
];

const HTML_RAW: &[&str] = &["html", "html4", "html5"];

const BASE: Profile = Profile {
    lossless: false,
    raw: RawSupport::Any,
    drops_attributes: false,
    keeps_custom_style: false,
    simple_tables: false,
    keeps_table_captions: false,
    math_as_text: false,
    flattens_notes: false,
    keeps_citations: false,
    flattens_figures: false,
    drops_images: false,
    drops_links: false,
    flattens_code_blocks: false,
    flattens_definition_lists: false,
    metadata: MetadataSupport::All,
    embeds_local_media: false,
    plain_styles: &[],
};

/// Returns the base name of a format: `gfm+raw_html` gives `gfm`, and
/// `pdf` gives `latex`, the default intermediate writer of PDF output.
fn base_name(format: &str) -> String {
    let name = format
        .split(['+', '-'])
        .next()
        .unwrap_or(format)
        .to_ascii_lowercase();
    if name == "pdf" {
        "latex".to_owned()
    } else {
        name
    }
}

fn profile(target: &str) -> Profile {
    let only = RawSupport::Only;
    match target {
        "json" | "native" => Profile {
            lossless: true,
            keeps_citations: true,
            ..BASE
        },
        "markdown" | "markdown_phpextra" | "markdown_mmd" | "djot" => Profile {
            keeps_citations: target == "markdown",
            ..BASE
        },
        "commonmark" | "commonmark_x" | "markdown_strict" => Profile {
            raw: only(HTML_RAW),
            drops_attributes: target != "commonmark_x",
            simple_tables: true,
            flattens_figures: true,
            flattens_definition_lists: target != "commonmark_x",
            metadata: if target == "commonmark_x" {
                MetadataSupport::All
            } else {
                MetadataSupport::None
            },
            plain_styles: if target == "commonmark_x" {
                &[NodeKind::Underline, NodeKind::SmallCaps]
            } else {
                ALL_STYLES
            },
            ..BASE
        },
        "gfm" => Profile {
            raw: only(HTML_RAW),
            simple_tables: true,
            flattens_figures: true,
            flattens_definition_lists: true,
            metadata: MetadataSupport::None,
            plain_styles: &[
                NodeKind::Underline,
                NodeKind::Superscript,
                NodeKind::Subscript,
                NodeKind::SmallCaps,
            ],
            ..BASE
        },
        "html" | "html4" | "html5" | "chunkedhtml" | "revealjs" | "slidy" | "slideous" | "s5"
        | "dzslides" => Profile {
            raw: only(HTML_RAW),
            metadata: MetadataSupport::StandardOnly,
            ..BASE
        },
        "epub" | "epub2" | "epub3" => Profile {
            raw: only(HTML_RAW),
            metadata: MetadataSupport::StandardOnly,
            embeds_local_media: true,
            ..BASE
        },
        "latex" | "beamer" => Profile {
            raw: only(&["latex", "tex"]),
            keeps_citations: true,
            metadata: MetadataSupport::StandardOnly,
            ..BASE
        },
        // The embedded PDF engine typesets the document tree. It reads a
        // part of raw LaTeX and raw HTML and warns about the rest, and it
        // has no citation syntax.
        "embedded" => Profile {
            raw: only(&["html", "html4", "html5", "latex", "tex"]),
            metadata: MetadataSupport::StandardOnly,
            embeds_local_media: true,
            ..BASE
        },
        "context" => Profile {
            raw: only(&["context", "tex"]),
            metadata: MetadataSupport::StandardOnly,
            ..BASE
        },
        "typst" => Profile {
            raw: only(&["typst"]),
            keeps_citations: true,
            metadata: MetadataSupport::StandardOnly,
            ..BASE
        },
        "docx" => Profile {
            raw: only(&["openxml"]),
            drops_attributes: true,
            keeps_custom_style: true,
            flattens_definition_lists: true,
            metadata: MetadataSupport::StandardOnly,
            embeds_local_media: true,
            ..BASE
        },
        "pptx" => Profile {
            raw: only(&["openxml"]),
            flattens_definition_lists: true,
            metadata: MetadataSupport::StandardOnly,
            embeds_local_media: true,
            ..BASE
        },
        "odt" | "opendocument" => Profile {
            raw: only(&["opendocument"]),
            metadata: MetadataSupport::StandardOnly,
            embeds_local_media: true,
            ..BASE
        },
        "plain" => Profile {
            raw: only(&[]),
            drops_attributes: true,
            simple_tables: true,
            math_as_text: true,
            flattens_notes: true,
            flattens_figures: true,
            drops_images: true,
            drops_links: true,
            flattens_code_blocks: true,
            flattens_definition_lists: true,
            metadata: MetadataSupport::None,
            embeds_local_media: true,
            plain_styles: PLAIN_STYLES,
            ..BASE
        },
        "rst" => Profile {
            drops_attributes: true,
            metadata: MetadataSupport::StandardOnly,
            plain_styles: &[
                NodeKind::Strikeout,
                NodeKind::Underline,
                NodeKind::SmallCaps,
            ],
            ..BASE
        },
        "org" => Profile {
            drops_attributes: true,
            keeps_citations: true,
            metadata: MetadataSupport::StandardOnly,
            plain_styles: &[NodeKind::SmallCaps],
            ..BASE
        },
        "rtf" => Profile {
            raw: only(&["rtf"]),
            drops_attributes: true,
            math_as_text: true,
            flattens_figures: true,
            metadata: MetadataSupport::StandardOnly,
            embeds_local_media: true,
            ..BASE
        },
        "man" | "ms" => Profile {
            raw: only(&["man", "ms", "roff"]),
            drops_attributes: true,
            math_as_text: true,
            flattens_figures: true,
            drops_images: target == "man",
            metadata: MetadataSupport::StandardOnly,
            embeds_local_media: target == "man",
            plain_styles: ALL_STYLES,
            ..BASE
        },
        "jira" => Profile {
            raw: only(&["jira"]),
            simple_tables: true,
            flattens_notes: true,
            flattens_figures: true,
            flattens_definition_lists: true,
            metadata: MetadataSupport::None,
            plain_styles: &[NodeKind::SmallCaps],
            ..BASE
        },
        "mediawiki" => Profile {
            raw: only(&["mediawiki", "html", "html5"]),
            simple_tables: true,
            keeps_table_captions: true,
            metadata: MetadataSupport::None,
            ..BASE
        },
        "jats" | "jats_archiving" | "jats_publishing" | "jats_articleauthoring" => Profile {
            raw: only(&["jats"]),
            keeps_citations: true,
            ..BASE
        },
        // Another target keeps raw content of its own format only.
        _ => Profile {
            raw: only(&[]),
            ..BASE
        },
    }
}

/// Returns `true` when the target keeps raw content of `format`.
pub(super) fn keeps_raw(target: &str, raw: RawSupport, format: &str) -> bool {
    let format = format.to_ascii_lowercase();
    match raw {
        RawSupport::Any => true,
        RawSupport::Only(formats) => {
            format == target
                || formats.contains(&format.as_str())
                || (format == "tex" && formats.contains(&"latex"))
        }
    }
}

/// Applies explicit target format extension toggles (such as
/// `gfm+definition_lists` or `markdown-definition_lists`) to `profile`.
fn apply_format_extensions(target_spec: &str, target: &str, profile: &mut Profile) {
    if target == "plain" {
        return;
    }
    let supported = weavon_core::supported_extensions(target);
    if !supported.contains(weavon_core::Extension::DefinitionLists) {
        return;
    }
    let spec = weavon_core::FormatSpec::parse(target_spec);
    for (enabled, ext) in &spec.changes {
        if ext.as_str() == "definition_lists" {
            profile.flattens_definition_lists = !*enabled;
        }
    }
}
