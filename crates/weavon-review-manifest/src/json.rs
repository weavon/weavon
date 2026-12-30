//! Strict JSON parsing and canonical streaming output backed by `weavon_base::json`.
//!
//! A manifest holds no `null`, no negative number and no fraction, so the
//! parser validates and rejects them before returning the parsed value.

use std::fmt::{Display, Write as _};

use weavon_base::Fuel;
use weavon_base::json::{Escapes, JsonError, JsonKind, JsonRef, JsonValue, push_string};

const MAX_DEPTH: usize = 8;

/// The place and the cause of a syntax error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SyntaxError {
    pub(crate) offset: usize,
    pub(crate) detail: &'static str,
}

fn validate_tree(node: JsonRef<'_>, depth: usize) -> Result<(), SyntaxError> {
    let err = |detail| SyntaxError { offset: 0, detail };
    if depth > MAX_DEPTH {
        return Err(err("too many nested values"));
    }
    match node.kind() {
        JsonKind::Bool(_) | JsonKind::String(_) => Ok(()),
        JsonKind::Number(digits) => {
            if digits.starts_with('-') {
                return Err(err("a value that a manifest does not use"));
            }
            if digits.len() > 1 && digits.starts_with('0') {
                return Err(err("a number that is not a whole number"));
            }
            digits
                .parse::<u64>()
                .map(|_| ())
                .map_err(|_| err("a number that is not a whole number"))
        }
        JsonKind::Array(len) => {
            for i in 0..len {
                let child = node.element(i).ok_or_else(|| err("invalid array"))?;
                validate_tree(child, depth + 1)?;
            }
            Ok(())
        }
        JsonKind::Object(len) => {
            for i in 0..len {
                let (_, child) = node.field(i).ok_or_else(|| err("invalid object"))?;
                validate_tree(child, depth + 1)?;
            }
            Ok(())
        }
        JsonKind::Null => Err(err("a value that a manifest does not use")),
    }
}

pub(crate) fn parse(text: &str) -> Result<JsonValue, SyntaxError> {
    let mut fuel = Fuel::new(
        text.len().saturating_mul(8).saturating_add(256 << 10),
        text.len().saturating_mul(32).saturating_add(1_000_000),
        MAX_DEPTH + 2,
    );
    let parsed = JsonValue::parse(text, &mut fuel).map_err(|e| SyntaxError {
        offset: 0,
        detail: match e {
            JsonError::DuplicateKey => "a duplicate key",
            JsonError::InvalidNumber => "a number that is not a whole number",
            JsonError::InvalidEscape => "an invalid escape",
            JsonError::TrailingData => "text after the JSON value",
            JsonError::Budget(_) => "too many nested values",
            JsonError::Syntax | JsonError::InvalidUtf8 => "invalid JSON syntax",
        },
    })?;
    validate_tree(parsed.root(), 0)?;
    Ok(parsed)
}

pub(crate) fn integer(node: JsonRef<'_>) -> Option<u64> {
    match node.kind() {
        JsonKind::Number(digits) => digits.parse::<u64>().ok(),
        _ => None,
    }
}

/// Canonical JSON object writer with insertion-order keys and no whitespace.
pub(crate) struct Writer<'a> {
    out: &'a mut String,
    first: bool,
}

impl<'a> Writer<'a> {
    pub(crate) fn object(out: &'a mut String, fill: impl FnOnce(&mut Writer<'_>)) {
        out.push('{');
        let mut w = Writer { out, first: true };
        fill(&mut w);
        w.out.push('}');
    }

    #[inline(never)]
    fn key(&mut self, key: &str) {
        if !self.first {
            self.out.push(',');
        }
        self.first = false;
        push_string(self.out, key, Escapes::ControlsHex);
        self.out.push(':');
    }

    #[inline(never)]
    pub(crate) fn str(&mut self, key: &str, value: &str) {
        self.key(key);
        push_string(self.out, value, Escapes::ControlsHex);
    }

    #[inline(never)]
    pub(crate) fn display(&mut self, key: &str, value: &dyn Display) {
        let mut buf = String::new();
        let _ = write!(buf, "{value}");
        self.str(key, &buf);
    }

    #[inline(never)]
    pub(crate) fn bool(&mut self, key: &str, value: bool) {
        self.key(key);
        self.out.push_str(if value { "true" } else { "false" });
    }

    #[inline(never)]
    pub(crate) fn u64(&mut self, key: &str, value: u64) {
        self.key(key);
        let _ = write!(self.out, "{value}");
    }

    #[inline(never)]
    pub(crate) fn opt_u32(&mut self, key: &str, value: Option<u32>) {
        if let Some(value) = value {
            self.u64(key, u64::from(value));
        }
    }

    pub(crate) fn sub_object(&mut self, key: &str, fill: impl FnOnce(&mut Writer<'_>)) {
        self.key(key);
        Writer::object(self.out, fill);
    }

    pub(crate) fn array(&mut self, key: &str, fill: impl FnOnce(&mut ArrayWriter<'_>)) {
        self.key(key);
        self.out.push('[');
        let mut arr = ArrayWriter {
            out: self.out,
            first: true,
        };
        fill(&mut arr);
        arr.out.push(']');
    }
}

pub(crate) struct ArrayWriter<'a> {
    out: &'a mut String,
    first: bool,
}

impl ArrayWriter<'_> {
    fn sep(&mut self) {
        if !self.first {
            self.out.push(',');
        }
        self.first = false;
    }

    #[inline(never)]
    pub(crate) fn str(&mut self, value: &str) {
        self.sep();
        push_string(self.out, value, Escapes::ControlsHex);
    }

    #[inline(never)]
    pub(crate) fn u64(&mut self, value: u64) {
        self.sep();
        let _ = write!(self.out, "{value}");
    }

    pub(crate) fn object(&mut self, fill: impl FnOnce(&mut Writer<'_>)) {
        self.sep();
        Writer::object(self.out, fill);
    }
}
