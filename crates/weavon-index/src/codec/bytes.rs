use crate::error::{BoxedError, IndexError, Result};

#[derive(Default)]
pub(crate) struct ByteWriter {
    pub(crate) bytes: Vec<u8>,
}

impl ByteWriter {
    pub(crate) fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn i64(&mut self, value: i64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn raw(&mut self, value: &[u8]) {
        self.bytes.extend_from_slice(value);
    }

    pub(crate) fn varint(&mut self, mut value: u64) {
        while value >= 0x80 {
            self.bytes.push((value as u8) | 0x80);
            value >>= 7;
        }
        self.bytes.push(value as u8);
    }

    pub(crate) fn str(&mut self, value: &str) {
        self.varint(value.len() as u64);
        self.raw(value.as_bytes());
    }
}

pub(crate) struct ByteReader<'a> {
    bytes: &'a [u8],
    section: &'static str,
}

impl<'a> ByteReader<'a> {
    pub(crate) fn new(bytes: &'a [u8], section: &'static str) -> Self {
        ByteReader { bytes, section }
    }

    #[inline(always)]
    pub(crate) fn corrupt(&self, reason: &'static str) -> BoxedError {
        corrupt(self.section, reason)
    }

    #[inline(always)]
    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let Some((head, tail)) = self.bytes.split_at_checked(count) else {
            return Err(self.corrupt(PAST_THE_END));
        };
        self.bytes = tail;
        Ok(head)
    }

    #[inline(always)]
    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let Some((&head, tail)) = self.bytes.split_first_chunk() else {
            return Err(self.corrupt(PAST_THE_END));
        };
        self.bytes = tail;
        Ok(head)
    }

    /// Takes a record of `N` bytes. One check of the length covers each field of the record.
    #[inline(always)]
    pub(crate) fn record<const N: usize>(&mut self) -> Result<Self> {
        Ok(ByteReader::new(self.take(N)?, self.section))
    }

    #[inline(always)]
    pub(crate) fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    #[inline(always)]
    pub(crate) fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    #[inline(always)]
    pub(crate) fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    #[inline(always)]
    pub(crate) fn i64(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.array()?))
    }

    #[inline(always)]
    pub(crate) fn varint(&mut self) -> Result<u64> {
        if let Some((&byte, rest)) = self.bytes.split_first()
            && byte < 0x80
        {
            self.bytes = rest;
            return Ok(u64::from(byte));
        }
        match long_varint(self.bytes) {
            Ok((value, rest)) => {
                self.bytes = rest;
                Ok(value)
            }
            Err(reason) => Err(self.corrupt(reason)),
        }
    }

    #[inline(always)]
    pub(crate) fn varint_u32(&mut self) -> Result<u32> {
        let value = self.varint()?;
        if value > u64::from(u32::MAX) {
            return Err(self.corrupt("a number is larger than 32 bits"));
        }
        Ok(value as u32)
    }

    #[inline(never)]
    pub(crate) fn str(&mut self) -> Result<&'a str> {
        let len = usize::try_from(self.varint()?).unwrap_or(usize::MAX);
        let bytes = self.take(len)?;
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Err(self.corrupt("a text is not UTF-8"));
        };
        Ok(text)
    }

    pub(crate) fn count(&mut self, min_size: usize) -> Result<usize> {
        let count = self.u32()? as usize;
        if count.saturating_mul(min_size) > self.bytes.len() {
            return Err(self.corrupt("a count is larger than the section can hold"));
        }
        Ok(count)
    }

    pub(crate) fn finish(&self) -> Result<()> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(self.corrupt("the section has bytes after its last value"))
        }
    }
}

const PAST_THE_END: &str = "a value runs past the end of the section";

// The functions below take no reference to the reader, so that the loops that
// decode an index keep the reader in registers.

#[cold]
#[inline(never)]
fn corrupt(section: &'static str, reason: &'static str) -> BoxedError {
    IndexError::Corrupt { section, reason }.into()
}

fn long_varint(mut bytes: &[u8]) -> Result<(u64, &[u8]), &'static str> {
    let mut value = 0u64;
    let mut shift = 0;
    while shift < 64 {
        let Some((&byte, rest)) = bytes.split_first() else {
            return Err(PAST_THE_END);
        };
        bytes = rest;
        let part = u64::from(byte & 0x7f);
        if shift == 63 && part > 1 {
            break;
        }
        value |= part << shift;
        if byte & 0x80 == 0 {
            return Ok((value, bytes));
        }
        shift += 7;
    }
    Err("a number is larger than 64 bits")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_round_trip_and_reject_overflow() {
        let mut writer = ByteWriter::default();
        for value in [0, 1, 127, 128, 300, u64::from(u32::MAX), u64::MAX] {
            writer.varint(value);
        }
        let mut reader = ByteReader::new(&writer.bytes, "test");
        for value in [0, 1, 127, 128, 300, u64::from(u32::MAX), u64::MAX] {
            assert_eq!(reader.varint().unwrap(), value);
        }
        reader.finish().unwrap();
        let overflow = [0xff; 10];
        assert!(ByteReader::new(&overflow, "test").varint().is_err());
        assert!(ByteReader::new(&[0x80], "test").varint().is_err());
    }

    #[test]
    fn counts_are_checked_before_allocation() {
        let bytes = [0xff, 0xff, 0xff, 0x7f, 0, 0];
        let mut reader = ByteReader::new(&bytes, "test");
        assert!(matches!(
            reader.count(1).map_err(IndexError::from),
            Err(IndexError::Corrupt {
                section: "test",
                ..
            })
        ));
        let mut reader = ByteReader::new(&[2, 0, 0, 0, 1, 2], "test");
        assert_eq!(reader.count(1).unwrap(), 2);
        let mut reader = ByteReader::new(&[2, 0, 0, 0, 1, 2], "test");
        assert!(reader.count(2).is_err());
    }
}
