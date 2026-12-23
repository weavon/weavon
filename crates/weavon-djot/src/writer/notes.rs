use weavon_ast::slicing::EditExt as _;
use weavon_ast::{Block, SortCold as _};
use weavon_layout::{self as layout, Doc};

use super::Render;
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
    /// Pandoc loses the text of a note in a note, and the number of the lost
    /// note starts again after the outer note.
    pub(super) fn notes(&mut self) -> Result<Vec<Doc>> {
        self.allow_section_div = false;
        if self.context.compat_mode().is_compat() {
            self.notes.sort_cold_by(|a, b| {
                (a.heading.is_none(), &a.heading).cmp(&(b.heading.is_none(), &b.heading))
            });
        }
        let mut docs = Vec::new();
        let mut index = 0;
        while let Some(&Note {
            number,
            blocks,
            depth,
            ..
        }) = self.notes.get(index)
        {
            index += 1;
            let count = self.notes.len();
            if self.context.compat_mode().is_compat() {
                self.notes_before = Some(count + 1 - number);
            }
            let body = self.blocks(blocks, depth)?;
            if self.context.compat_mode().is_compat() {
                self.notes.truncate_at(count);
            }
            let end = if blocks.is_empty() { "]:" } else { "]: " };
            let label = weavon_data::wrap_u64("[^", number as u64, end);
            docs.push(layout::hang(4, layout::literal(label), body));
        }
        Ok(docs)
    }
}
