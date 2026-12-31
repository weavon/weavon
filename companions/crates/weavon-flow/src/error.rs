//! Shared error types for `weavon-flow`.

use alloc::string::String;
use core::fmt;
use weavon_base::fuel::{BudgetError, Fuel};
use weavon_base::json::JsonError;

pub(crate) fn reserve_string(s: &str, fuel: &mut Fuel) -> Result<String, BudgetError> {
    fuel.reserve(s.len())?;
    let mut out = String::new();
    out.try_reserve_exact(s.len())
        .map_err(|_| BudgetError::BytesExhausted)?;
    out.push_str(s);
    Ok(out)
}

pub(crate) fn reserve_map_entry<K, V>(fuel: &mut Fuel) -> Result<(), BudgetError> {
    let bytes = core::mem::size_of::<K>()
        .saturating_add(core::mem::size_of::<V>())
        .saturating_add(16);
    fuel.reserve(bytes)
}

/// Error returned by layout measurement, solving, incremental updates, or wire verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowError {
    /// Resource fuel limit (`bytes`, `steps`, `depth`, or arithmetic overflow) was reached.
    Budget(BudgetError),
    /// Arithmetic overflow in exact scaled-point or cost calculations.
    ArithmeticOverflow,
    /// Invalid geometry, bounds, or configuration passed across an API boundary.
    InvalidInput(String),
    /// An RFC 13 wire JSON parse or semantic verification failure.
    Wire(WireError),
}

impl From<BudgetError> for FlowError {
    fn from(err: BudgetError) -> Self {
        Self::Budget(err)
    }
}

impl From<WireError> for FlowError {
    fn from(err: WireError) -> Self {
        Self::Wire(err)
    }
}

impl fmt::Display for FlowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget(err) => write!(f, "budget exhausted: {err:?}"),
            Self::ArithmeticOverflow => f.write_str("arithmetic overflow in exact layout math"),
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::Wire(err) => write!(f, "wire error: {err}"),
        }
    }
}

impl core::error::Error for FlowError {}

/// Error returned by RFC 13 (`weavon.layout`) wire serialization or untrusted-JSON verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    /// Resource budget exhausted during parsing, validation, or canonical serialization.
    Budget(BudgetError),
    /// Underlying JSON lexer, syntax, or duplicate-key failure.
    Json(JsonError),
    /// Forbidden key found anywhere in the JSON document.
    ForbiddenKey {
        /// JSON path where the forbidden key appeared.
        path: String,
        /// Forbidden key name.
        key: String,
    },
    /// Unexpected additional property on an object with `additionalProperties: false`.
    UnknownField {
        /// JSON path of the enclosing object.
        path: String,
        /// Unexpected field name.
        field: String,
    },
    /// Required property absent from an object.
    MissingField {
        /// JSON path of the enclosing object.
        path: String,
        /// Missing field name.
        field: String,
    },
    /// JSON value had the wrong type or failed a format/pattern check.
    InvalidValue {
        /// JSON path of the offending field.
        path: String,
        /// Concrete reason the value was rejected.
        reason: String,
    },
    /// Cross-field or profile semantic invariant violation.
    SemanticViolation {
        /// JSON path of the violation.
        path: String,
        /// Concrete invariant that failed.
        reason: String,
    },
}

impl From<BudgetError> for WireError {
    fn from(err: BudgetError) -> Self {
        Self::Budget(err)
    }
}

impl From<JsonError> for WireError {
    fn from(err: JsonError) -> Self {
        match err {
            JsonError::Budget(b) => Self::Budget(b),
            other => Self::Json(other),
        }
    }
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget(err) => write!(f, "wire budget exhausted: {err:?}"),
            Self::Json(err) => write!(f, "json error: {err:?}"),
            Self::ForbiddenKey { path, key } => {
                write!(f, "{path}: forbidden key {key:?}")
            }
            Self::UnknownField { path, field } => {
                write!(f, "{path}: unknown field {field:?}")
            }
            Self::MissingField { path, field } => {
                write!(f, "{path}: missing required field {field:?}")
            }
            Self::InvalidValue { path, reason } => write!(f, "{path}: invalid value ({reason})"),
            Self::SemanticViolation { path, reason } => {
                write!(f, "{path}: semantic violation ({reason})")
            }
        }
    }
}

impl core::error::Error for WireError {}
