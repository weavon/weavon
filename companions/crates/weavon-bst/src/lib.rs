#![no_std]
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

extern crate alloc;

use alloc::string::String;
use weavon_base::BoundedVec;
pub use weavon_base::{BudgetError, Fuel};

mod input;
mod names;
mod program;
mod style;
mod text;
mod vm;

pub use input::{Aux, Database, Entry, parse_aux, parse_aux_with, parse_bib};
pub use program::BstProgram;
pub use style::StandardStyle;
pub use vm::{BstVm, Output};

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Budget(BudgetError),
    Aux(usize),
    MissingInput,
    MissingStyle,
    UnknownStyle,
    MissingDatabase,
    InputCycle,
    Bib(usize),
    DuplicateKey(usize),
    CrossrefCycle,
    Bst(usize),
    Undefined(usize),
    InvalidNameFormat,
    StackUnderflow,
    StackNotEmpty,
    WrongType,
    NoEntry,
    InvalidCharacter,
    InvalidCase,
}

impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}

fn scoped<T>(f: &mut Fuel, run: impl FnOnce(&mut Fuel) -> Result<T>) -> Result<T> {
    let depth = f.depth();
    let result = run(f);
    while f.depth() > depth {
        f.leave()?;
    }
    result
}

fn append(s: &mut String, part: &str, f: &mut Fuel) -> Result<()> {
    f.step(part.len())?;
    let needed = s
        .len()
        .checked_add(part.len())
        .ok_or(BudgetError::Overflow)?;
    if needed > s.capacity() {
        let cap = s.capacity();
        let target = needed.max(
            cap.saturating_mul(2)
                .min(cap.saturating_add(f.bytes_left())),
        );
        f.reserve(target - cap)?;
        s.try_reserve_exact(target - s.len())
            .map_err(|_| BudgetError::BytesExhausted)?;
    }
    s.push_str(part);
    Ok(())
}

fn put(s: &mut String, c: char, f: &mut Fuel) -> Result<()> {
    append(s, c.encode_utf8(&mut [0; 4]), f)
}

fn copy(s: &str, f: &mut Fuel) -> Result<String> {
    let mut out = String::new();
    append(&mut out, s, f)?;
    Ok(out)
}

fn warn(warnings: &mut BoundedVec<String>, parts: &[&str], f: &mut Fuel) -> Result<()> {
    let mut text = String::new();
    for part in parts {
        append(&mut text, part, f)?;
    }
    warnings.push(text, f)?;
    Ok(())
}

fn equal(a: &str, b: &str, f: &mut Fuel) -> Result<bool> {
    f.step(if a.len() == b.len() {
        a.len().max(1)
    } else {
        1
    })?;
    Ok(a.eq_ignore_ascii_case(b))
}
