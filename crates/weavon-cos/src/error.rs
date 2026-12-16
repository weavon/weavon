use std::fmt;
use std::io;

use crate::limits::Limit;
use crate::object::{Name, ObjRef};

/// An error of a read or a write of PDF objects.
#[derive(Debug)]
#[non_exhaustive]
pub enum CosError {
    /// The byte source or the output failed.
    Io(io::Error),
    /// The bytes do not follow the PDF syntax.
    Malformed {
        /// The byte offset in the source where the problem starts.
        offset: u64,
        /// What is wrong.
        reason: &'static str,
    },
    /// The input passed a limit of [`CosLimits`](crate::CosLimits).
    Limit(Limit),
    /// The trailer has an `/Encrypt` entry. The crate cannot decrypt.
    Encrypted,
    /// A stream uses a filter that the crate cannot decode.
    UnsupportedFilter(Name),
    /// A chain of indirect references comes back to this reference.
    Cycle(ObjRef),
    /// A repair scan made the cross-reference index, so an incremental
    /// update has no valid `/Prev` section to point at.
    DamagedXref,
    /// The cancel token of the limits is set.
    Cancelled,
    /// The deadline of the limits passed.
    Timeout,
    /// An incremental update has a value that its cross-reference section
    /// cannot hold, such as an offset of more than 10 digits in a table.
    Overflow(&'static str),
}

impl CosError {
    pub(crate) fn malformed(offset: u64, reason: &'static str) -> Self {
        CosError::Malformed { offset, reason }
    }
}

impl fmt::Display for CosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CosError::Io(error) => write!(f, "the PDF bytes cannot be read or written ({error})"),
            CosError::Malformed { offset, reason } => {
                write!(f, "malformed PDF at byte {offset} ({reason})")
            }
            CosError::Limit(limit) => write!(f, "the PDF passed the limit {limit}"),
            CosError::Encrypted => f.write_str("the PDF is encrypted"),
            CosError::UnsupportedFilter(name) => write!(
                f,
                "the stream filter /{} is not supported",
                String::from_utf8_lossy(name.as_bytes())
            ),
            CosError::Cycle(r) => write!(f, "the reference {r} refers back to itself"),
            CosError::DamagedXref => f.write_str(
                "the cross-reference data is damaged, so an incremental update cannot follow it",
            ),
            CosError::Cancelled => f.write_str("the read was cancelled"),
            CosError::Timeout => f.write_str("the read passed its deadline"),
            CosError::Overflow(reason) => write!(f, "the update cannot be written ({reason})"),
        }
    }
}

impl std::error::Error for CosError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CosError::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for CosError {
    fn from(error: io::Error) -> Self {
        CosError::Io(error)
    }
}

pub(crate) type Result<T> = std::result::Result<T, CosError>;
