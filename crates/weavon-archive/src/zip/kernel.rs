use std::cell::Cell;
use std::fmt;
use std::io;

use flate2::{Compress, Compression, Crc, FlushCompress, FlushDecompress, Status};
use weavon_base::deflate::DeflateError;
use weavon_core::byte_source::ByteSource;
use weavon_opc_kernel::{Codec, Error, Fuel, Progress, ReadAt, Result};

use super::reader::{Inflater, start_inflate};

/// The Deflate and CRC-32 of `weavon-opc-kernel` through `flate2`.
///
/// It compresses with the settings of [`ArchiveWriter`](super::ArchiveWriter).
/// `flate2` does not tell the kinds of a fault apart, so each fault in the
/// compressed data is [`DeflateError::Block`].
#[derive(Default)]
pub struct FlateCodec {
    inflater: Option<Inflater>,
    encoder: Option<Compress>,
    crc: Crc,
}

impl fmt::Debug for FlateCodec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FlateCodec").finish_non_exhaustive()
    }
}

const FAULT: Error = Error::Deflate(DeflateError::Block);

fn progress(before: (u64, u64), after: (u64, u64), status: Status) -> Progress {
    Progress {
        read: (after.0 - before.0) as usize,
        written: (after.1 - before.1) as usize,
        done: status == Status::StreamEnd,
    }
}

impl Codec for FlateCodec {
    fn start_decode(&mut self, _length: u64) -> Result<()> {
        start_inflate(&mut self.inflater);
        Ok(())
    }

    fn decode(
        &mut self,
        input: &[u8],
        _last: bool,
        output: &mut [u8],
        _fuel: &mut Fuel,
    ) -> Result<Progress> {
        let inflater = self.inflater.as_mut().ok_or(FAULT)?;
        let before = (inflater.total_in(), inflater.total_out());
        let status = inflater
            .decompress(input, output, FlushDecompress::None)
            .map_err(|_| FAULT)?;
        let after = (inflater.total_in(), inflater.total_out());
        Ok(progress(before, after, status))
    }

    fn start_encode(&mut self) -> Result<()> {
        self.encoder
            .get_or_insert_with(|| Compress::new(Compression::default(), false))
            .reset();
        Ok(())
    }

    fn encode(&mut self, input: &[u8], output: &mut [u8], _fuel: &mut Fuel) -> Result<Progress> {
        let encoder = self.encoder.as_mut().ok_or(FAULT)?;
        let flush = if input.is_empty() {
            FlushCompress::Finish
        } else {
            FlushCompress::None
        };
        let before = (encoder.total_in(), encoder.total_out());
        let status = encoder.compress(input, output, flush).map_err(|_| FAULT)?;
        let after = (encoder.total_in(), encoder.total_out());
        Ok(progress(before, after, status))
    }

    fn start_crc32(&mut self) {
        self.crc.reset();
    }

    fn crc32(&mut self, data: &[u8]) -> u32 {
        self.crc.update(data);
        self.crc.sum()
    }
}

/// Reads a [`ByteSource`] for `weavon-opc-kernel`.
///
/// The kernel has no type for a system error, so a failed read is
/// [`Error::Source`] there and [`KernelSource::take_error`] has the cause.
pub struct KernelSource<'a> {
    source: &'a dyn ByteSource,
    error: Cell<Option<io::Error>>,
}

impl fmt::Debug for KernelSource<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KernelSource")
            .field("len", &self.source.len())
            .finish_non_exhaustive()
    }
}

impl<'a> KernelSource<'a> {
    /// Reads from `source`.
    pub fn new(source: &'a dyn ByteSource) -> Self {
        Self {
            source,
            error: Cell::new(None),
        }
    }

    /// Returns the error of the last failed read and removes it.
    pub fn take_error(&self) -> Option<io::Error> {
        self.error.take()
    }
}

impl ReadAt for KernelSource<'_> {
    fn len(&self) -> u64 {
        self.source.len()
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> Result<()> {
        self.source.read_exact_at(offset, dst).map_err(|error| {
            self.error.set(Some(error));
            Error::Source
        })
    }
}
