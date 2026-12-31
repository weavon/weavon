#![forbid(unsafe_code)]
//! Press operations over companion-ipc-v1. The launcher authenticates configuration.

mod calc;
mod dispatch;
mod hooks;
mod invoice;
pub mod living;
mod stages;
#[path = "../../wire.rs"]
mod wire;
pub use calc::verify_calculation;
use dispatch::{operations, run as dispatch};
pub use invoice::{invoice_binding_sha256, validate_invoice, verify_invoice_response};
pub use stages::transcript;
use weavon_base::{
    Fuel,
    hash::Sha256,
    json::{JsonKind, JsonRef, JsonValue},
};
use wire::*;
pub use wire::{Error, Result, serve};

const PEER: &str = "press";
const CONTINUE_AFTER_FAILURE: bool = false;
const MAX_BODY: u64 = 256 << 20;
const MAX_BYTES: u64 = 512 << 20;
