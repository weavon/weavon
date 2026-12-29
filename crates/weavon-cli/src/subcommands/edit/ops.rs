use std::path::Path;
use weavon::edit::{Op, ops::Format};

pub(super) fn parse(spec: &str, file: &str) -> crate::Result<(Vec<Op>, String)> {
    let format = Format::of(file)
        .ok_or_else(|| opt_err!("{} is not a .docx, .xlsx or .pptx file.", file))?;
    let timestamp = weavon::shared::archive_timestamp(&mut weavon::Context::native());
    weavon::edit::ops::parse(spec, format, timestamp, |path| {
        super::read(Path::new(path), 16 << 20).map_err(|error| error.to_string())
    })
    .map_err(|error| crate::opt_err(&error))
}
