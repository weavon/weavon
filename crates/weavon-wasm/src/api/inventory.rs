use serde::Deserialize;
use weavon::formats;
use weavon_core::{CompatMode, FORMAT_EXTENSIONS, FormatId};

use super::Failure;
use super::options::compat_mode;
use super::pipeline::pdf_available;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FormatsRequest {
    compat: Option<String>,
}

/// Returns `{"input": [...], "output": [...]}` with the sorted names of the
/// formats that this build reads and writes.
pub(super) fn formats(request: FormatsRequest) -> Result<Vec<u8>, Failure> {
    let mode = compat_mode(request.compat.as_deref())?;
    let input = names(mode, formats::native_reader_names(), |name| {
        formats::reader_with_mode(name, mode).is_some()
    });
    let mut output = names(mode, formats::native_writer_names(), |name| {
        formats::writer_with_mode(name, mode).is_some()
    });
    if mode.is_native() && pdf_available().is_ok() {
        output.push(FormatId::Pdf.as_str());
        output.sort_unstable();
        output.dedup();
    }
    Ok(serde_json::json!({ "input": input, "output": output })
        .to_string()
        .into_bytes())
}

fn names(
    mode: CompatMode,
    native: &'static [&'static str],
    has: impl Fn(&str) -> bool,
) -> Vec<&'static str> {
    let native = if mode.is_native() { native } else { &[] };
    let mut names: Vec<&'static str> = FORMAT_EXTENSIONS
        .iter()
        .map(|entry| entry.format)
        .chain(native.iter().copied())
        .filter(|name| has(name))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}
