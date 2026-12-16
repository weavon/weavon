//! Plain text as Pandoc inlines and blocks.
//!
//! A blank line ends a paragraph. A line break inside a paragraph is a
//! `SoftBreak`, so an output format can wrap the text again. Lines that
//! start with `>` are a block quote, and `>>` is a quote in a quote.

use weavon_ast::{Block, Inline};

use crate::MailError;
use crate::render::DocumentWriter;

/// The deepest block quote. A deeper `>` stays in the text.
const MAX_QUOTE_DEPTH: usize = 16;
/// The largest paragraph, in inlines. A longer paragraph continues in a new
/// one, so a body with no blank line never sits in memory as a whole.
const MAX_PARAGRAPH_INLINES: usize = 8_192;

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_ascii_whitespace())
        .filter(|word| !word.is_empty())
}

/// Returns the words of `text` as `Str` inlines with a `Space` between
/// each two.
pub(crate) fn inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    push_words(&mut out, text);
    out
}

fn push_words(out: &mut Vec<Inline>, text: &str) {
    for word in words(text) {
        if !matches!(out.last(), None | Some(Inline::SoftBreak)) {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(word.into()));
    }
}

/// Returns the quote depth of `line` and the text after the quote marks.
fn quote(line: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    while depth < MAX_QUOTE_DEPTH {
        match rest.trim_start_matches(' ').strip_prefix('>') {
            Some(after) => {
                depth += 1;
                rest = after;
            }
            None => break,
        }
    }
    (depth, rest)
}

struct TextWriter<'d, 'o> {
    doc: &'d mut DocumentWriter<'o>,
    depth: usize,
    paragraph: Vec<Inline>,
}

impl TextWriter<'_, '_> {
    fn end_paragraph(&mut self) -> Result<(), MailError> {
        if self.paragraph.is_empty() {
            return Ok(());
        }
        let inlines = std::mem::take(&mut self.paragraph);
        self.doc.block(&Block::Para(inlines))
    }

    fn set_depth(&mut self, depth: usize) -> Result<(), MailError> {
        while self.depth < depth {
            self.doc.open_quote()?;
            self.depth += 1;
        }
        while self.depth > depth {
            self.doc.close_quote()?;
            self.depth -= 1;
        }
        Ok(())
    }

    fn line(&mut self, line: &str) -> Result<(), MailError> {
        let (depth, text) = quote(line);
        if depth != self.depth {
            self.end_paragraph()?;
            self.set_depth(depth)?;
        }
        if words(text).next().is_none() {
            return self.end_paragraph();
        }
        if !self.paragraph.is_empty() {
            self.paragraph.push(Inline::SoftBreak);
        }
        push_words(&mut self.paragraph, text);
        if self.paragraph.len() >= MAX_PARAGRAPH_INLINES {
            self.end_paragraph()?;
        }
        Ok(())
    }
}

/// Writes `text` as paragraphs and block quotes.
pub(crate) fn write_text(doc: &mut DocumentWriter<'_>, text: &str) -> Result<(), MailError> {
    let mut writer = TextWriter {
        doc,
        depth: 0,
        paragraph: Vec::new(),
    };
    for line in text.split('\n') {
        writer.line(line)?;
    }
    writer.end_paragraph()?;
    writer.set_depth(0)
}
