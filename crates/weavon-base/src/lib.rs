//! Resource limits, digests, JSON, XML and document math for the Weavon crates.
//!
//! The crate uses `alloc` and not `std`, has no dependencies, and does no
//! system access. A caller gives it the data and the limits.
//!
//! # Limits
//!
//! Use one [`Fuel`] for a document. Its byte limit covers net growth in
//! allocated capacity, including temporary buffers. It excludes overlap during
//! reallocation, input slices, stack space and allocator metadata. Steps bound
//! the work apart from the memory. The depth limit counts open containers,
//! including the root. A codec reports a spent limit through the `Budget`
//! variant of its error type.
//!
//! ```
//! use weavon_base::json::{JsonError, JsonValue};
//! use weavon_base::{BudgetError, Fuel};
//!
//! let value = JsonValue::parse(r#"{"b":[1.0],"a":null}"#, &mut Fuel::new(1024, 1024, 2))?;
//! assert_eq!(value.canonical(&mut Fuel::new(1024, 1024, 2))?, r#"{"a":null,"b":[1.0]}"#);
//!
//! let shallow = JsonValue::parse("[[]]", &mut Fuel::new(1024, 1024, 1));
//! assert_eq!(shallow.err(), Some(JsonError::Budget(BudgetError::DepthExceeded)));
//! # Ok::<(), JsonError>(())
//! ```
//!
//! # Features
//!
//! `deflate` adds the Deflate codec of [`deflate`]. It is off by default.

#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

extern crate alloc;

pub mod deflate;
pub mod fuel;
pub mod hash;
pub mod json;
pub mod math;
mod png;
pub mod sort;
pub mod xml;

pub use fuel::{
    BoundedBuf, BoundedVec, BudgetError, Fuel, alloc_zeroed_bounded, reserve_bounded,
    try_reserve_exact,
};
pub use png::png_dpi_from_ppm;

/// Returns the `idx`-th NUL-terminated entry in `table`, or `""` if out of range.
#[must_use]
pub const fn nth_nul_str(table: &'static str, mut idx: usize) -> &'static str {
    let bytes = table.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0 {
            if idx == 0 {
                let Ok(s) = core::str::from_utf8(bytes.split_at(i).0.split_at(start).1) else {
                    unreachable!()
                };
                return s;
            }
            idx -= 1;
            start = i + 1;
        }
        i += 1;
    }
    ""
}
