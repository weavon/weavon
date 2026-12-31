use crate::{BrotliError::OutputLimit, Result, bits::Window};
use weavon_base::{BoundedBuf, Fuel};

type Sink<'a> = dyn FnMut(&[u8]) -> Result<()> + 'a;

pub(super) struct Output<'a> {
    pub buf: BoundedBuf,
    pub total: usize,
    pub window: Window,
    capacity: usize,
    limit: usize,
    pos: usize,
    sent: usize,
    sink: Option<&'a mut Sink<'a>>,
}

impl<'a> Output<'a> {
    pub fn new(window: Window, limit: usize, sink: Option<&'a mut Sink<'a>>) -> Self {
        let capacity = if sink.is_some() {
            window.size.min(limit)
        } else {
            limit
        };
        Self {
            buf: BoundedBuf::new(),
            total: 0,
            window,
            capacity,
            limit,
            pos: 0,
            sent: 0,
            sink,
        }
    }

    pub fn available(&self) -> usize {
        self.window.size.min(self.total)
    }

    pub fn check(&self, len: usize) -> Result<()> {
        if len > self.limit - self.total {
            return Err(OutputLimit);
        }
        Ok(())
    }

    pub fn prepare(&mut self, len: usize, fuel: &mut Fuel) -> Result<()> {
        let size = (self.total + len).min(self.capacity);
        let old = self.buf.len();
        if size > self.buf.capacity() {
            let target = self
                .buf
                .capacity()
                .saturating_mul(2)
                .min(self.capacity)
                .min(old.saturating_add(fuel.bytes_left()))
                .max(size);
            self.buf.try_reserve_exact(target - old, fuel)?;
        }
        self.buf.extend_zeroed(size - old, fuel)?;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<()> {
        if let Some(send) = &mut self.sink {
            for chunk in self.buf[self.sent..self.pos].chunks(65536) {
                send(chunk)?;
            }
            self.sent = self.pos;
        }
        Ok(())
    }

    fn advance(&mut self, n: usize) -> Result<()> {
        self.total += n;
        self.pos += n;
        if self.sink.is_some() && (self.pos == self.capacity || self.pos - self.sent >= 65536) {
            self.flush()?;
            if self.pos == self.capacity {
                self.pos = 0;
                self.sent = 0;
            }
        }
        Ok(())
    }

    pub fn last(&self, n: usize) -> u8 {
        if n > self.total {
            0
        } else if n <= self.pos {
            self.buf[self.pos - n]
        } else {
            self.buf[self.capacity - (n - self.pos)]
        }
    }

    pub fn push(&mut self, byte: u8) -> Result<()> {
        self.buf[self.pos] = byte;
        self.advance(1)
    }

    pub fn write(&mut self, mut data: &[u8]) -> Result<()> {
        while !data.is_empty() {
            let n = data.len().min(self.buf.len() - self.pos);
            self.buf[self.pos..self.pos + n].copy_from_slice(&data[..n]);
            self.advance(n)?;
            data = &data[n..];
        }
        Ok(())
    }

    pub fn copy(&mut self, back: usize, mut len: usize) -> Result<()> {
        while len != 0 {
            let n = len.min(self.buf.len() - self.pos);
            let end = self.pos + n;
            if back == 1 {
                let byte = self.last(1);
                self.buf[self.pos..end].fill(byte);
            } else {
                let mut written = 0;
                if back > self.pos {
                    let before = back - self.pos;
                    let start = self.capacity - before;
                    written = n.min(before);
                    self.buf.copy_within(start..start + written, self.pos);
                }
                if written < n {
                    let start = self.pos + written - back;
                    let count = (n - written).min(back - written);
                    self.buf
                        .copy_within(start..start + count, self.pos + written);
                    written += count;
                }
                while written < n {
                    let count = written.min(n - written);
                    self.buf
                        .copy_within(self.pos..self.pos + count, self.pos + written);
                    written += count;
                }
            }
            self.advance(n)?;
            len -= n;
        }
        Ok(())
    }
}
