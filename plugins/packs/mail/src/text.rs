//! Plain text as Pandoc inlines and blocks.
//!
//! A blank line ends a paragraph. A line break inside a paragraph is a
//! `SoftBreak`, so an output format can wrap the text again. Lines that
//! start with `>` are a block quote, and `>>` is a quote in a quote. A
//! paragraph holds at most `MAX_BUFFERED_INLINES` inlines, and the text
//! after them starts a new paragraph.

use weavon_ast::{Block, Inline, Text};
use weavon_plugin_kit::doc::{DocumentWriter, push_word};
use weavon_plugin_kit::text::{next_word, skip_chars, split};
use weavon_plugin_kit::work::{Kept, check_fuel};
use weavon_plugin_sdk::Failure;

const MAX_QUOTE_DEPTH: usize = 16;
const MAX_BUFFERED_INLINES: usize = 8_192;

fn quote(line: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    while depth < MAX_QUOTE_DEPTH && rest.starts_with([' ', '>']) {
        match skip_chars(rest, |c| c == ' ').strip_prefix('>') {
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
    paragraph: Kept<Vec<Inline>>,
}

impl TextWriter<'_, '_> {
    fn end_paragraph(&mut self) -> Result<(), Failure> {
        if self.paragraph.is_empty() {
            return Ok(());
        }
        let inlines = std::mem::take(&mut *self.paragraph);
        self.doc.block(Block::Para(inlines))
    }

    fn set_depth(&mut self, depth: usize) -> Result<(), Failure> {
        while self.depth < depth {
            self.doc.open_quote()?;
            self.depth += 1;
        }
        while self.depth > depth {
            self.doc.close()?;
            self.depth -= 1;
        }
        Ok(())
    }

    fn line(&mut self, line: &str) -> Result<(), Failure> {
        let (depth, text) = quote(line);
        if depth != self.depth {
            self.end_paragraph()?;
            self.set_depth(depth)?;
        }
        let Some((word, mut rest)) = next_word(text) else {
            return self.end_paragraph();
        };
        self.word(Inline::SoftBreak, word)?;
        while let Some((word, after)) = next_word(rest) {
            self.word(Inline::Space, word)?;
            rest = after;
        }
        Ok(())
    }

    fn word(&mut self, separator: Inline, word: &str) -> Result<(), Failure> {
        /// The number of inlines between two questions to the host.
        const ASKED_INLINES: usize = 64;
        if self.paragraph.len() + 2 > MAX_BUFFERED_INLINES {
            self.end_paragraph()?;
        }
        if self.paragraph.len() % ASKED_INLINES < 2 {
            check_fuel(0)?;
        }
        if !self.paragraph.is_empty() {
            self.paragraph.push(separator);
        }
        let mut text = Text::default();
        push_word(&mut text, word);
        self.paragraph.push(Inline::Str(text));
        Ok(())
    }
}

pub(crate) fn write_text(doc: &mut DocumentWriter<'_>, text: &str) -> Result<(), Failure> {
    let mut writer = TextWriter {
        doc,
        depth: 0,
        paragraph: Kept::default(),
    };
    for line in split(text, "\n") {
        writer.line(line)?;
    }
    writer.end_paragraph()?;
    writer.set_depth(0)
}
