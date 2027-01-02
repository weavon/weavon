//! The words of the emoji and entity tables, which one text holds.

use weavon_ast::SortCold as _;

/// The start and the end of a word in [`Words`].
pub(super) type Span = (u32, u32);

/// The joined words of a table.
#[derive(Default)]
pub(super) struct Words(pub(super) String);

impl Words {
    pub(super) fn get(&self, (start, end): Span) -> &str {
        let range = start as usize..end as usize;
        self.0.get(range).unwrap_or_default()
    }

    pub(super) fn sort(&self, rows: &mut [(Span, Span)]) {
        rows.sort_cold_by(|&(a, _), &(b, _)| self.get(a).cmp(self.get(b)));
    }

    /// The second word of the row with the first word `word`, in sorted rows.
    pub(super) fn find(&self, rows: &[(Span, Span)], word: &str) -> Option<&str> {
        let index = rows.binary_search_by(|&(first, _)| self.get(first).cmp(word));
        rows.get(index.ok()?).map(|&(_, second)| self.get(second))
    }
}
