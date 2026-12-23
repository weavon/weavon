const FILL_ROOM: usize = 2 << 10;

/// The text of the encoder. The bytes from `length` are free room that already
/// has a value, so safe code copies a fixed text there without a call.
pub struct Out {
    bytes: Vec<u8>,
    length: usize,
}

impl Out {
    pub(super) fn with_room(count: usize) -> Self {
        Self {
            bytes: vec![0; count],
            length: 0,
        }
    }

    pub(super) fn append(text: &mut Vec<u8>, write: impl FnOnce(&mut Self)) {
        let mut out = Self {
            length: text.len(),
            bytes: std::mem::take(text),
        };
        write(&mut out);
        out.bytes.truncate(out.length);
        *text = out.bytes;
    }

    #[inline(always)]
    pub(super) fn len(&self) -> usize {
        self.length
    }

    pub(super) fn written(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    #[inline(always)]
    pub(super) fn remove_last(&mut self, count: usize) {
        self.length -= count;
    }

    /// Gives free room to `write`, which returns the number of bytes that it used.
    #[inline(always)]
    pub(super) fn fill(&mut self, write: impl FnOnce(&mut [u8]) -> usize) {
        let end = self.length + FILL_ROOM;
        if end > self.bytes.len() {
            self.grow(FILL_ROOM);
        }
        self.length += write(&mut self.bytes[self.length..end]);
    }

    /// Appends a fixed text with an inline copy, which is fast and makes the
    /// program larger. Code that runs seldom calls `push` and
    /// `extend_from_slice`.
    #[inline(always)]
    pub(super) fn text<const N: usize>(&mut self, text: &[u8; N]) {
        match self.bytes[self.length..].first_chunk_mut() {
            Some(room) => {
                *room = *text;
                self.length += N;
            }
            None => self.extend_from_slice(text),
        }
    }

    #[inline(never)]
    pub(super) fn push(&mut self, byte: u8) {
        self.text(&[byte]);
    }

    #[inline(never)]
    pub(super) fn extend_from_slice(&mut self, text: &[u8]) {
        let end = self.length + text.len();
        if end > self.bytes.len() {
            self.grow(text.len());
        }
        self.bytes[self.length..end].copy_from_slice(text);
        self.length = end;
    }

    #[cold]
    #[inline(never)]
    fn grow(&mut self, count: usize) {
        let least = self.length + count;
        let mut size = least + self.length.clamp(256, 64 << 10);
        if least <= self.bytes.capacity() {
            size = size.min(self.bytes.capacity());
        }
        self.bytes.resize(size, 0);
    }
}
