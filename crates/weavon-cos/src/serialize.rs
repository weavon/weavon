use std::io::Write;

use crate::error::CosError;
use crate::object::{CosValue, ObjId};

pub(crate) fn write_value(
    out: &mut Vec<u8>,
    value: &CosValue,
    remaining_depth: usize,
) -> Result<(), CosError> {
    match value {
        CosValue::Null => out.extend_from_slice(b"null"),
        CosValue::Bool(true) => out.extend_from_slice(b"true"),
        CosValue::Bool(false) => out.extend_from_slice(b"false"),
        CosValue::Int(value) => push_display(out, value),
        CosValue::Real(value) => write_real(out, *value)?,
        CosValue::Name(name) => write_name(out, name),
        CosValue::String(bytes) => write_string(out, bytes),
        CosValue::Ref(id) => write_ref(out, *id),
        CosValue::Array(items) => {
            let remaining_depth = deeper(remaining_depth)?;
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b' ');
                }
                write_value(out, item, remaining_depth)?;
            }
            out.push(b']');
        }
        CosValue::Dict(dict) => {
            let remaining_depth = deeper(remaining_depth)?;
            out.extend_from_slice(b"<<");
            for (key, item) in dict {
                write_name(out, key);
                out.push(b' ');
                write_value(out, item, remaining_depth)?;
            }
            out.extend_from_slice(b">>");
        }
        CosValue::Stream(_) => {
            return Err(CosError::malformed(
                "a stream can only be the value of an indirect object",
            ));
        }
    }
    Ok(())
}

fn deeper(remaining_depth: usize) -> Result<usize, CosError> {
    remaining_depth
        .checked_sub(1)
        .ok_or_else(|| CosError::limit("a value nests deeper than max_nesting_depth"))
}

fn push_display(out: &mut Vec<u8>, value: impl std::fmt::Display) {
    let _ = write!(out, "{value}");
}

pub(crate) fn write_ref(out: &mut Vec<u8>, id: ObjId) {
    push_display(out, id);
}

fn write_real(out: &mut Vec<u8>, value: f64) -> Result<(), CosError> {
    if !value.is_finite() {
        return Err(CosError::malformed("a real number is not finite"));
    }
    let start = out.len();
    push_display(out, value);
    if !out[start..].contains(&b'.') {
        out.extend_from_slice(b".0");
    }
    Ok(())
}

pub(crate) fn write_name(out: &mut Vec<u8>, name: &[u8]) {
    out.push(b'/');
    for &byte in name {
        let plain = (0x21..=0x7E).contains(&byte)
            && !matches!(
                byte,
                b'#' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
            );
        if plain {
            out.push(byte);
        } else {
            let _ = write!(out, "#{byte:02X}");
        }
    }
}

fn write_string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.push(b'(');
    for &byte in bytes {
        match byte {
            b'(' | b')' | b'\\' => out.extend_from_slice(&[b'\\', byte]),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\n' => out.extend_from_slice(b"\\n"),
            _ => out.push(byte),
        }
    }
    out.push(b')');
}
