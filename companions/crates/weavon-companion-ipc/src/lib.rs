#![no_std]
#![forbid(unsafe_code)]

//! Binary frames for companion-ipc-v1 and editor.v1.

extern crate alloc;

pub mod frame;
pub mod protocol;
pub mod records;

pub use frame::{EDITOR_MAX_BODY, Frame, FrameDecoder, decode_frame, encode_frame};
use weavon_base::{BudgetError, json::JsonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Budget(BudgetError),
    Json(JsonError),
    HeaderLength,
    BodyLimit,
    Overflow,
    Truncated,
    TrailingData,
    RecordLimit,
    SuffixLimit,
    DuplicateKey,
    OutOfOrder,
    MissingRecord,
    ForeignRecord,
    DecodedLimit,
    ReplayMismatch,
    DescriptorMismatch,
    DigestMismatch,
    InvalidManifest,
    InvalidName,
    UnverifiedPeer,
    VersionMismatch,
    InvalidMessage,
    UnknownKind,
    UnexpectedMessage,
    NestedCall,
    UnsupportedOperation,
    InvalidId,
    InvalidGrant,
    GrantExceeded,
    UncleanExit,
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

pub type Result<T> = core::result::Result<T, Error>;
