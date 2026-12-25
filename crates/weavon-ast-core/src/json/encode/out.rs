use std::io;

const FILL_ROOM: usize = 2 << 10;

pub(super) const PIECE: usize = 64 << 10;

/// The text of the encoder. The bytes from `length` are free room that already
/// has a value, so safe code copies a fixed text there without a call.
pub struct Out<'s> {
    bytes: Vec<u8>,
    length: usize,
    sink: Option<Sink<'s>>,
}

struct Sink<'s> {
    writer: &'s mut dyn io::Write,
    result: io::Result<()>,
}

impl<'s> Out<'s> {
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

    #[inline(always)]
    pub(super) fn failed(&self) -> bool {
        matches!(&self.sink, Some(sink) if sink.result.is_err())
    }

    #[inline(always)]
    fn ends_with_comma(&self) -> bool {
        self.bytes[..self.length].last() == Some(&b',')
    }

    #[inline(always)]
    pub(super) fn end_list(&mut self) {
        if self.ends_with_comma() {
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

    /// Appends the first `count` bytes of `text` with a copy of all its bytes.
    #[inline(always)]
    pub(super) fn start_of<const N: usize>(&mut self, text: &[u8; N], count: usize) {
        self.text(text);
        self.length -= N - count;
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

    #[cold]
    #[inline(never)]
    fn grow(&mut self, count: usize) {
        let comma_for_end_list = usize::from(self.ends_with_comma());
        if let Some(sink) = &mut self.sink {
            if sink.result.is_ok() {
                let piece = &self.bytes[..self.length - comma_for_end_list];
                sink.result = sink.writer.write_all(piece);
            }
            self.bytes[0] = b',';
            self.length = comma_for_end_list;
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
