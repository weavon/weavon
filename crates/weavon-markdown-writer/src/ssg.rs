//! The Markdown dialects of static site generators (ADR 34 item 8).
//!
//! Each dialect writes GitHub-Flavored Markdown with dollar math, YAML
//! front matter, fenced code blocks, and the callout syntax of its site
//! generator.

use crate::Result;
use weavon_ast::callout::{Callout, CalloutCollapse, CalloutKind};
use weavon_ast::{Block, Pandoc, Text};
use weavon_core::{Context, Extension, Extensions, FormatId, WriterOptions};
use weavon_layout::Tape;

use crate::inlines::longest_run;
use crate::{Dialect, Variant, W};

/// A static site generator dialect of Markdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SsgDialect {
    /// Docusaurus MDX: `:::tip[Title]` admonitions and MDX-safe text.
    DocusaurusMdx,
    /// MkDocs Material: `!!! tip "Title"` admonitions, `???` when they fold.
    MkDocsMaterial,
    /// Hugo: `{{% notice tip "Title" %}}` shortcodes.
    Hugo,
    /// Astro Starlight: `:::tip[Title]` asides.
    AstroStarlight,
    /// MyST: `{admonition}` and `{note}` directives.
    Myst,
}

impl SsgDialect {
    /// Reads a dialect name, for example `docusaurus-mdx` or `mkdocs`.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match (FormatId::from_name(name), name) {
            (Some(FormatId::DocusaurusMdx), _) | (_, "docusaurus") => SsgDialect::DocusaurusMdx,
            (Some(FormatId::MkdocsMd), _) | (_, "mkdocs") => SsgDialect::MkDocsMaterial,
            (Some(FormatId::HugoMd), _) | (_, "hugo") => SsgDialect::Hugo,
            (Some(FormatId::StarlightMd), _) | (_, "starlight") => SsgDialect::AstroStarlight,
            (Some(FormatId::MystMd), _) | (_, "myst") => SsgDialect::Myst,
            _ => return None,
        })
    }

    /// Returns the canonical name, which [`SsgDialect::parse`] reads.
    pub fn name(self) -> &'static str {
        match self {
            SsgDialect::DocusaurusMdx => "docusaurus-mdx",
            SsgDialect::MkDocsMaterial => "mkdocs-md",
            SsgDialect::Hugo => "hugo-md",
            SsgDialect::AstroStarlight => "starlight-md",
            SsgDialect::Myst => "myst-md",
        }
    }

    /// Returns the extensions of the dialect: the `gfm` defaults with
    /// dollar math in place of `tex_math_gfm`, and `x_mdx_safe` for
    /// Docusaurus MDX.
    pub fn extensions(self) -> Extensions {
        let mut extensions = weavon_core::default_extensions("gfm");
        extensions.disable(Extension::TexMathGfm);
        extensions.enable(Extension::TexMathDollars);
        extensions.enable(Extension::YamlMetadataBlock);
        if self == SsgDialect::DocusaurusMdx {
            extensions.enable(Extension::XMdxSafe);
        }
        extensions
    }

    /// Returns the callout kind name of the dialect.
    fn kind_name(self, kind: &CalloutKind) -> &str {
        use CalloutKind as K;
        const NAMES: weavon_ast::keyword::Column = weavon_ast::word_column!([
            "note", "tip", "info", "warning", "danger", "caution", "error", "hint", "seealso", "",
        ]);
        let index: usize = match self {
            SsgDialect::DocusaurusMdx => match kind {
                K::Tip | K::Success => 1,
                K::Info | K::Important | K::Abstract | K::Todo | K::Question => 2,
                K::Warning | K::Caution => 3,
                K::Danger | K::Failure | K::Bug => 4,
                _ => 0,
            },
            // Material knows each standard kind, and other kinds take the
            // style of `note`.
            SsgDialect::MkDocsMaterial => return kind.as_str(),
            SsgDialect::Hugo => match kind {
                K::Tip | K::Success => 1,
                K::Info | K::Important | K::Abstract | K::Todo | K::Question => 2,
                K::Warning | K::Caution | K::Danger | K::Failure | K::Bug => 3,
                _ => 0,
            },
            SsgDialect::AstroStarlight => match kind {
                K::Tip | K::Success => 1,
                K::Warning | K::Caution => 5,
                K::Danger | K::Failure | K::Bug => 4,
                _ => 0,
            },
            SsgDialect::Myst => match kind {
                K::Note | K::Tip | K::Important | K::Warning | K::Caution | K::Danger => {
                    return kind.as_str();
                }
                K::Failure | K::Bug => 6,
                K::Success => 7,
                K::Quote => 8,
                _ => 9,
            },
        };
        NAMES.get(index)
    }
}

