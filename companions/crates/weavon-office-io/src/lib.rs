//! Office package sessions over in-memory files and the caller's remaining budget.
#![forbid(unsafe_code)]
#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use core::ops::{Deref, DerefMut};
use weavon_base::{
    BoundedBuf, BudgetError, Fuel,
    deflate::{self, Encoding},
};
use weavon_opc_kernel::{Codec, Error, Progress, Result, Session};

#[derive(Default)]
struct Deflate {
    input: BoundedBuf,
    output: Option<Vec<u8>>,
    given: usize,
    length: usize,
    crc: u32,
}

impl Deflate {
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

impl Codec for Deflate {
    fn start_decode(&mut self, length: u64) -> Result<()> {
        self.input = BoundedBuf::new();
        self.output = None;
        self.given = 0;
        self.length = usize::try_from(length).map_err(|_| Error::Size)?;
        Ok(())
    }

    fn decode(
        &mut self,
        input: &[u8],
        last: bool,
        output: &mut [u8],
        fuel: &mut Fuel,
    ) -> Result<Progress> {
        if self.output.is_some() {
            return Ok(self.give(0, output));
        }
        self.input.extend_from_slice(input, fuel)?;
        if last {
            let grant = self.length.min(fuel.bytes_left());
            let mut limited = Fuel::new(grant, fuel.steps_left(), 0);
            let decoded = deflate::decode_raw(&self.input, &mut limited);
            fuel.step(fuel.steps_left() - limited.steps_left())?;
            fuel.reserve(grant - limited.bytes_left())?;
            self.output = Some(match decoded {
                Err(deflate::DeflateError::Budget(BudgetError::BytesExhausted))
                    if self.length == grant =>
                {
                    return Err(Error::Size);
                }
                other => other?,
            });
        }
        Ok(self.give(input.len(), output))
    }

    fn start_encode(&mut self) -> Result<()> {
        self.start_decode(0)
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

/// Lends the current fuel to an OPC operation. Drop returns the unspent fuel even on error.
pub fn session(fuel: &mut Fuel) -> Budget<'_> {
    let remaining = core::mem::replace(fuel, Fuel::new(0, 0, 0));
    Budget {
        caller: fuel,
        inner: Session::new(remaining, Deflate::default()),
    }
}

pub struct Budget<'a> {
    caller: &'a mut Fuel,
    inner: Session<'static>,
}

impl Deref for Budget<'_> {
    type Target = Session<'static>;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for Budget<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl Drop for Budget<'_> {
    fn drop(&mut self) {
        core::mem::swap(self.caller, &mut self.inner.fuel);
    }
}

pub mod zip {
    use super::*;

    /// Keeps the source beside its index to compare raw records after an edit.
    pub struct Index<'a> {
        bytes: &'a [u8],
        inner: weavon_opc_kernel::zip::Index<'a>,
    }

    impl<'a> Index<'a> {
        pub fn open(bytes: &'a [u8], f: &mut Fuel) -> Result<Self> {
            let inner = weavon_opc_kernel::zip::Index::open(bytes, &mut session(f))?;
            Ok(Self { bytes, inner })
        }

        pub fn names(&self) -> impl Iterator<Item = &str> {
            self.inner.members().map(|m| m.name())
        }

        pub fn local_record(&self, name: &str) -> Option<&'a [u8]> {
            let range = self.inner.member(name)?.local_range();
            self.bytes.get(range.start as usize..range.end as usize)
        }

        pub fn read(&self, name: &str, f: &mut Fuel) -> Result<Option<Vec<u8>>> {
            self.inner
                .member(name)
                .map(|m| m.read(&mut session(f)))
                .transpose()
        }

        pub fn write_replacing(&self, name: &str, data: &[u8], f: &mut Fuel) -> Result<Vec<u8>> {
            self.inner.write_replacing(&[(name, data)], &mut session(f))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decode_failure_spends_the_work_and_a_new_stream_starts_cleanly() -> Result<()> {
        let mut fuel = Fuel::new(65536, 65536, 8);
        let data = b"the decoded data";
        let coded = deflate::encode_raw(data, Encoding::Fixed, &mut fuel)?;
        let mut output = [0; 32];
        let mut codec = Deflate::default();
        codec.start_decode(5)?;
        let before = fuel.bytes_left();
        assert!(matches!(
            codec.decode(&coded, true, &mut output, &mut fuel),
            Err(Error::Size)
        ));
        assert!(before - fuel.bytes_left() > coded.len());
        codec.start_decode(data.len() as u64)?;
        let first = codec.decode(&coded[..2], false, &mut output, &mut fuel)?;
        assert_eq!((first.read, first.written, first.done), (2, 0, false));
        let second = codec.decode(&coded[2..], true, &mut output[..3], &mut fuel)?;
        assert_eq!(
            (second.read, second.written, second.done),
            (coded.len() - 2, 3, false)
        );
        let end = codec.decode(&[], true, &mut output[3..], &mut fuel)?;
        assert!(end.done);
        assert_eq!(&output[..3 + end.written], data);
        Ok(())
    }

    #[test]
    fn session_returns_fuel_on_an_early_exit() -> Result<()> {
        let mut fuel = Fuel::new(256, 256, 4);
        {
            let mut borrowed = session(&mut fuel);
            borrowed.fuel.reserve(100)?;
            borrowed.fuel.step(70)?;
        }
        assert_eq!((fuel.bytes_left(), fuel.steps_left()), (156, 186));
        Ok(())
    }
}
