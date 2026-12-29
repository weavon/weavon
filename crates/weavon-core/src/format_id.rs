use std::fmt;
use std::str::FromStr;

use weavon_ast::Format;

macro_rules! format_ids {
    ($($variant:ident => $name:literal,)*) => {
        /// The stable enum identifier for a built-in input or output format.
        ///
        /// Each variant matches one name of `--list-input-formats` or
        /// `--list-output-formats`. Native-only formats added in a minor
        /// release without a new variant resolve by name through
        /// `weavon::formats` instead of [`FormatId::from_name`].
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum FormatId {
            $(
                #[doc = concat!("The format name `", $name, "`.")]
                $variant,
            )*
        }

        impl FormatId {
            /// Each variant, in alphabetical order of the names.
            pub const ALL: &'static [FormatId] = &[$(FormatId::$variant,)*];

            const NAMES: &'static str = concat!($($name,)*);
            const OFFSETS: &'static [u16] = &const {
                let lens: &[usize] = &[$($name.len(),)*];
                let mut offsets = [0u16; Self::ALL.len() + 1];
                let mut pos = 0usize;
                let mut i = 0usize;
                while i < lens.len() {
                    pos += lens[i];
                    offsets[i + 1] = pos as u16;
                    i += 1;
                }
                offsets
            };

            /// Returns the name as the command line spells it.
            pub const fn as_str(self) -> &'static str {
                let index = self as usize;
                let start = Self::OFFSETS[index] as usize;
                let end = Self::OFFSETS[index + 1] as usize;
                let (_, tail) = Self::NAMES.as_bytes().split_at(start);
                let (bytes, _) = tail.split_at(end - start);
                match core::str::from_utf8(bytes) {
                    Ok(name) => name,
                    Err(_) => "",
                }
            }

            /// Returns the variant with the name `name`, or `None` when no
            /// format has this name. The case of each letter must match.
            pub fn from_name(name: &str) -> Option<Self> {
                let index = Self::ALL.binary_search_by_key(&name, |id| id.as_str()).ok()?;
                Self::ALL.get(index).copied()
            }
        }
    };
}

format_ids! {
    Ansi => "ansi",
    Asciidoc => "asciidoc",
    AsciidocLegacy => "asciidoc_legacy",
    Asciidoctor => "asciidoctor",
    Bbcode => "bbcode",
    BbcodeFluxbb => "bbcode_fluxbb",
    BbcodeHubzilla => "bbcode_hubzilla",
    BbcodePhpbb => "bbcode_phpbb",
    BbcodeSteam => "bbcode_steam",
    BbcodeXenforo => "bbcode_xenforo",
    Beamer => "beamer",
    Biblatex => "biblatex",
    Bibtex => "bibtex",
    Bits => "bits",
    Chunkedhtml => "chunkedhtml",
    Commonmark => "commonmark",
    CommonmarkX => "commonmark_x",
    Confluence => "confluence",
    Context => "context",
    Creole => "creole",
    Csljson => "csljson",
    Csv => "csv",
    Djot => "djot",
    Docbook => "docbook",
    Docbook4 => "docbook4",
    Docbook5 => "docbook5",
    DocusaurusMdx => "docusaurus-mdx",
    Docx => "docx",
    Dokuwiki => "dokuwiki",
    Dzslides => "dzslides",
    Endnotexml => "endnotexml",
    Epub => "epub",
    Epub2 => "epub2",
    Epub3 => "epub3",
    Fb2 => "fb2",
    Fodt => "fodt",
    Gfm => "gfm",
    Haddock => "haddock",
    Html => "html",
    Html4 => "html4",
    Html5 => "html5",
    HugoMd => "hugo-md",
    Icml => "icml",
    Ipynb => "ipynb",
    Jats => "jats",
    JatsArchiving => "jats_archiving",
    JatsArticleauthoring => "jats_articleauthoring",
    JatsPublishing => "jats_publishing",
    Jira => "jira",
    Json => "json",
    Latex => "latex",
    LlmMarkdown => "llm-markdown",
    Man => "man",
    Markdown => "markdown",
    MarkdownGithub => "markdown_github",
    MarkdownMmd => "markdown_mmd",
    MarkdownPhpextra => "markdown_phpextra",
    MarkdownStrict => "markdown_strict",
    Markua => "markua",
    Mdoc => "mdoc",
    Mediawiki => "mediawiki",
    MkdocsMd => "mkdocs-md",
    Ms => "ms",
    Muse => "muse",
    MystMd => "myst-md",
    Native => "native",
    Notion => "notion",
    Obsidian => "obsidian",
    Odt => "odt",
    Opendocument => "opendocument",
    Opml => "opml",
    Org => "org",
    Pdf => "pdf",
    Plain => "plain",
    Pod => "pod",
    Pptx => "pptx",
    Revealjs => "revealjs",
    Ris => "ris",
    Rst => "rst",
    Rtf => "rtf",
    S5 => "s5",
    Slideous => "slideous",
    Slidy => "slidy",
    StarlightMd => "starlight-md",
    T2t => "t2t",
    Tei => "tei",
    Texinfo => "texinfo",
    Textile => "textile",
    Tikiwiki => "tikiwiki",
    Tsv => "tsv",
    Twiki => "twiki",
    Typst => "typst",
    Vimdoc => "vimdoc",
    Vimwiki => "vimwiki",
    Xlsx => "xlsx",
    Xml => "xml",
    Xwiki => "xwiki",
    Zimwiki => "zimwiki",
}

