use weavon_ast::slicing::EditExt as _;
use weavon_ast::{Block, SortCold as _};

use super::Render;
use super::out::Held;
use crate::CrateResult as Result;

pub(super) struct Note<'a> {
    pub(super) number: usize,
    /// The place of a note from the first of the two times that Pandoc
    /// converts a section heading. The key sorts as text.
    pub(super) heading: Option<String>,
    pub(super) blocks: &'a [Block],
    pub(super) depth: usize,
}

impl Render<'_> {
    /// Writes the reference lines and the notes at the end of the document.
    /// `below` tells whether there is text before them.
    pub(super) fn end(&mut self, mut below: bool) -> Result<()> {
        let recording = self.out.record();
        self.notes()?;
        let notes = self.out.end(recording);
        for line in std::mem::take(&mut self.references) {
            if std::mem::replace(&mut below, true) {
                self.out.put(Held::Cr);
            }
            self.out.text(&line);
        }
        if below && !notes.is_empty() {
            self.out.put(Held::Cr);
        }
        self.out.append(notes);
        Ok(())
    }

    /// Pandoc loses the text of a note in a note, and the number of the lost
    /// note starts again after the outer note.
    fn notes(&mut self) -> Result<()> {
        self.allow_section_div = false;
        let compat = self.context.compat_mode().is_compat();
        if compat {
            self.notes.sort_cold_by(|a, b| {
                (a.heading.is_none(), &a.heading).cmp(&(b.heading.is_none(), &b.heading))
            });
        }
        let mut index = 0;
        while let Some(&Note {
            number,
            blocks,
            depth,
            ..
        }) = self.notes.get(index)
        {
            if index > 0 {
                self.out.put(Held::Blank);
            }
            index += 1;
            let count = self.notes.len();
            if compat {
                self.notes_before = Some(count + 1 - number);
            }
            let end = if blocks.is_empty() { "]:" } else { "]: " };
            self.out
                .text(&weavon_data::wrap_u64("[^", number as u64, end));
            self.out.put(Held::Nest(4));
            self.blocks(blocks, depth)?;
            self.out.put(Held::Close);
            if compat {
                self.notes.truncate_at(count);
            }
        }
        Ok(())
    }
}
