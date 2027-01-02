#![no_std]
#![forbid(unsafe_code)]

//! OpenType layout with caller-owned resource limits and borrowed font data.
//!
//! Use the same [Fuel] for parsing and layout. The byte allowance covers
//! vector capacity growth. It excludes input slices, stack space and allocator overhead.
//!
//! ```
//! use weavon_script_shaper::{bidi_map, line_breaks, Fuel};
//!
//! let mut fuel = Fuel::new(4096, 4096, 8);
//! let order = bidi_map("Aאב", None, &mut fuel)?;
//! assert_eq!(order.visual_to_logical, [0, 2, 1]);
//! let breaks = line_breaks("日本", &mut fuel)?;
//! assert_eq!(breaks[0].byte, 3);
//! # Ok::<(), weavon_script_shaper::Error>(())
//! ```
extern crate alloc;
use alloc::vec::Vec;
use weavon_base::try_reserve_exact;
pub use weavon_base::{BudgetError, Fuel};
mod cff;
mod font;
use font::Table;
pub use font::*;

pub type Tag = [u8; 4];
pub type Result<T> = core::result::Result<T, Error>;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Missing(Tag),
    Unsupported,
    Limit,
    Budget(BudgetError),
}
impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}

fn buffer<T>(n: usize, f: &mut Fuel) -> Result<Vec<T>> {
    let mut v = Vec::new();
    try_reserve_exact(&mut v, n, f)?;
    Ok(v)
}

fn grow<T>(v: &mut Vec<T>, additional: usize, f: &mut Fuel) -> Result<()> {
    if additional > v.capacity() - v.len() {
        let max_extra = f.bytes_left() / core::mem::size_of::<T>().max(1);
        let spare = v.capacity() - v.len();
        let target = v
            .capacity()
            .min(max_extra)
            .saturating_add(spare)
            .max(additional);
        try_reserve_exact(v, target, f)?;
    }
    Ok(())
}

fn push<T>(v: &mut Vec<T>, x: T, f: &mut Fuel) -> Result<()> {
    grow(v, 1, f)?;
    v.push(x);
    Ok(())
}

fn nested<T>(f: &mut Fuel, run: impl FnOnce(&mut Fuel) -> Result<T>) -> Result<T> {
    if f.depth() >= 32 {
        return Err(Error::Limit);
    }
    f.step(1)?;
    f.enter()?;
    let result = run(f);
    f.leave()?;
    result
}

mod layout;
pub use layout::*;
mod bidi;
mod unicode;
pub use bidi::*;
pub use unicode::{mirrored, script_tag};
mod lines;
pub use lines::*;
mod shape;
pub use shape::*;
mod math;
pub use math::*;
