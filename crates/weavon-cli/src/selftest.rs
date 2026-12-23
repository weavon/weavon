//! `weavon selftest`: checks the functions that the program finds at their first call.

use weavon::Result;

pub(crate) fn run() -> Result<i32> {
    let functions = weavon_alloc::lazy_imports();
    let missing: Vec<_> = functions
        .iter()
        .flatten()
        .map(|name| name.to_string_lossy())
        .collect();
    let names = if missing.is_empty() {
        "none".into()
    } else {
        missing.join(", ")
    };
    crate::write_stdout_text(&format!(
        "deferred functions: {}\nmissing: {names}\n",
        functions.len()
    ))?;
    Ok(i32::from(!missing.is_empty()))
}
