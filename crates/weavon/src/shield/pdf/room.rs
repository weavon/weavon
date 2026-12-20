use super::lex::Lexer;

/// The values and the comments that the objects of one document can still
/// hold.
pub(super) struct Room {
    pub(super) items_left: usize,
    pub(super) too_deep: bool,
    pub(super) full: bool,
}

impl Room {
    pub(super) fn lexer<'b>(&self, bytes: &'b [u8], at: usize, max_depth: usize) -> Lexer<'b> {
        Lexer {
            items_left: self.items_left,
            ..Lexer::new(bytes, at, max_depth)
        }
    }

    pub(super) fn settle(&mut self, lexer: &Lexer<'_>) {
        self.items_left = lexer.items_left;
        self.too_deep |= lexer.too_deep;
        self.full |= lexer.full;
    }

    /// Settles a lexer that started at `start`. Two such lexers can read the
    /// same bytes, so the limit also counts the bytes that they read.
    pub(super) fn settle_read(&mut self, lexer: &Lexer<'_>, start: usize) {
        self.settle(lexer);
        let read = lexer.at.max(lexer.reached).saturating_sub(start);
        self.take(read / 32);
    }

    pub(super) fn take(&mut self, items: usize) {
        self.full |= items > self.items_left;
        self.items_left = self.items_left.saturating_sub(items);
    }
}
