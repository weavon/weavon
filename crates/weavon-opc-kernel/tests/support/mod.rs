//! A codec and a session for the tests, over the Deflate codec of `weavon-base`.
#![allow(
    dead_code,
    unreachable_pub,
    reason = "each test program uses a part of this file"
)]

use weavon_base::deflate::{self, Encoding};
use weavon_opc_kernel::opc::Package;
use weavon_opc_kernel::zip::{Index, Member};
use weavon_opc_kernel::{
    BudgetError, Codec, Error, Fuel, Progress, ReadAt, Result, Session, Sink, Source,
};

/// The codec of `weavon-base` works on a full stream, so this type collects the input
/// and hands out the output.
#[derive(Default)]
pub struct BaseCodec {
    input: Vec<u8>,
    output: Option<Vec<u8>>,
    given: usize,
    length: usize,
    crc: u32,
}

impl BaseCodec {
    fn start(&mut self, length: usize) {
        *self = Self {
            length,
            ..Self::default()
        };
    }

    fn give(&mut self, read: usize, output: &mut [u8]) -> Progress {
        let rest = &self.output.as_deref().unwrap_or_default()[self.given..];
        let written = rest.len().min(output.len());
        output[..written].copy_from_slice(&rest[..written]);
        self.given += written;
        Progress {
            read,
            written,
            done: self.output.is_some() && written == rest.len(),
        }
    }
}

/// The `length` of the directory bounds the output, because the codec has no other way
/// to stop in the middle of a stream.
fn decode_limited(input: &[u8], length: usize, fuel: &mut Fuel) -> Result<Vec<u8>> {
    let mut limited = Fuel::new(length, fuel.steps_left(), 0);
    let decoded = deflate::decode_raw(input, &mut limited);
    fuel.step(fuel.steps_left() - limited.steps_left())?;
    match decoded {
        Err(deflate::DeflateError::Budget(BudgetError::BytesExhausted)) => Err(Error::Size),
        other => Ok(other?),
    }
}

impl Codec for BaseCodec {
    fn start_decode(&mut self, length: u64) -> Result<()> {
        self.start(usize::try_from(length).map_err(|_| Error::Size)?);
        Ok(())
    }

    fn decode(
        &mut self,
        input: &[u8],
        last: bool,
        output: &mut [u8],
        fuel: &mut Fuel,
    ) -> Result<Progress> {
        let read = if self.output.is_none() {
            input.len()
        } else {
            0
        };
        self.input.extend_from_slice(&input[..read]);
        if last && self.output.is_none() {
            self.output = Some(decode_limited(&self.input, self.length, fuel)?);
        }
        Ok(self.give(read, output))
    }

    fn start_encode(&mut self) -> Result<()> {
        self.start(0);
        Ok(())
    }

    fn encode(&mut self, input: &[u8], output: &mut [u8], fuel: &mut Fuel) -> Result<Progress> {
        if self.output.is_none() {
            self.output = Some(deflate::encode_raw(input, Encoding::Fixed, fuel)?);
        }
        Ok(self.give(input.len(), output))
    }

    fn start_crc32(&mut self) {
        self.crc = 0;
    }

    fn crc32(&mut self, data: &[u8]) -> u32 {
        self.crc = !data.iter().fold(!self.crc, |crc, &byte| {
            (0..8).fold(crc ^ u32::from(byte), |n, _| {
                (n >> 1) ^ (0xedb8_8320 * (n & 1))
            })
        });
        self.crc
    }
}

/// Counts the entries that the codec decodes and encodes.
#[derive(Default)]
pub struct Counter {
    codec: BaseCodec,
    pub decoded: usize,
    pub encoded: usize,
}

impl Codec for Counter {
    fn start_decode(&mut self, length: u64) -> Result<()> {
        self.decoded += 1;
        self.codec.start_decode(length)
    }
    fn decode(
        &mut self,
        input: &[u8],
        last: bool,
        output: &mut [u8],
        fuel: &mut Fuel,
    ) -> Result<Progress> {
        self.codec.decode(input, last, output, fuel)
    }
    fn start_encode(&mut self) -> Result<()> {
        self.encoded += 1;
        self.codec.start_encode()
    }
    fn encode(&mut self, input: &[u8], output: &mut [u8], fuel: &mut Fuel) -> Result<Progress> {
        self.codec.encode(input, output, fuel)
    }
    fn start_crc32(&mut self) {
        self.codec.start_crc32();
    }
    fn crc32(&mut self, data: &[u8]) -> u32 {
        self.codec.crc32(data)
    }
}

pub fn with(fuel: Fuel) -> Session<'static> {
    Session::new(fuel, BaseCodec::default())
}

/// Keeps the output, and can fail after a number of chunks.
#[derive(Default)]
pub struct Recorder {
    pub bytes: Vec<u8>,
    pub chunks: usize,
    pub largest: usize,
    pub fail_at: Option<usize>,
}

impl Sink for Recorder {
    fn write_all(&mut self, chunk: &[u8]) -> Result<()> {
        if self.fail_at == Some(self.chunks) {
            return Err(Error::Sink);
        }
        self.chunks += 1;
        self.largest = self.largest.max(chunk.len());
        self.bytes.extend_from_slice(chunk);
        Ok(())
    }
}

/// Reads from memory, and records each range that the crate asks for.
pub struct Spy<'a> {
    pub bytes: &'a [u8],
    pub reads: std::cell::RefCell<Vec<(u64, usize)>>,
}

impl<'a> Spy<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            reads: std::cell::RefCell::default(),
        }
    }
    pub fn source(&self) -> Source<'_> {
        Source::Reader(self)
    }
    pub fn largest(&self) -> usize {
        self.reads.borrow().iter().map(|r| r.1).max().unwrap_or(0)
    }
}

impl ReadAt for Spy<'_> {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> Result<()> {
        self.reads.borrow_mut().push((offset, dst.len()));
        let start = usize::try_from(offset).map_err(|_| Error::Source)?;
        let range = start..start.checked_add(dst.len()).ok_or(Error::Source)?;
        dst.copy_from_slice(self.bytes.get(range).ok_or(Error::Source)?);
        Ok(())
    }
}

/// Decodes each entry of an archive.
pub fn read_all(bytes: &[u8], s: &mut Session<'_>) -> Result<Vec<(String, Vec<u8>)>> {
    let index = Index::open(bytes, s)?;
    index
        .members()
        .map(|member| Ok((member.name().to_owned(), member.read(s)?)))
        .collect()
}

/// Decodes one part of a package.
pub fn content(package: &Package<'_>, name: &str, s: &mut Session<'_>) -> Result<Vec<u8>> {
    let part = package.part(name).ok_or(Error::Dangling)?;
    Ok(part.read(s)?.to_vec())
}

/// The bytes of the local header, the content and the data descriptor.
pub fn local_record(member: Member<'_>, s: &mut Session<'_>) -> Result<Vec<u8>> {
    let mut out = Recorder::default();
    member.copy_raw_to(s, &mut out)?;
    Ok(out.bytes)
}