impl FromStr for FormatId {
    type Err = ParseFormatIdError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::from_name(name).ok_or_else(|| ParseFormatIdError { name: name.into() })
    }
}

macro_rules! eq_text {
    ($($text:ty),*) => {$(
        eq_text!(@one $text);
        eq_text!(@one &$text);
    )*};
    (@one $text:ty) => {
        impl PartialEq<$text> for FormatId {
            fn eq(&self, text: &$text) -> bool {
                self.as_str() == AsRef::<str>::as_ref(text)
            }
        }

        impl PartialEq<FormatId> for $text {
            fn eq(&self, id: &FormatId) -> bool {
                AsRef::<str>::as_ref(self) == id.as_str()
            }
        }
    };
}

eq_text!(str, String, weavon_ast::Text);

/// As in `Format == str`, the case of a letter does not matter.
impl PartialEq<FormatId> for Format {
    fn eq(&self, id: &FormatId) -> bool {
        self == id.as_str()
    }
}

impl PartialEq<FormatId> for &Format {
    fn eq(&self, id: &FormatId) -> bool {
        *self == id.as_str()
    }
}

impl fmt::Display for FormatId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The error of [`FormatId::from_str`]: the text is not the name of a format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseFormatIdError {
    name: String,
}

impl ParseFormatIdError {
    /// Returns the text that is not a format name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for ParseFormatIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown format name `{}`", self.name)
    }
}

impl std::error::Error for ParseFormatIdError {}

#[cfg(test)]
mod tests {
    use weavon_ast::Format;

    use super::FormatId;

    #[test]
    fn each_name_finds_and_parses_to_its_variant_and_equals_it_as_text() {
        for &id in FormatId::ALL {
            let name = id.as_str();
            let owned = String::from(name);
            let text = weavon_ast::Text::from(name);
            let (owned_ref, text_ref) = (&owned, &text);
            assert_eq!(FormatId::from_name(name), Some(id));
            assert_eq!(name.parse::<FormatId>().ok(), Some(id));
            assert!(name == id, "{name}");
            assert!(id == name, "{name}");
            assert!(*name == id, "{name}");
            assert!(id == *name, "{name}");
            assert!(owned == id, "{name}");
            assert!(id == owned, "{name}");
            assert!(owned_ref == id, "{name}");
            assert!(id == owned_ref, "{name}");
            assert!(text == id, "{name}");
            assert!(id == text, "{name}");
            assert!(text_ref == id, "{name}");
            assert!(id == text_ref, "{name}");
        }
    }

    #[test]
    fn a_raw_format_equals_its_variant_in_any_letter_case() {
        for name in ["html", "HTML", "Html"] {
            let format = Format::new(name);
            let format_ref = &format;
            assert!(
                format == FormatId::Html && format_ref == FormatId::Html,
                "{name}"
            );
            assert!(format != FormatId::Html5, "{name}");
        }
    }

    #[test]
    fn other_text_finds_and_parses_to_no_variant_and_equals_no_variant() {
        for text in ["", "HTML", "Markdown", "md", " html", "html ", "html5x"] {
            assert_eq!(FormatId::from_name(text), None, "{text:?}");
            assert!(text.parse::<FormatId>().is_err(), "{text:?}");
            let owned = weavon_ast::Text::from(text);
            for &id in FormatId::ALL {
                assert!(text != id, "{text:?}");
                assert!(id != text, "{text:?}");
                assert!(owned != id, "{text:?}");
                assert!(id != owned, "{text:?}");
            }
        }
    }
}
