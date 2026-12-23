//! C2PA Content Credentials in JUMBF boxes (ISO/IEC 19566-5).
//!
//! The reader shows the manifests of a manifest store, checks the digests of
//! the assertions, of the ingredient manifests, and of the file, and shows the
//! signature. It does not check the value of the signature and does not decide
//! if a signer is trusted.
//! [`ManifestBuilder`] makes a manifest store with a signature from the
//! caller.

mod asn1;
mod build;
pub mod cbor;
mod container;
mod cose;
mod der;
pub mod jumbf;
mod page;
mod scan;
mod store;
mod time;

pub use build::{Action, DataHash, ManifestBuilder, Sign, Signer, SigningAlgorithm};
pub use cose::{Certificate, Signature, TimeStamp};
pub use store::{Assertion, Asset, Check, Content, Exclusion, Manifest, Report, Store};

pub(crate) use container::is_container;
pub(crate) use page::write;
