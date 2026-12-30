use core::fmt;
use weavon_base::BudgetError;
use weavon_base::json::JsonError;

pub(crate) fn escape_control_chars(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                let code = u32::from(c);
                let _ = fmt::write(&mut out, format_args!("\\u{{{code:04x}}}"));
            }
            c => out.push(c),
        }
    }
    out
}

/// Error returned by `weavon-page-diff` validation, matching, rasterization, and wire codecs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Resource budget (bytes, steps, depth, or arithmetic overflow) was exhausted.
    Budget(BudgetError),
    /// Untrusted JSON syntax, UTF-8, duplicate key, or trailing data error.
    Json(JsonError),
    /// A branded identifier failed its wire pattern or single-line invariant.
    InvalidIdentifier { kind: &'static str, detail: String },
    /// A numeric value was non-finite, out of bounds, or not an integer where required.
    InvalidNumber { path: String, detail: String },
    /// Geometric coordinates failed ordering or finite invariants.
    InvalidGeometry { path: String, detail: String },
    /// A forbidden verdict or combined-score key appeared in an untrusted payload.
    ForbiddenKey { path: String, key: String },
    /// A structural wire schema rule failed (missing field, extra field, wrong type, enum mismatch).
    SchemaViolation { path: String, detail: String },
    /// An RFC 6 semantic invariant failed (conservation, shift classification, cover, roll-up).
    SemanticViolation { path: String, detail: String },
    /// Rasterization or surface comparison received invalid dimensions or mismatched surfaces.
    RasterError { detail: String },
    /// Independent semantic owner-recovery verification found an unexplained or mismatched atom.
    RecoveryMismatch {
        page: u64,
        side: &'static str,
        atom_id: String,
        owner_id: String,
        detail: String,
    },
}

impl From<BudgetError> for Error {
    fn from(value: BudgetError) -> Self {
        Self::Budget(value)
    }
}

impl From<JsonError> for Error {
    fn from(value: JsonError) -> Self {
        match value {
            JsonError::Budget(b) => Self::Budget(b),
            other => Self::Json(other),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget(err) => write!(f, "budget exhausted: {err:?}"),
            Self::Json(err) => write!(f, "json error: {err:?}"),
            Self::InvalidIdentifier { kind, detail } => {
                write!(f, "invalid {kind}: {}", escape_control_chars(detail))
            }
            Self::InvalidNumber { path, detail } => {
                write!(
                    f,
                    "{}: {}",
                    escape_control_chars(path),
                    escape_control_chars(detail)
                )
            }
            Self::InvalidGeometry { path, detail } => {
                write!(
                    f,
                    "{}: {}",
                    escape_control_chars(path),
                    escape_control_chars(detail)
                )
            }
            Self::ForbiddenKey { path, key } => {
                write!(
                    f,
                    "{}: forbidden key '{}'",
                    escape_control_chars(path),
                    escape_control_chars(key)
                )
            }
            Self::SchemaViolation { path, detail } => {
                write!(
                    f,
                    "{}: {}",
                    escape_control_chars(path),
                    escape_control_chars(detail)
                )
            }
            Self::SemanticViolation { path, detail } => {
                write!(
                    f,
                    "{}: {}",
                    escape_control_chars(path),
                    escape_control_chars(detail)
                )
            }
            Self::RasterError { detail } => {
                write!(f, "raster error: {}", escape_control_chars(detail))
            }
            Self::RecoveryMismatch {
                page,
                side,
                atom_id,
                owner_id,
                detail,
            } => write!(
                f,
                "page {page} {side} atom '{}' owner '{}': {}",
                escape_control_chars(atom_id),
                escape_control_chars(owner_id),
                escape_control_chars(detail)
            ),
        }
    }
}

impl std::error::Error for Error {}

/// Result alias for `weavon-page-diff` operations.
pub type Result<T> = core::result::Result<T, Error>;
