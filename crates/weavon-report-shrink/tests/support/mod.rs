#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    reason = "shared test codec and archive helpers"
)]

use weavon_base::deflate::{self, Encoding};
use weavon_opc_kernel::opc::Package;
use weavon_opc_kernel::zip::Index;
use weavon_opc_kernel::{BudgetError, Codec, Error, Fuel, Progress, Result, Session};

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
        self.crc = crc32_update(self.crc, data);
        self.crc
    }
}

pub fn crc32_update(seed: u32, data: &[u8]) -> u32 {
    !data.iter().fold(!seed, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |n, _| {
            (n >> 1) ^ (0xedb8_8320 * (n & 1))
        })
    })
}

pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(0, data)
}

pub fn fuel() -> Fuel {
    Fuel::new(512 << 20, usize::MAX, 96)
}

pub fn session() -> Session<'static> {
    Session::new(fuel(), BaseCodec::default())
}

pub fn read_zip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let mut s = session();
    let index = Index::open(bytes, &mut s)?;
    index
        .members()
        .map(|member| Ok((member.name().to_owned(), member.read(&mut s)?)))
        .collect()
}

pub fn read_part(package: &Package<'_>, name: &str) -> Result<Vec<u8>> {
    let part = package.part(name).ok_or(Error::Dangling)?;
    Ok(part.read(&mut session())?.to_vec())
}
