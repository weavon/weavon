use super::object::Lexer;

pub(super) struct Room {
    pub(super) items_left: usize,
    pub(super) too_deep: bool,
    pub(super) full: bool,
}

impl Room {
    pub(super) fn lexer<'b>(&self, bytes: &'b [u8], at: usize, max_depth: usize) -> Lexer<'b> {
        let mut lexer = Lexer::new(bytes, at, max_depth);
        lexer.items_left = self.items_left;
        lexer
    }

    pub(super) fn settle(&mut self, lexer: &Lexer<'_>) {
        self.items_left = lexer.items_left;
        self.too_deep |= lexer.too_deep;
        self.full |= lexer.full;
    }

    /// Two lexers can read the same bytes, so the limit also counts the bytes
    /// that each one reads.
    #[inline(never)]
    pub(super) fn settle_read(&mut self, lexer: &Lexer<'_>, start: usize) {
        self.settle(lexer);
        let read = lexer.tokens.pos.max(lexer.reached).saturating_sub(start);
        self.take(read / 32);
    }

    #[inline(never)]
    pub(super) fn take(&mut self, items: usize) {
        self.full |= items > self.items_left;
        self.items_left = self.items_left.saturating_sub(items);
    }
}
