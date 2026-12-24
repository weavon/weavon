//! Clean Markdown for language models (ADR 34 item 6).
//!
//! The output is GitHub-Flavored Markdown with no line wrapping, no raw
//! HTML, no fenced or HTML divs and spans, and no attribute braces on
//! headings, links, images or code. Each canonical callout is a GitHub
//! alert (`> [!NOTE]`).

use weavon_ast::callout::{Callout, CalloutKind};
use weavon_ast::{Block, Pandoc, Text};
use weavon_core::{Context, Extension, Extensions, WrapOption, WriterOptions};

use crate::{Dialect, Result, Variant, W};

/// Returns the extensions of [`write_llm_markdown`]: the `gfm` defaults
/// without `raw_html` and `tex_math_gfm`, and with `grid_tables` for a
/// table that a pipe table cannot show.
pub fn llm_markdown_extensions() -> Extensions {
    let mut extensions = weavon_core::default_extensions("gfm");
    extensions.disable(Extension::RawHtml);
    extensions.disable(Extension::TexMathGfm);
    extensions.enable(Extension::GridTables);
    extensions
}

/// Writes clean, token-efficient Markdown for a language model.
///
/// The writer replaces the extensions of `options` with
/// [`llm_markdown_extensions`] and writes paragraphs on one line
/// ([`WrapOption::WrapNone`]). The other options apply as given, for
/// example a template for standalone output.
pub fn write_llm_markdown(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> weavon_core::Result<Text> {
    let mut options = options.clone();
    options.extensions = llm_markdown_extensions();
    options.wrap_text = WrapOption::WrapNone;
    crate::write_dialect(doc, &options, context, Variant::Commonmark, Dialect::Llm)
}

/// Returns the GitHub alert marker for a callout kind. GitHub has five
/// alert kinds, so the other kinds use the nearest one.
fn alert_marker(kind: &CalloutKind) -> &'static str {
    match kind {
        CalloutKind::Tip | CalloutKind::Success => "TIP",
        CalloutKind::Important => "IMPORTANT",
        CalloutKind::Warning | CalloutKind::Bug => "WARNING",
        CalloutKind::Caution | CalloutKind::Danger | CalloutKind::Failure => "CAUTION",
        _ => "NOTE",
    }
}

impl W<'_> {
    /// Writes a callout as a GitHub alert. The title is a bold first
    /// paragraph. A callout without a title whose kind is not an alert kind
    /// gets its kind name as the title, so that the kind is not lost.
    pub(crate) fn alert(&mut self, callout: &Callout, blocks: &[Block]) -> Result<()> {
        let marker = alert_marker(&callout.kind);
        let title = match callout.title.as_deref() {
            Some(title) if !title.trim().is_empty() => Some(title.replace('\n', " ")),
            _ if !marker.eq_ignore_ascii_case(callout.kind.as_str()) => Some(callout.kind.title()),
            _ => None,
        };
        self.out.text("> ");
        self.out.open_prefix("> ");
        self.out.text(&weavon_ast::join_text!("[!", marker, "]"));
        self.out.cr();
        if let Some(title) = title {
            let title = self.escape_text(&title);
            self.out.text(&weavon_ast::join_text!("**", title, "**"));
            self.out.blankline();
        }
        self.write_blocks(blocks)?;
        self.out.close();
        self.out.blankline();
        Ok(())
    }
}
