//! `weavon selftest`: checks the functions that the program finds at their first call.

use crate::Result;
use crate::lists::CollectVec as _;
use weavon::ast::json::JsonWriter;

use crate::JsonMode;

pub(crate) fn usage_text() -> &'static str {
    cold!(
        "Usage: weavon selftest\n\nChecks that this system has each function that weavon finds at its first call.\nThe exit code is 1 when a function is missing.\nIf a regular file named 'selftest' exists in the current directory, weavon converts that file instead.\n"
    )
}

pub(crate) fn requested(arguments: &[String]) -> bool {
    let words: Vec<_> = arguments
        .iter()
        .filter(|word| *word != "--sandbox")
        .collect_vec();
    matches!(words[..], [word] if word == "selftest") && !std::path::Path::new("selftest").is_file()
}

pub(crate) fn run(json: JsonMode) -> Result<i32> {
    let functions = weavon_alloc::lazy_imports();
    let missing: Vec<_> = functions
        .iter()
        .flatten()
        .map(|name| name.to_string_lossy())
        .collect_vec();
    if json == JsonMode::Output {
        let mut w = JsonWriter::new();
        w.object(|w| {
            w.field_usize("schema_version", 1)
                .field_usize("deferred_functions", functions.len());
            w.field("missing", |w| {
                w.array(|w| {
                    for name in &missing {
                        w.item_str(name);
                    }
                });
            });
        });
        crate::write_stdout_text(&weavon::ast::join_text!(w.into_string(), "\n"))?;
        return Ok(i32::from(!missing.is_empty()));
    }
    let names = if missing.is_empty() {
        "none".into()
    } else {
        missing.join(", ")
    };
    crate::write_stdout_text(&say!(
        "deferred functions: {}\nmissing: {}\n",
        display: functions.len(),
        names
    ))?;
    Ok(i32::from(!missing.is_empty()))
}
