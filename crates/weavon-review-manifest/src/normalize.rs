//! The block kinds, the source formats and the text normalization before a digest.

use std::borrow::Cow;

use crate::crypto::Sha256Digest;
use weavon_core::shared::nfc;

pub(crate) const fn nth_nul_str(table: &'static str, mut idx: usize) -> &'static str {
    let bytes = table.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0 {
            if idx == 0 {
                let Ok(s) = std::str::from_utf8(bytes.split_at(i).0.split_at(start).1) else {
                    unreachable!()
                };
                return s;
            }
            idx -= 1;
            start = i + 1;
        }
        i += 1;
    }
    ""
}

macro_rules! names {
    ($(#[$doc:meta])* $name:ident, $expected:literal, {
        $($(#[$variant_doc:meta])* $variant:ident => $text:literal,)+
    }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $($(#[$variant_doc])* $variant,)+
        }

        impl $name {
            /// Each value, in the order of the schema.
            pub const ALL: &'static [$name] = &[$($name::$variant,)+];

            const WIRE_NAMES: &'static str = concat!($($text, "\0",)+);

            /// Returns the name in the schema.
            pub const fn as_str(self) -> &'static str {
                $crate::normalize::nth_nul_str(Self::WIRE_NAMES, self as usize)
            }
        }

        impl std::str::FromStr for $name {
            type Err = $crate::ids::InvalidValue;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                Self::ALL
                    .iter()
                    .copied()
                    .find(|variant| variant.as_str() == text)
                    .ok_or($crate::ids::InvalidValue::new($expected))
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}
pub(crate) use names;

names!(
    /// The kind of a block. The values are the variants of the block type of
    /// the Weavon document tree.
    BlockKind, "a block kind such as para or code_block", {
        /// Text that is not a paragraph.
        Plain => "plain",
        /// A paragraph.
        Para => "para",
        /// A block of lines.
        LineBlock => "line_block",
        /// A code block.
        CodeBlock => "code_block",
        /// A raw block in one format.
        RawBlock => "raw_block",
        /// A block quote.
        Blockquote => "blockquote",
        /// An ordered list.
        OrderedList => "ordered_list",
        /// A bullet list.
        BulletList => "bullet_list",
        /// A definition list.
        DefinitionList => "definition_list",
        /// A heading.
        Heading => "heading",
        /// A horizontal rule.
        HorizontalRule => "horizontal_rule",
        /// A table.
        Table => "table",
        /// A figure with a caption.
        Figure => "figure",
        /// A generic container.
        Div => "div",
    }
);

names!(
    /// The format of the source document of a send.
    SourceFormat, "a source format such as markdown or typst", {
        /// Markdown.
        Markdown => "markdown",
        /// Typst.
        Typst => "typst",
        /// LaTeX.
        Latex => "latex",
        /// Word.
        Docx => "docx",
        /// Org.
        Org => "org",
        /// reStructuredText.
        Rst => "rst",
        /// HTML.
        Html => "html",
        /// Djot.
        Djot => "djot",
        /// AsciiDoc.
        Asciidoc => "asciidoc",
        /// XML.
        Xml => "xml",
        /// Plain text.
        Plain => "plain",
        /// Any other format.
        Other => "other",
    }
);

names!(
    /// The format of the block text in an edit.
    SourceBlockFormat, "a source block format such as markdown or typst", {
        /// Plain text.
        Plain => "plain",
        /// Markdown.
        Markdown => "markdown",
        /// Typst.
        Typst => "typst",
        /// LaTeX.
        Latex => "latex",
        /// Org.
        Org => "org",
        /// reStructuredText.
        Rst => "rst",
        /// HTML.
        Html => "html",
        /// Djot.
        Djot => "djot",
        /// AsciiDoc.
        Asciidoc => "asciidoc",
        /// XML.
        Xml => "xml",
    }
);

impl SourceFormat {
    /// Returns the format of a block in this source, or `None` when the
    /// source is not a text format that a block edit can name.
    pub const fn block_format(self) -> Option<SourceBlockFormat> {
        Some(match self {
            SourceFormat::Markdown => SourceBlockFormat::Markdown,
            SourceFormat::Typst => SourceBlockFormat::Typst,
            SourceFormat::Latex => SourceBlockFormat::Latex,
            SourceFormat::Org => SourceBlockFormat::Org,
            SourceFormat::Rst => SourceBlockFormat::Rst,
            SourceFormat::Html => SourceBlockFormat::Html,
            SourceFormat::Djot => SourceBlockFormat::Djot,
            SourceFormat::Asciidoc => SourceBlockFormat::Asciidoc,
            SourceFormat::Xml => SourceBlockFormat::Xml,
            SourceFormat::Plain => SourceBlockFormat::Plain,
            SourceFormat::Docx | SourceFormat::Other => return None,
        })
    }
}

/// How the normalization treats the whitespace of a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Whitespace {
    /// Each run of ASCII whitespace becomes one space, and the ends are cut.
    CollapseInline,
    /// Each character stays.
    PreserveVerbatim,
}

impl BlockKind {
    /// Returns the whitespace rule of the kind. Only a code block and a raw
    /// block are verbatim.
    pub const fn whitespace(self) -> Whitespace {
        match self {
            BlockKind::CodeBlock | BlockKind::RawBlock => Whitespace::PreserveVerbatim,
            BlockKind::Plain
            | BlockKind::Para
            | BlockKind::LineBlock
            | BlockKind::Blockquote
            | BlockKind::OrderedList
            | BlockKind::BulletList
            | BlockKind::DefinitionList
            | BlockKind::Heading
            | BlockKind::HorizontalRule
            | BlockKind::Table
            | BlockKind::Figure
            | BlockKind::Div => Whitespace::CollapseInline,
        }
    }
}

/// The text of a block after normalization: the message of each digest and tag.
///
/// The text is in Unicode Normalization Form C. A no-break space and an
/// ideographic space are content, so they stay in prose.
///
/// ```
/// use weavon_review_manifest::{BlockKind, NormalizedText};
///
/// let prose = NormalizedText::new(BlockKind::Para, "  Cafe\u{301}\n  opens ");
/// assert_eq!(prose.as_str(), "Caf\u{E9} opens");
///
/// let code = NormalizedText::new(BlockKind::CodeBlock, "if x:\n\treturn\n");
/// assert_eq!(code.as_str(), "if x:\n\treturn\n");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NormalizedText(String);

impl NormalizedText {
    /// Normalizes the text `raw` of a block of the kind `kind`.
    pub fn new(kind: BlockKind, raw: &str) -> Self {
        let composed = nfc(raw);
        NormalizedText(match kind.whitespace() {
            Whitespace::PreserveVerbatim => composed.into_owned(),
            Whitespace::CollapseInline => collapse_inline(&composed).into_owned(),
        })
    }

    /// Returns the text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the SHA-256 digest of the text.
    pub fn digest(&self) -> Sha256Digest {
        Sha256Digest::of(self.0.as_bytes())
    }
}

fn collapse_inline(text: &str) -> Cow<'_, str> {
    let is_collapsed = !text.starts_with(' ')
        && !text.ends_with(' ')
        && !text.contains("  ")
        && !text.contains(['\t', '\n', '\r', '\u{C}']);
    if is_collapsed {
        return Cow::Borrowed(text);
    }
    let words: Vec<&str> = text.split_ascii_whitespace().collect();
    Cow::Owned(words.join(" "))
}
