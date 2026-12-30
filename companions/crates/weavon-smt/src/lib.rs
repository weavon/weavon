#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
use proof_bridge::*;
pub use proof_bridge::{Error, R};
use weavon_base::{BoundedBuf as Buf, BoundedVec as V, BudgetError, Fuel};
pub use weavon_proof_check as proof_bridge;

fn fill<T: Copy>(n: usize, item: T, f: &mut Fuel) -> R<V<T>> {
    f.step(n)?;
    let mut v = V::new();
    v.try_reserve_exact(n, f)?;
    for _ in 0..n {
        v.push(item, f)?;
    }
    Ok(v)
}
fn copy<T: Copy>(s: &[T], f: &mut Fuel) -> R<V<T>> {
    f.step(s.len())?;
    let mut v = V::new();
    v.extend_from_slice(s, f)?;
    Ok(v)
}
fn ensure(ok: bool, e: Error) -> R<()> {
    if ok { Ok(()) } else { Err(e) }
}
mod linear;
pub use linear::{Feasible, linear};
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    Budget(BudgetError),
    Invalid(Error),
    OutsideFragment,
    WireRange,
    SplitDepth,
    NoReplay,
    Singleton,
    IncompleteContexts,
}
impl From<BudgetError> for Stop {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<Error> for Stop {
    fn from(e: Error) -> Self {
        match e {
            Error::Budget(b) => Self::Budget(b),
            Error::Range => Self::WireRange,
            _ => Self::Invalid(e),
        }
    }
}
type Search<T> = Result<T, Stop>;
pub mod euf;
pub mod sat;
mod search;
mod theory;
pub use search::{Analysis, Answer, analyze, solve};
mod idl;
pub use idl::difference;
