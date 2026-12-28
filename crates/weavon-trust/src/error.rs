use std::error::Error;
use std::fmt;
use std::io;

use weavon_cos::CosError;

use crate::asn1::DerError;

/// The result of an operation of this crate.
pub type Result<T> = std::result::Result<T, TrustError>;

/// Why a check or a signature could not finish.
///
/// A signature that is not valid is not an error. The report of
/// [`check_signatures`](crate::check_signatures) says so.
#[derive(Debug)]
#[non_exhaustive]
pub enum TrustError {
    /// The PDF file could not be read or written.
    Cos(CosError),
    /// A certificate of the signer is not valid DER.
    Der(DerError),
    /// The key could not sign.
    Key(Box<dyn Error + Send + Sync>),
    /// The file passed a limit of [`CheckLimits`](crate::CheckLimits), whose
    /// field has this name.
    Limit(&'static str),
    /// The request is not one that this crate carries out.
    Refused(&'static str),
}

impl TrustError {
    pub(crate) fn is_damage(&self) -> bool {
        matches!(
            self,
            TrustError::Cos(
                CosError::Malformed { .. } | CosError::Cycle(_) | CosError::UnsupportedFilter(_)
            )
        )
    }
}

impl fmt::Display for TrustError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TrustError::Cos(error) => error.fmt(f),
            TrustError::Der(error) => error.fmt(f),
            TrustError::Key(error) => write!(f, "the key cannot sign ({error})"),
            TrustError::Limit(name) => write!(f, "the PDF passed the limit {name}"),
            TrustError::Refused(reason) => write!(f, "the signature is refused ({reason})"),
        }
    }
}

impl Error for TrustError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            TrustError::Cos(error) => Some(error),
            TrustError::Der(error) => Some(error),
            TrustError::Key(error) => Some(error.as_ref()),
            TrustError::Limit(_) | TrustError::Refused(_) => None,
        }
    }
}

impl From<CosError> for TrustError {
    fn from(error: CosError) -> Self {
        TrustError::Cos(error)
    }
}

impl From<DerError> for TrustError {
    fn from(error: DerError) -> Self {
        TrustError::Der(error)
    }
}

impl From<io::Error> for TrustError {
    fn from(error: io::Error) -> Self {
        TrustError::Cos(CosError::Io(error))
    }
}
