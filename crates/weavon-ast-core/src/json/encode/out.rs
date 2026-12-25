use std::io;

/// The free room that [`Out::fill`] gives.
const FILL_ROOM: usize = 2 << 10;

/// The least number of bytes in each write to a sink, other than the last one.
pub(super) const PIECE: usize = 64 << 10;

/// The text of the encoder. The bytes from `length` are free room that already
/// has a value, so safe code copies a fixed text there without a call.
pub struct Out<'s> {
    bytes: Vec<u8>,
    length: usize,
    sink: Option<Sink<'s>>,
}

/// The writer that receives the text when the free room is empty.
struct Sink<'s> {
    writer: &'s mut dyn io::Write,
    result: io::Result<()>,
}

impl<'s> Out<'s> {
    /// Appends to `text`, which holds the full result.
    pub(super) fn append(text: &mut Vec<u8>, write: impl FnOnce(&mut Self)) {
        let mut out = Self {
            length: text.len(),
            bytes: std::mem::take(text),
            sink: None,
        };
        write(&mut out);
        out.bytes.truncate(out.length);
        *text = out.bytes;
    }

    /// Sends the text to `writer` in pieces.
    pub(super) fn stream(
        writer: &'s mut dyn io::Write,
        write: impl FnOnce(&mut Self),
    ) -> io::Result<()> {
        let mut out = Self {
            bytes: vec![0; PIECE + 2 * FILL_ROOM],
            length: 0,
            sink: Some(Sink {
                writer,
                result: Ok(()),
            }),
        };
        write(&mut out);
        match out.sink {
            Some(Sink { writer, result }) => {
                result.and_then(|()| writer.write_all(&out.bytes[..out.length]))
            }
            None => Ok(()),
        }
    }

    /// Returns `true` when the sink refused a piece, so more text is not useful.
    #[inline(always)]
    pub(super) fn failed(&self) -> bool {
        matches!(&self.sink, Some(sink) if sink.result.is_err())
    }

    /// Removes `count` bytes. Only the bytes of the last call and a comma at
    /// the end are sure to be in the buffer.
    #[inline(always)]
    pub(super) fn remove_last(&mut self, count: usize) {
        self.length -= count;
    }

    /// Removes the comma after the last item of a list. An empty list has no comma.
    #[inline(always)]
    pub(super) fn end_list(&mut self) {
        if self.bytes[..self.length].last() == Some(&b',') {
            self.length -= 1;
        }
    }

    /// Gives free room to `write`, which returns the number of bytes that it used.
    #[inline(always)]
    pub(super) fn fill(&mut self, write: impl FnOnce(&mut [u8]) -> usize) {
        if self.length + FILL_ROOM > self.bytes.len() {
            self.grow(FILL_ROOM);
        }
        let end = self.length + FILL_ROOM;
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
            return self.extend_slowly(text);
        }
        self.bytes[self.length..end].copy_from_slice(text);
        self.length = end;
    }

    /// Appends a text for which the room is too small. A sink gets a long text in parts.
    #[cold]
    #[inline(never)]
    fn extend_slowly(&mut self, text: &[u8]) {
        let most = if self.sink.is_some() {
            PIECE
        } else {
            text.len()
        };
        for part in text.chunks(most) {
            self.grow(part.len());
            self.extend_from_slice(part);
        }
    }

    /// Makes room for `count` bytes.
    #[cold]
    #[inline(never)]
    fn grow(&mut self, count: usize) {
        if let Some(sink) = &mut self.sink {
            // The encoder can remove a comma at the end.
            let comma = usize::from(self.bytes[..self.length].last() == Some(&b','));
            if sink.result.is_ok() {
                let piece = &self.bytes[..self.length - comma];
                sink.result = sink.writer.write_all(piece);
            }
            self.bytes[0] = b',';
            self.length = comma;
            return;
        }
        let least = self.length + count;
        let mut size = least + self.length.clamp(256, 64 << 10);
        if least <= self.bytes.capacity() {
            size = size.min(self.bytes.capacity());
        }
        self.bytes.resize(size, 0);
    }
}
