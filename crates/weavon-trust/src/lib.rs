//! Signatures of PDF files.
//!
//! - [`check_signatures`] checks each signature of a file, and compares the
//!   file with the state that the signature signed. A [`Finding`] names a
//!   change that can deceive a reader. A [`Change`] names one that the rules
//!   for signed documents permit.
//! - [`SignatureDraft`] adds a signature. A [`KeyBackend`] holds the key, so
//!   the key can stay in a hardware module or in a service.
//! - [`ValidByteRange`] is the proof that a signature covers all bytes other
//!   than its own.
//!
//! The crate reads no file, no clock and no network. It checks no revocation
//! data, so [`SignatureReport::trust`] says nothing about a certificate that
//! its issuer revoked.
//!
//! ```
//! use weavon_trust::{CheckOptions, TrustError, Verdict, check_signatures};
//!
//! fn is_unchanged(file: &[u8]) -> Result<bool, TrustError> {
//!     let reports = check_signatures(file, &CheckOptions::default())?;
//!     for finding in reports.iter().flat_map(|report| &report.findings) {
//!         println!("{} (page {:?})", finding.kind, finding.page);
//!     }
//!     let is_valid = |report| matches!(report, Verdict::Valid);
//!     Ok(!reports.is_empty() && reports.iter().all(|report| is_valid(report.verdict())))
//! }
//! ```
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod asn1;
mod budget;
mod byte_range;
mod check;
mod cms;
mod crypto;
mod diff;
mod error;
mod form;
mod lexer;
mod report;
mod revision;
mod sign;
mod x509;

pub use asn1::DerError;
pub use byte_range::{ByteRangeError, ContentsSpan, ValidByteRange};
pub use check::{CheckLimits, CheckOptions, Trust, check_signatures};
pub use crypto::{
    BuiltinVerifier, Curve, Ed25519Backend, HashAlgorithm, KeyBackend, PublicKey,
    SignatureAlgorithm, SignatureVerifier, VerifyError,
};
pub use error::{Result, TrustError};
pub use report::{
    AttackClass, BrokenReason, Change, ChangeKind, Finding, FindingKind, Integrity, Permission,
    SignatureKind, SignatureReport, UnverifiedReason, Verdict,
};
pub use sign::{PreparedSignature, SignatureDraft, SigningPolicy};
pub use x509::{Certificate, PathError, TrustAnchors};
