//! Expected command arguments for setup fixtures in temporary folders.
use std::path::Path;

pub(super) fn quoted(path: &Path) -> String {
    let name = path.to_string_lossy();
    if !name.contains(' ') {
        name.into_owned()
    } else if cfg!(windows) {
        format!("\"{name}\"")
    } else {
        format!("'{}'", name.replace('\'', "'\\''"))
    }
}