/// Writes a document in the Markdown dialect of a static site generator.
///
/// The writer replaces the extensions of `options` with
/// [`SsgDialect::extensions`]. With a template, the template gives the YAML
/// front matter. Without a template, the writer puts the metadata, when the
/// document has some, in a YAML front matter block before the body. Each
/// canonical callout ([`Callout`]) gets the callout syntax of the dialect.
pub fn write_ssg_markdown(
    doc: &Pandoc,
    dialect: SsgDialect,
    options: &WriterOptions,
    context: &mut Context,
) -> weavon_core::Result<Text> {
    let mut options = options.clone();
    options.extensions = dialect.extensions();
    crate::write_dialect(
        doc,
        &options,
        context,
        Variant::Commonmark,
        Dialect::Ssg(dialect),
    )
}

/// Returns the title of a callout on one line, or `None` for no title.
fn title_line(callout: &Callout) -> Option<String> {
    callout
        .title
        .as_deref()
        .filter(|title| !title.trim().is_empty())
        .map(|title| title.replace('\n', " "))
}

impl W<'_> {
    /// Writes a callout in the syntax of the dialect of the writer. A
    /// separate frame keeps these locals off the recursive frame of `div`.
    #[inline(never)]
    pub(crate) fn callout(&mut self, callout: &Callout, blocks: &[Block]) -> Result<()> {
        let dialect = match self.dialect {
            Dialect::Ssg(dialect) => dialect,
            Dialect::Llm | Dialect::Standard => return self.alert(callout, blocks),
        };
        let outer = std::mem::take(&mut self.callout_fence);
        let body = self.tape(&mut |w| w.write_blocks(blocks));
        let inner = std::mem::replace(&mut self.callout_fence, outer);
        let body = body?;
        let kind = dialect.kind_name(&callout.kind);
        let title = title_line(callout);
        match dialect {
            SsgDialect::DocusaurusMdx | SsgDialect::AstroStarlight => {
                // An outer directive needs a longer fence than the inner ones.
                let fence = ":".repeat((inner + 1).max(3));
                self.callout_fence = self.callout_fence.max(fence.len());
                let label = title.map_or_else(String::new, |title| {
                    weavon_ast::join_text!("[", self.escape_text(&title), "]")
                });
                self.out.text(&format!("{fence}{kind}{label}"));
                self.out.blankline();
                self.append_chomped(&body);
                self.out.blankline();
                self.out.text(&fence);
            }
            SsgDialect::MkDocsMaterial => {
                let marker = match callout.collapse {
                    CalloutCollapse::None => "!!!",
                    CalloutCollapse::Open => "???+",
                    CalloutCollapse::Closed => "???",
                };
                let title = title.map_or_else(String::new, |title| {
                    weavon_ast::join_text!(" \"", title.replace('"', "&quot;"), "\"")
                });
                self.out.text(&format!("{marker} {kind}{title}"));
                self.out.blankline();
                self.out.open_nest(4);
                self.append_chomped(&body);
                self.out.close();
            }
            SsgDialect::Hugo => {
                let title = title.map_or_else(String::new, |title| {
                    weavon_ast::join_text!(
                        " \"",
                        title.replace('\\', "\\\\").replace('"', "\\\""),
                        "\""
                    )
                });
                self.out.text(&format!("{{{{% notice {kind}{title} %}}}}"));
                self.out.cr();
                self.append_chomped(&body);
                self.out.cr();
                self.out.text("{{% /notice %}}");
            }
            SsgDialect::Myst => self.myst_callout(callout, kind, title, &body),
        }
        self.out.blankline();
        Ok(())
    }

    /// Writes recorded content without the breaks at its end.
    fn append_chomped(&mut self, tape: &Tape) {
        let start = self.out.mark();
        self.out.append(tape);
        self.out.chomp(start);
    }

    /// Writes a MyST directive. A standard kind without a title is its own
    /// directive, such as `{note}`. Other callouts are an `{admonition}`
    /// with the kind as a class. A callout that folds has the class
    /// `dropdown`. The fence is longer than each run of backticks in the body.
    fn myst_callout(&mut self, callout: &Callout, kind: &str, title: Option<String>, body: &Tape) {
        let mut classes = Vec::new();
        let header = match title {
            None if !kind.is_empty() => format!("{{{kind}}}"),
            title => {
                classes.push(if kind.is_empty() {
                    callout.kind.as_str()
                } else {
                    kind
                });
                let title = title.unwrap_or_else(|| callout.kind.title());
                format!("{{admonition}} {title}")
            }
        };
        if callout.collapse != CalloutCollapse::None {
            classes.push("dropdown");
        }
        let fence = "`".repeat((longest_run(&body.render(None), '`') + 1).max(3));
        self.out.text(&weavon_ast::join_text!(fence, header));
        self.out.cr();
        if !classes.is_empty() {
            self.out
                .text(&weavon_ast::join_text!(":class: ", classes.join(" ")));
            self.out.blankline();
        }
        self.append_chomped(body);
        self.out.cr();
        self.out.text(&fence);
    }
}
