use crate::{Error, Fuel, Result, session::CHUNK};
use core::{fmt, ops::Range};
use weavon_base::BoundedBuf;

/// Bytes that the crate can read at each offset.
pub trait ReadAt {
    /// Returns the number of bytes.
    fn len(&self) -> u64;

    /// Returns `true` when there is no byte.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Fills `dst` with the bytes from `offset`, or fails with [`Error::Source`].
    /// A source that reads less at a time repeats the read itself.
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> Result<()>;
}

/// Takes the bytes of a new archive from the first to the last.
///
/// The crate never goes back, so a sink can be a pipe. It cannot take back a
/// chunk when a later step fails, so a caller publishes the result only after
/// the operation returns.
pub trait Sink {
    /// Takes all of `chunk`, or fails with [`Error::Sink`].
    fn write_all(&mut self, chunk: &[u8]) -> Result<()>;
}

/// The bytes of an archive.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    /// Bytes in memory. The crate borrows them.
    Bytes(&'a [u8]),
    /// Bytes that the crate reads into its scratch buffer.
    Reader(&'a dyn ReadAt),
}

impl fmt::Debug for Source<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Self::Bytes(_) => "Bytes",
            Self::Reader(_) => "Reader",
        };
        write!(f, "{kind}({})", self.len())
    }
}

impl<'a> From<&'a [u8]> for Source<'a> {
    fn from(bytes: &'a [u8]) -> Self {
        Self::Bytes(bytes)
    }
}
impl<'a> From<&'a alloc::vec::Vec<u8>> for Source<'a> {
    fn from(bytes: &'a alloc::vec::Vec<u8>) -> Self {
        Self::Bytes(bytes)
    }
}
impl<'a> From<&'a dyn ReadAt> for Source<'a> {
    fn from(reader: &'a dyn ReadAt) -> Self {
        Self::Reader(reader)
    }
}

impl<'a> Source<'a> {
    pub(crate) fn len(&self) -> u64 {
        match self {
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::Reader(reader) => reader.len(),
        }
    }

    pub(crate) fn fetch<'b>(
        &self,
        offset: u64,
        len: usize,
        buf: &'b mut BoundedBuf,
        fuel: &mut Fuel,
    ) -> Result<&'b [u8]>
    where
        'a: 'b,
    {
        match *self {
            Self::Bytes(bytes) => usize::try_from(offset)
                .ok()
                .and_then(|start| bytes.get(start..)?.get(..len))
                .ok_or(Error::Source),
            Self::Reader(reader) => {
                room(buf, len, fuel)?;
                fuel.step(len)?;
                let dst = &mut buf[..len];
                reader.read_exact_at(offset, dst)?;
                Ok(dst)
            }
        }
    }
}

pub(crate) fn room(buf: &mut BoundedBuf, len: usize, fuel: &mut Fuel) -> Result<()> {
    if let Some(more) = len.checked_sub(buf.len()) {
        buf.extend_zeroed(more, fuel)?;
    }
    Ok(())
}

/// A range of the source, one chunk at a time.
pub(crate) struct Input<'a> {
    source: Source<'a>,
    rest: Range<u64>,
    /// The part of the scratch buffer that the caller did not consume.
    held: Range<usize>,
}

impl<'a> Input<'a> {
    pub(crate) fn new(source: Source<'a>, range: Range<u64>) -> Self {
        Self {
            source,
            rest: range,
            held: 0..0,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    /// Returns the next bytes, and whether they are the last ones.
    pub(crate) fn chunk<'b>(
        &mut self,
        buf: &'b mut BoundedBuf,
        fuel: &mut Fuel,
    ) -> Result<(&'b [u8], bool)>
    where
        'a: 'b,
    {
        let left = self.rest.end - self.rest.start;
        let len = left.min(CHUNK as u64) as usize;
        if let Source::Bytes(_) = self.source {
            let chunk = self.source.fetch(self.rest.start, len, buf, fuel)?;
            return Ok((chunk, len as u64 == left));
        }
        if self.held.is_empty() {
            self.source.fetch(self.rest.start, len, buf, fuel)?;
            self.held = 0..len;
        }
        let last = self.held.len() as u64 == left;
        Ok((&buf[self.held.clone()], last))
    }

    pub(crate) fn consume(&mut self, count: usize) {
        self.rest.start += count as u64;
        self.held.start = (self.held.start + count).min(self.held.end);
    }
}
