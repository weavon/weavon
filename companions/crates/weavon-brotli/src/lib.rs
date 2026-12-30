#![no_std]
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

extern crate alloc;

mod bits;
mod block;
mod context;
mod dictionary;
mod output;
mod prefix;

use alloc::vec::Vec;
use bits::Input;
use output::Output;
use weavon_base::{BudgetError, Fuel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrotliError {
    Budget(BudgetError),
    Header,
    InputLimit,
    WindowLimit,
    OutputLimit,
    Truncated,
    Padding,
    Metadata,
    BlockLength,
    BlockType,
    Huffman,
    ContextMap,
    Distance,
    TrailingData,
    Writer,
}

impl From<BudgetError> for BrotliError {
    fn from(error: BudgetError) -> Self {
        Self::Budget(error)
    }
}

type Result<T> = core::result::Result<T, BrotliError>;
use BrotliError::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrotliLimits {
    pub max_output_bytes: usize,
    pub max_window_bits: u8,
    pub allow_trailing: bool,
}

impl Default for BrotliLimits {
    fn default() -> Self {
        Self {
            max_output_bytes: 16 << 20,
            max_window_bits: 62,
            allow_trailing: false,
        }
    }
}

impl BrotliLimits {
    /// Limit one PDF stage by its coded length, the original length before any
    /// filters, and the smaller of the host and remaining document grants.
    pub fn for_pdf(stage_len: usize, original_len: usize, grant: usize) -> Result<Self> {
        let mut limits = Self::default();
        if stage_len.max(original_len) > limits.max_output_bytes {
            return Err(InputLimit);
        }
        let expansion = stage_len
            .min(original_len)
            .saturating_mul(128)
            .saturating_add(65536);
        limits.max_output_bytes = limits.max_output_bytes.min(grant).min(expansion);
        Ok(limits)
    }
}

impl From<usize> for BrotliLimits {
    fn from(max_output_bytes: usize) -> Self {
        Self {
            max_output_bytes,
            ..Self::default()
        }
    }
}

/// Decode one stream. The result is available only after the final padding check.
pub fn decode(coded: &[u8], limits: impl Into<BrotliLimits>, fuel: &mut Fuel) -> Result<Vec<u8>> {
    let limits = limits.into();
    let mut input = Input::new(coded, fuel)?;
    let mut out = Output::new(
        input.window(limits.max_window_bits)?,
        limits.max_output_bytes,
        None,
    );
    stream(&mut input, &mut out, limits.allow_trailing)?;
    Ok(out.buf.into_vec())
}

/// Send provisional chunks of at most 64 KiB and return the decoded byte count.
/// Discard the chunks if decoding or the writer fails.
pub fn decode_to(
    coded: &[u8],
    limits: impl Into<BrotliLimits>,
    fuel: &mut Fuel,
    mut write: impl FnMut(&[u8]) -> Result<()>,
) -> Result<usize> {
    let limits = limits.into();
    let mut input = Input::new(coded, fuel)?;
    let mut out = Output::new(
        input.window(limits.max_window_bits)?,
        limits.max_output_bytes,
        Some(&mut write),
    );
    stream(&mut input, &mut out, limits.allow_trailing)?;
    out.flush()?;
    Ok(out.total)
}

fn stream(input: &mut Input<'_>, out: &mut Output<'_>, allow_trailing: bool) -> Result<()> {
    let mut recent = [4, 11, 15, 16];
    loop {
        input.fuel.step(1)?;
        let last = input.read(1)? != 0;
        if last && input.read(1)? != 0 {
            break;
        }
        let nibbles = 4 + input.read(2)? as u8;
        if nibbles == 7 {
            if input.read(1)? != 0 {
                return Err(Metadata);
            }
            let bytes = input.read(2)? as u8;
            let len = if bytes == 0 {
                0
            } else {
                let value = input.read(8 * bytes)?;
                if bytes > 1 && value >> (8 * (bytes - 1)) == 0 {
                    return Err(Metadata);
                }
                value + 1
            };
            input.aligned(len)?;
        } else {
            let value = input.read(nibbles * 4)?;
            if nibbles > 4 && value >> (4 * (nibbles - 1)) == 0 {
                return Err(BlockLength);
            }
            let len = value + 1;
            out.check(len)?;
            input.fuel.step(len)?;
            if !last && input.read(1)? != 0 {
                let data = input.aligned(len)?;
                out.prepare(len, input.fuel)?;
                out.write(data)?;
            } else {
                block::compressed(input, out, &mut recent, len)?;
            }
        }
        if last {
            break;
        }
    }
    input.finish(allow_trailing)
}
