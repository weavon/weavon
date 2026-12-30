#![no_std]
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

extern crate alloc;
use alloc::vec::Vec;
use weavon_base::{BoundedVec, math, try_reserve_exact};
pub use weavon_base::{BudgetError, Fuel};

mod blend;
mod canvas;
mod font;
mod paint;
mod path;
mod png;
mod raster;
mod stroke;

pub use blend::*;
pub use canvas::*;
pub use font::{Font, Glyph, Text};
pub use paint::*;
pub use path::*;
pub use raster::{FillRule, Mask};
pub use stroke::{Cap, Join, Stroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Budget(BudgetError),
    Geometry,
    Font,
    Unsupported,
    Paint,
    State,
    Encoding,
}
impl From<BudgetError> for Error {
    fn from(value: BudgetError) -> Self {
        Self::Budget(value)
    }
}
pub type Result<T> = core::result::Result<T, Error>;

fn sized<T: Copy>(n: usize, value: T, f: &mut Fuel) -> Result<Vec<T>> {
    f.step(n)?;
    let mut v = Vec::new();
    try_reserve_exact(&mut v, n, f)?;
    v.resize(n, value);
    Ok(v)
}
fn push<T>(v: &mut Vec<T>, x: T, f: &mut Fuel) -> Result<()> {
    if v.len() == v.capacity() {
        try_reserve_exact(v, v.len().max(1), f)?;
    }
    v.push(x);
    Ok(())
}
fn dimensions(w: u32, h: u32) -> Result<(usize, usize)> {
    if w == 0 || h == 0 || w > 65536 || h > 65536 || u64::from(w) * u64::from(h) > 64 * 1024 * 1024
    {
        return Err(BudgetError::Overflow.into());
    }
    Ok((w as usize, h as usize))
}
fn floor(x: f64) -> f64 {
    if x.abs() >= 4503599627370496.0 {
        return x;
    }
    let n = x as i64 as f64;
    if n > x { n - 1.0 } else { n }
}
fn byte(x: f64) -> u8 {
    (x * 255.0 + 0.5) as u8
}
