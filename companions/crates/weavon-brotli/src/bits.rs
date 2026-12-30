use crate::{BrotliError::*, Result};
use weavon_base::Fuel;

pub(super) struct Window {
    pub size: usize,
    pub large: bool,
}

pub(super) struct Input<'a> {
    data: &'a [u8],
    bits: u32,
    count: u8,
    pub fuel: &'a mut Fuel,
}

impl<'a> Input<'a> {
    pub fn new(data: &'a [u8], fuel: &'a mut Fuel) -> Result<Self> {
        fuel.step(data.len())?;
        Ok(Self {
            data,
            bits: 0,
            count: 0,
            fuel,
        })
    }

    #[inline]
    pub fn read(&mut self, n: u8) -> Result<usize> {
        while self.count < n {
            let (&byte, rest) = self.data.split_first().ok_or(Truncated)?;
            self.bits |= u32::from(byte) << self.count;
            self.count += 8;
            self.data = rest;
        }
        let value = self.bits & ((1 << n) - 1);
        self.bits >>= n;
        self.count -= n;
        Ok(value as usize)
    }

    #[inline]
    pub fn peek_byte(&self) -> usize {
        let next = self.data.first().map_or(0, |b| u32::from(*b));
        ((self.bits | (next << self.count)) & 255) as usize
    }

    pub fn aligned(&mut self, len: usize) -> Result<&'a [u8]> {
        if self.bits != 0 {
            return Err(Padding);
        }
        self.count = 0;
        let (block, rest) = self.data.split_at_checked(len).ok_or(Truncated)?;
        self.data = rest;
        Ok(block)
    }

    pub fn finish(&mut self, allow_trailing: bool) -> Result<()> {
        self.aligned(0)?;
        if !allow_trailing && !self.data.is_empty() {
            return Err(TrailingData);
        }
        Ok(())
    }

    pub fn window(&mut self, max_bits: u8) -> Result<Window> {
        let mut large = false;
        let bits = if self.read(1)? == 0 {
            16
        } else {
            match self.read(3)? {
                0 => match self.read(3)? {
                    0 => 17,
                    1 => {
                        if self.read(1)? != 0 {
                            return Err(Header);
                        }
                        let width = self.read(6)?;
                        if !(10..=62).contains(&width) {
                            return Err(Header);
                        }
                        large = true;
                        width
                    }
                    n => n + 8,
                },
                n => 17 + n,
            }
        };
        if bits > usize::from(max_bits) {
            return Err(WindowLimit);
        }
        let size = ((1u64 << bits) - 16).min(usize::MAX as u64) as usize;
        Ok(Window { size, large })
    }

    pub fn distance_extra(&mut self, bits: u8) -> Result<u64> {
        let mut value = self.read(bits.min(24))? as u64;
        let mut used = 24;
        while used < bits {
            value |= (self.read((bits - used).min(24))? as u64) << used;
            used += 24;
        }
        Ok(value)
    }

    pub fn count(&mut self) -> Result<usize> {
        if self.read(1)? == 0 {
            return Ok(1);
        }
        let n = self.read(3)? as u8;
        Ok(1 + (1 << n) + self.read(n)?)
    }
}
