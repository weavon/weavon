#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

//! Binary frames for companion-ipc-v1 and editor.v1.

extern crate alloc;

pub mod frame;
pub mod glyph;
pub mod protocol;
pub mod records;
pub mod schema;
pub use schema::{CompanionHost, Request};
pub use weavon_base::{Fuel, hash::Digest32};

pub use frame::{EDITOR_MAX_BODY, Frame, FrameDecoder, decode_frame, encode_frame};
use weavon_base::{BudgetError, json::JsonError};

/// A frame, pack, or session refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The caller's work or memory limit was reached.
    Budget(BudgetError),
    /// The JSON parser rejected the input.
    Json(JsonError),
    /// The header is empty or exceeds the wire limit.
    HeaderLength,
    /// The body exceeds its grant.
    BodyLimit,
    /// A size does not fit the target.
    Overflow,
    /// The stream ended inside a frame or record.
    Truncated,
    /// Bytes follow a complete frame.
    TrailingData,
    /// One record exceeds its limit.
    RecordLimit,
    /// The record suffix exceeds its limit.
    SuffixLimit,
    /// Two records have the same key.
    DuplicateKey,
    /// Record keys are not in ascending byte order.
    OutOfOrder,
    /// A required record is absent.
    MissingRecord,
    /// A record belongs to no declared input.
    ForeignRecord,
    /// A decoded stage exceeds its use-site limit.
    DecodedLimit,
    /// Independent replay returned different bytes.
    ReplayMismatch,
    /// The job disagrees with the signed descriptor.
    DescriptorMismatch,
    /// The bytes do not match their digest.
    DigestMismatch,
    /// The manifest does not describe a closed set of inputs.
    InvalidManifest,
    /// A name is empty or unsafe.
    InvalidName,
    /// The installed peer does not match its signed identity.
    UnverifiedPeer,
    /// The peer and the host disagree on a version.
    VersionMismatch,
    /// A field has the wrong type or value.
    InvalidMessage,
    /// The message type is unknown.
    UnknownKind,
    /// The current state does not allow this message.
    UnexpectedMessage,
    /// A peer asked for another job while a job was running.
    NestedCall,
    /// The peer cannot perform this operation.
    UnsupportedOperation,
    /// The job identifier is stale or out of order.
    InvalidId,
    /// A resource limit is zero or out of range.
    InvalidGrant,
    /// Reported usage exceeds the grant.
    GrantExceeded,
    /// The peer exited unsuccessfully or left a job unfinished.
    UncleanExit,
    /// The host stopped the job at its deadline.
    Deadline,
    /// The peer exceeded its diagnostic byte limit.
    StderrLimit,
    /// The peer refused a job.
    PeerFailed(protocol::FailCode),
    /// The transport failed.
    Io,
}

impl From<BudgetError> for Error {
    fn from(error: BudgetError) -> Self {
        Self::Budget(error)
    }
}

impl From<JsonError> for Error {
    fn from(error: JsonError) -> Self {
        match error {
            JsonError::Budget(cause) => Self::Budget(cause),
            other => Self::Json(other),
        }
    }
}

/// The result of a checked transport operation.
pub type Result<T> = core::result::Result<T, Error>;
