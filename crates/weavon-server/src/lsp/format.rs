//! `textDocument/formatting`.

use weavon::ast::{Block, Pandoc, Text};
use weavon::fmt::{FmtOptions, format_markdown};
use weavon::pipeline::read_bytes;
use weavon::{
    CompatMode, Context, FormatId, WrapOption, Writer, WriterOptions, default_extensions, formats,
};

use super::document::Doc;

/// Returns the formatted text of a document, or `None` for no edit.
pub(super) fn format(doc: &Doc, cx: &mut Context) -> Option<String> {
    let format = doc.format()?;
    let formatted = match format {
        FormatId::Markdown => {
            format_markdown(&doc.text, &FmtOptions::default(), cx)
                .ok()?
                .formatted
        }
        FormatId::Rst
        | FormatId::Org
        | FormatId::Djot
        | FormatId::Asciidoc
        | FormatId::Commonmark
        | FormatId::Gfm => round_trip(&doc.text.replace("\r\n", "\n"), format, cx)?,
        _ => return None,
    };
    (formatted != doc.text).then_some(formatted)
}

/// Writes a text again with the writer of its format. The result is `None`
/// when the reader gets a different document from the new text, or when the
/// new text does not have each word of the text. A comment is an example of
/// text that the document tree does not have.
fn round_trip(text: &str, format: FormatId, cx: &mut Context) -> Option<String> {
    let name = format.as_str();
    let read = |text: &str, spec: &str, cx: &mut Context| -> Option<Pandoc> {
        let read = read_bytes(text.as_bytes(), "", Some(spec), false, false, cx);
        Some(read.ok()?.document)
    };
    let (head, body) = text.split_at(header(text, format));
    // The Org writer writes each identifier of the tree in a drawer. So the
    // tree has only the identifiers of the source.
    let spec = match format {
        FormatId::Org => "org-auto_identifiers",
        _ => name,
    };
    let mut tree = read(body, spec, cx)?;
    // The AsciiDoc reader always makes identifiers, for example `_one`.
    for block in &mut tree.blocks {
        if let Block::Header(header) = block
            && header.1.id.starts_with('_')
            && !body.contains(&*weavon_data::concat2("[[", &header.1.id))
        {
            header.1.id = Text::default();
        }
    }
    let Some(Writer::Text(writer)) = formats::writer_with_mode(name, CompatMode::Native) else {
        return None;
    };
    let mut options = WriterOptions::default();
    options.extensions = default_extensions(name);
    options.wrap_text = WrapOption::WrapPreserve;
    let written = writer.write(&tree, &options, cx).ok()?;
    let mut out = head.trim_end().to_owned();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(written.trim_matches('\n'));
    out.push('\n');
    let same = read(text, name, cx)? == read(&out, name, cx)?;
    (same && has_words(&out, text)).then_some(out)
}

/// Returns the length of the document header, which stays as it is: the
/// keywords of Org, the title and the attributes of AsciiDoc, and the YAML
/// front matter of GitHub Markdown.
fn header(text: &str, format: FormatId) -> usize {
    let end = |mark: &str| text.find(mark).map(|at| at + mark.len());
    match format {
        FormatId::Org if text.starts_with("#+") => end("\n\n"),
        FormatId::Asciidoc if text.starts_with("= ") => end("\n\n"),
        FormatId::Gfm if text.starts_with("---\n") => end("\n---\n"),
        _ => None,
    }
    .unwrap_or(0)
}

/// Returns `true` when `text` has each word of `source` in the same order.
fn has_words(text: &str, source: &str) -> bool {
    let words = |text| str::split(text, |c: char| !c.is_alphanumeric());
    let mut text = words(text);
    words(source).all(|word| word.is_empty() || text.any(|other| other == word))
}
